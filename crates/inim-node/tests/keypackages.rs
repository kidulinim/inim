//! KeyPackages without relays (spec §6.4, p3-binding §5): K1 fetch, K2 per
//! peer, K3 invalid refused, K4 consumed. AC-P3-D02.
mod support;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use inim_mls::cgka_engine::account_identity_proof::{
    AccountIdentityProofRequest, AccountIdentityProofSigner,
};
use inim_mls::cgka_engine::{EngineBuilder, key_package_metadata};
use inim_mls::cgka_traits::app_components::NOSTR_ROUTING_COMPONENT_ID;
use inim_mls::cgka_traits::engine::{CgkaEngine, KeyPackage};
use inim_mls::cgka_traits::group::ProtocolProfile;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_node::sim::{SimNet, key_of};
use inim_node::{NodeEvent, Npub};
use inim_wire::body::empty_body;
use inim_wire::{Frame, FrameType, KpResp, KpResult};
use k256::schnorr::SigningKey;
use k256::schnorr::signature::hazmat::PrehashSigner;
use sha2::{Digest, Sha256};
use support::*;

fn fetched(net: &mut SimNet, who: &str, op: u64) -> Vec<u8> {
    net.events(who)
        .into_iter()
        .find_map(|e| match e {
            NodeEvent::KeyPackage {
                op: o, key_package, ..
            } if o == op => Some(key_package),
            _ => None,
        })
        .expect("KeyPackage event")
}

fn current(kp: &[u8]) -> KeyPackage {
    KeyPackage::new(kp.to_vec()).with_protocol_profile(ProtocolProfile::Current)
}

#[test]
fn k1_fetch() {
    let mut net = SimNet::new(&["alice", "bob"], 21).expect("net");
    let bob = net.npub("bob");
    let op = net
        .call("alice", |n, now| n.fetch_key_package(bob, now))
        .expect("fetch");
    assert!(net.settle(60_000).expect("settle"));
    let kp = fetched(&mut net, "alice", op);
    let meta = key_package_metadata(&current(&kp)).expect("valid KeyPackage");
    assert_eq!(meta.credential_identity_hex, hex::encode(bob));
    assert_eq!(meta.protocol_profile, ProtocolProfile::Current);
    assert!(!meta.app_components.contains(&NOSTR_ROUTING_COMPONENT_ID));
    assert!(
        net.n("alice")
            .host()
            .engine
            .key_package_advertises_current_capabilities(&current(&kp))
            .expect("check")
    );
    let comps: Vec<String> = meta
        .app_components
        .iter()
        .map(|c| format!("{c:#06x}"))
        .collect();
    report(&format!(
        "K1 KP_FETCH → KP_RESP: {} B KeyPackage of the responder's npub, Current profile, current capabilities, components {comps:?} (no 0x8004)",
        kp.len()
    ));
    g0(&net, "k1");
}

#[test]
fn k2_per_peer() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 22).expect("net");
    let bob = net.npub("bob");
    let a = net
        .call("alice", |n, now| n.fetch_key_package(bob, now))
        .expect("fetch");
    let c = net
        .call("carol", |n, now| n.fetch_key_package(bob, now))
        .expect("fetch");
    assert!(net.settle(60_000).expect("settle"));
    let kp_a = fetched(&mut net, "alice", a);
    let kp_c = fetched(&mut net, "carol", c);
    assert_ne!(kp_a, kp_c, "each peer gets its own KeyPackage");

    // The same request id twice: the same KeyPackage.
    let alice_dest = net.nodes[net.idx("alice")].dest;
    let bi = net.idx("bob");
    let req = |id: u8| {
        Frame::new(FrameType::KpFetch, [id; 16], empty_body())
            .encode()
            .expect("frame")
    };
    let since = net.log.len();
    net.inject(alice_dest, bi, &req(0x71)).expect("inject");
    net.inject(alice_dest, bi, &req(0x71)).expect("inject");
    // A third and fourth outstanding request from Alice: no new KeyPackage.
    net.inject(alice_dest, bi, &req(0x72)).expect("inject");
    net.inject(alice_dest, bi, &req(0x73)).expect("inject");
    let resp: Vec<KpResp> = frames(&net, "bob", "alice", since)
        .into_iter()
        .filter(|(_, f)| f.t == FrameType::KpResp)
        .map(|(_, f)| KpResp::decode(&f.body).expect("KP_RESP"))
        .collect();
    let k = |r: &KpResp| match &r.result {
        KpResult::KeyPackage(k) => k.clone(),
        KpResult::Error(e) => panic!("error {e}"),
    };
    assert_eq!(resp.len(), 4);
    assert_eq!(k(&resp[0]), k(&resp[1]), "same request id, same KeyPackage");
    assert_ne!(k(&resp[0]), kp_a, "a new request id, a new KeyPackage");
    let alice = net.npub("alice");
    let unconsumed = net.n("bob").db().kp_unconsumed(&alice).expect("db");
    assert_eq!(unconsumed.len(), 2, "at most two unconsumed per peer");
    // the one given out longest ago (Phase 5 patch 2; before, the newest)
    assert_eq!(k(&resp[2]), kp_a);
    assert_eq!(k(&resp[3]), k(&resp[0]));

    // KeyPackage bytes travel only to the peer they were issued to.
    let mut issued: BTreeMap<Npub, BTreeSet<[u8; 32]>> = BTreeMap::new();
    for p in ["alice", "carol"] {
        let npub = net.npub(p);
        let refs = net.n("bob").db().kp_unconsumed(&npub).expect("db");
        issued.insert(npub, refs.iter().map(|r| r.kp_ref).collect());
    }
    let mut checked = 0;
    for s in net.log.iter().filter(|s| s.from == bi) {
        let Ok(f) = Frame::decode(&s.bytes) else {
            continue;
        };
        if f.t != FrameType::KpResp {
            continue;
        }
        let r = KpResp::decode(&f.body).expect("KP_RESP");
        let to = net.nodes[s.to.expect("to a node")].npub;
        let kref: [u8; 32] = Sha256::digest(k(&r)).into();
        for (peer, refs) in &issued {
            assert_eq!(
                refs.contains(&kref),
                *peer == to,
                "KeyPackage sent to its peer only"
            );
        }
        checked += 1;
    }
    report(&format!(
        "K2 two peers got different KeyPackages; a repeated request id got the same; requests 3 and 4 got the two unconsumed ones in turn (2 per peer); {checked} KP_RESP each to its issuing peer only"
    ));
    g0(&net, "k2");
}

/// A proof signer that signs for any account with another key.
struct ForeignSigner(SigningKey);

impl AccountIdentityProofSigner for ForeignSigner {
    fn sign_account_identity_proof(
        &self,
        request: &AccountIdentityProofRequest,
    ) -> Result<[u8; 64], String> {
        let sig = self
            .0
            .sign_prehash(&request.proof_event_id()?)
            .map_err(|e| e.to_string())?;
        Ok(sig.to_bytes())
    }
}

/// A KeyPackage naming `account` whose proof is signed by another key, if
/// the engine builds one at all.
fn foreign_proof_kp(account: &Npub) -> Option<Vec<u8>> {
    let storage = inim_mls::storage_sqlite::SqliteAccountStorage::in_memory().ok()?;
    let other = SigningKey::from_slice(key_of("nostr/mallory").expose()).ok()?;
    let mut engine = EngineBuilder::new(storage)
        .identity(account.to_vec())
        .account_identity_proof_signer(Arc::new(ForeignSigner(other)))
        .supported_app_components(inim_mls::INIM_APP_COMPONENTS)
        .peeler(Box::new(inim_mls::I2pPeeler))
        .build()
        .ok()?;
    engine.fresh_key_package().ok().map(|k| k.bytes)
}

#[test]
fn k3_invalid_refused() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 23).expect("net");
    let bob = net.npub("bob");
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let bob_dest = net.nodes[bi].dest;
    // Forgeries: Carol's KeyPackage, Bob's with one byte changed, Bob's
    // identity with a proof by another key.
    let carol_kp = net
        .n("carol")
        .host_mut()
        .engine
        .fresh_key_package()
        .expect("kp")
        .bytes;
    let mut tampered = net
        .n("bob")
        .host_mut()
        .engine
        .fresh_key_package()
        .expect("kp")
        .bytes;
    let mid = tampered.len() / 2;
    tampered[mid] ^= 0x01;
    let foreign = foreign_proof_kp(&bob);
    let mut forged: Vec<(&str, Vec<u8>)> = vec![("other npub", carol_kp), ("tampered", tampered)];
    if let Some(f) = &foreign {
        forged.push(("proof by another key", f.clone()));
    }
    // Bob's real answers are lost; forged ones arrive instead.
    let quiet = Rc::new(Cell::new(true));
    let q2 = quiet.clone();
    net.drop_filter = Some(Box::new(move |s| {
        q2.get()
            && s.from == bi
            && s.to == Some(ai)
            && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::KpResp)
    }));
    let op = net
        .call("alice", |n, now| n.create_group("", &[bob], &[], now))
        .expect("create");
    let mut answered = BTreeSet::new();
    let mut sent = 0;
    for _ in 0..20_000 {
        net.step().expect("step");
        let fetch = net
            .log
            .iter()
            .rev()
            .filter(|s| s.from == ai && s.to == Some(bi))
            .filter_map(|s| Frame::decode(&s.bytes).ok())
            .find(|f| f.t == FrameType::KpFetch);
        if let Some(f) = fetch
            && answered.insert(f.id)
        {
            let (_, kp) = &forged[sent % forged.len()];
            let body = KpResp {
                q: f.id,
                result: KpResult::KeyPackage(kp.clone()),
            }
            .encode()
            .expect("body");
            let frame = Frame::new(FrameType::KpResp, [0x33; 16], body)
                .encode()
                .expect("frame");
            net.inject(bob_dest, ai, &frame).expect("inject");
            sent += 1;
        }
        let failed = net
            .events("alice")
            .into_iter()
            .any(|e| matches!(e, NodeEvent::OpFailed { op: o, .. } if o == op));
        if failed {
            break;
        }
    }
    assert_eq!(
        sent, 6,
        "six forged KeyPackages refused, then the operation failed"
    );
    let n = net.n("alice");
    let refused = n.stat("kp_invalid") + n.stat("kp_expired") + n.stat("relay_list_not_inim");
    assert_eq!(refused, 6);
    assert!(
        n.host().storage.list_groups().expect("groups").is_empty(),
        "no group created"
    );
    quiet.set(false);
    report(&format!(
        "K3 forged KeyPackages refused (kp_invalid): {:?}{}; no group created; operation failed after 6",
        forged.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
        if foreign.is_none() {
            " (the engine would not build a KeyPackage with a foreign proof)"
        } else {
            ""
        }
    ));
    g0(&net, "k3");
}

#[test]
fn k4_consumed() {
    let mut net = SimNet::new(&["alice", "bob"], 24).expect("net");
    let _group = found(&mut net, "alice", &["bob"], &[]);
    let alice = net.npub("alice");
    let resp: Vec<Vec<u8>> = frames(&net, "bob", "alice", 0)
        .into_iter()
        .filter(|(_, f)| f.t == FrameType::KpResp)
        .filter_map(
            |(_, f)| match KpResp::decode(&f.body).expect("KP_RESP").result {
                KpResult::KeyPackage(k) => Some(k),
                KpResult::Error(_) => None,
            },
        )
        .collect();
    assert_eq!(resp.len(), 1);
    let kref: [u8; 32] = Sha256::digest(&resp[0]).into();
    let n = net.n("bob");
    assert_eq!(
        n.db().kp_state(&kref).expect("db"),
        (1, 1),
        "issuer's record consumed"
    );
    assert!(n.db().kp_unconsumed(&alice).expect("db").is_empty());
    let owned = n.host().engine.durably_owned_key_packages().expect("owned");
    assert!(
        !owned.iter().any(|k| k.bytes == resp[0]),
        "private material gone"
    );
    report(
        "K4 after the join the invitee's engine holds no private material of the KeyPackage and its kp_issued record is consumed",
    );
    g0(&net, "k4");
}

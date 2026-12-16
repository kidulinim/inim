//! Vectors (AC-P3-D08): X1 BIP-340, X2 Marmot app events, X3 MDK portable
//! vectors over the INIM binding, X4 no relay list (AC-T-23); AC-T-22: X5
//! the Marmot account-proof vector, X7 INIM's KeyPackages, Welcomes and
//! group messages decoded independently.
mod support;

use std::sync::Arc;

use inim_mls::cgka_engine::EngineBuilder;
use inim_mls::cgka_traits::app_components::{
    AppComponentData, GROUP_ADMIN_POLICY_COMPONENT_ID, GROUP_LIFECYCLE_COMPONENT_ID,
    GROUP_PROFILE_COMPONENT_ID, NOSTR_ROUTING_COMPONENT_ID,
};
use inim_mls::cgka_traits::app_event::{MarmotAppEvent, canonical_event_id};
use inim_mls::cgka_traits::engine::{CgkaEngine, CreateGroupRequest, KeyPackage};
use inim_mls::cgka_traits::group::ProtocolProfile;
use inim_mls::cgka_traits::{NostrRoutingV1, encode_nostr_routing_v1};
use inim_node::db::Direction;
use inim_node::profile::ProfileFields;
use inim_node::sim::{SimNet, key_of};
use inim_node::{NodeEvent, Npub};
use k256::schnorr::{Signature, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use support::*;

fn h(s: &str) -> Vec<u8> {
    hex::decode(s).expect("hex")
}

#[test]
fn x1_bip340() {
    let csv = include_str!("data/bip340-test-vectors.csv");
    // The published file has CRLF line ends; a patch or checkout may turn
    // them into LF, so the hash is taken over the CRLF form.
    let crlf = csv.replace("\r\n", "\n").replace('\n', "\r\n");
    let digest = hex::encode(Sha256::digest(crlf.as_bytes()));
    assert_eq!(
        digest, "34c9d1d9c3a88d524bc80778540dc43f8306ec249a7485293063c376db851c2d",
        "the BIP-340 vectors file is the published one"
    );
    let mut signed = 0;
    let mut verified = 0;
    let mut rows = 0;
    for line in csv.lines().skip(1).map(|l| l.trim_end_matches('\r')) {
        let c: Vec<&str> = line.split(',').collect();
        let (sk, pk, aux, msg, sig, ok) = (c[1], c[2], c[3], c[4], c[5], c[6] == "TRUE");
        let msg = h(msg);
        let sig_bytes = h(sig);
        rows += 1;
        if !sk.is_empty() {
            let key = SigningKey::from_slice(&h(sk)).expect("secret key");
            assert_eq!(
                hex::encode_upper(key.verifying_key().to_bytes()),
                pk,
                "row {}",
                c[0]
            );
            let aux: [u8; 32] = h(aux).try_into().expect("aux");
            let s = key.sign_raw(&msg, &aux).expect("sign");
            assert_eq!(s.to_bytes().to_vec(), sig_bytes, "row {} signature", c[0]);
            signed += 1;
        }
        let result = VerifyingKey::from_slice(&h(pk))
            .ok()
            .zip(Signature::try_from(sig_bytes.as_slice()).ok())
            .is_some_and(|(vk, s)| vk.verify_raw(&msg, &s).is_ok());
        assert_eq!(result, ok, "row {} verification", c[0]);
        verified += 1;
    }
    assert_eq!(rows, 19);
    report(&format!(
        "X1 BIP-340: {rows} vectors, {signed} signatures reproduced with the given aux randomness, {verified} verifications as expected (k256, the account-proof and profile signer)"
    ));
}

#[test]
fn x2_marmot_app_event() {
    // foundation/application-messages.md at 487afcd1, "Group system events".
    let pubkey = "79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
    let content = r#"{"v":1,"system_type":"group_disbanded","text":"Group disbanded","data":{"actor":"79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798"}}"#;
    let tags = vec![vec!["system".to_owned(), "group_disbanded".to_owned()]];
    let want = "126e47076e4d0a75ed260b279c33ed433acd764fc80e2de2e0315a64116d1f52";
    let ev = MarmotAppEvent::new(pubkey, 1_700_000_000, 1210, tags.clone(), content);
    assert_eq!(ev.id, want);
    assert_eq!(
        canonical_event_id(pubkey, 1_700_000_000, 1210, &tags, content),
        want
    );
    let preimage = format!(
        r#"[0,"{pubkey}",1700000000,1210,[["system","group_disbanded"]],{}]"#,
        serde_json::to_string(content).expect("json")
    );
    assert_eq!(hex::encode(Sha256::digest(preimage.as_bytes())), want);

    // A profile update crosses the engine unchanged.
    let mut net = SimNet::new(&["alice", "bob"], 32).expect("net");
    let group = found(&mut net, "alice", &["bob"], &[]);
    let fields = ProfileFields {
        name: Some("alice".into()),
        about: Some("x2".into()),
        ..ProfileFields::default()
    };
    net.call("alice", |n, now| n.set_profile(&fields, now))
        .expect("profile");
    assert!(net.settle(60_000).expect("settle"));
    let sent = rows(&mut net, "alice", &group)
        .into_iter()
        .find(|r| r.direction == Direction::Out && r.kind == 30078)
        .expect("sent");
    let got = rows(&mut net, "bob", &group)
        .into_iter()
        .find(|r| r.direction == Direction::In && r.kind == 30078)
        .expect("received");
    assert_eq!(got.payload, sent.payload, "byte for byte");
    assert_eq!(got.app_event_id, sent.app_event_id);
    report(&format!(
        "X2 kind-1210 example reproduces id {want} (MDK and the canonical preimage); a {}-byte profile.update app event crossed the engine unchanged",
        sent.payload.len()
    ));
    g0(&net, "x2");
}

#[test]
fn x3_mdk_vectors() {
    let v: serde_json::Value = serde_json::from_str(include_str!(
        "data/mdk-v0.23.0-current-profile-required-set.v1.json"
    ))
    .expect("vector");
    assert_eq!(v["scenario_name"], "current-profile-required-set/v1");
    assert_eq!(v["application_profile"]["name"], "current");
    let clients: Vec<String> = v["scenario"]["clients"]
        .as_array()
        .expect("clients")
        .iter()
        .map(|c| c.as_str().expect("name").to_owned())
        .collect();
    let names: Vec<&str> = clients.iter().map(String::as_str).collect();
    let mut net = SimNet::new(&names, 33).expect("net");
    let mut group: Option<Vec<u8>> = None;
    let mut t = net.now / 1000;
    for step in v["scenario"]["steps"].as_array().expect("steps") {
        match step["type"].as_str().expect("type") {
            "create_group" => {
                let creator = step["creator"].as_str().expect("creator");
                let invitees: Vec<Npub> = step["invitees"]
                    .as_array()
                    .expect("invitees")
                    .iter()
                    .map(|i| net.npub(i.as_str().expect("invitee")))
                    .collect();
                let name = step["name"].as_str().expect("name").to_owned();
                let op = net
                    .call(creator, |n, now| n.create_group(&name, &invitees, &[], now))
                    .expect("create");
                assert!(net.settle(600_000).expect("settle"));
                group = net.events(creator).into_iter().find_map(|e| match e {
                    NodeEvent::GroupCreated { op: o, group } if o == op => Some(group),
                    _ => None,
                });
            }
            "deliver_all" | "tick" | "observe" => {
                assert!(net.settle(600_000).expect("settle"));
            }
            "send_app_message" => {
                let g = group.clone().expect("group");
                let sender = step["sender"].as_str().expect("sender");
                t += 1;
                say(
                    &mut net,
                    sender,
                    &g,
                    step["payload"].as_str().expect("payload"),
                    t,
                );
            }
            other => panic!("step {other} is not supported by this replay"),
        }
    }
    let g = group.expect("group");
    for o in v["expected_outcomes"].as_array().expect("outcomes") {
        let c = o["client"].as_str().expect("client");
        let s = snapshot(&mut net, c, &g);
        assert_eq!(s.epoch, o["epoch"].as_u64().expect("epoch"), "{c} epoch");
        assert_eq!(
            s.leaves.len() as u64,
            o["member_count"].as_u64().expect("count"),
            "{c} members"
        );
        let got: Vec<String> = texts(&mut net, c, &g).into_iter().map(|(_, t)| t).collect();
        let want: Vec<String> = o["received_payloads"]
            .as_array()
            .expect("payloads")
            .iter()
            .map(|p| p.as_str().expect("payload").to_owned())
            .collect();
        assert_eq!(got, want, "{c} received");
    }
    // The pinned required set.
    let hexes = |k: &str| -> Vec<u16> {
        v["application_profile"][k]
            .as_array()
            .expect("list")
            .iter()
            .map(|x| {
                u16::from_str_radix(x.as_str().expect("hex").trim_start_matches("0x"), 16)
                    .expect("u16")
            })
            .collect()
    };
    let s = snapshot(&mut net, names[0], &g);
    for e in hexes("required_group_context_extensions") {
        assert!(
            s.required_capabilities.extensions.contains(&e),
            "extension {e:#06x}"
        );
    }
    for p in hexes("required_proposals") {
        assert!(
            s.required_capabilities.proposals.contains(&p),
            "proposal {p:#06x}"
        );
    }
    for c in hexes("required_group_context_state_components") {
        assert!(
            s.app_components.iter().any(|a| a.component_id == c),
            "component {c:#06x}"
        );
    }
    for c in hexes("leaf_only_app_components") {
        assert!(
            s.leaves
                .iter()
                .all(|l| l.capabilities.app_components.contains(&c)),
            "leaf component {c:#06x}"
        );
    }
    let others = include_str!("data/mdk-v0.23.0-vectors.tsv");
    let mut listed = 0;
    for line in others.lines().filter(|l| !l.starts_with('#')) {
        report(&format!("X3 {}", line.replace('\t', " | ")));
        listed += 1;
    }
    assert_snapshots_equal(&mut net, &names, &g);
    report(&format!(
        "X3 current-profile-required-set/v1 replayed over the binding: outcomes as expected, required set {:?} present; {} vectors listed",
        s.required_capabilities, listed
    ));
    g0(&net, "x3");
}

/// X5 (AC-T-22, account proofs): the Marmot account-identity-proof v2
/// signing vector (`app-components/account-identity-proof-v2.md` at
/// `487afcd1`, "Signing test vector"; component `0x8009`) through the code
/// INIM proves accounts with: MDK's proof event, INIM's signer
/// (`NostrProofSigner`, k256), and an independent reconstruction of the
/// NIP-01 event from the spec text.
#[test]
fn x5_account_proof_vector() {
    use inim_mls::cgka_engine::account_identity_proof::{
        AccountIdentityProofRequest, AccountIdentityProofSigner,
    };
    let pubkey = "f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9";
    let mls_key = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    let serialization = r#"[0,"f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9",1700000000,450,[["d","marmot.account-identity-proof.v2"],["component","0x8009"],["ciphersuite","0x0001"],["signature_scheme","0x0807"],["mls_signature_key","000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"]],"Authorize this MLS leaf key for my Marmot account"]"#;
    let event_id = "b7e9a15dd85990fb0f49c33db3cc9875f73986207b038404ceb6b7fec4e0af6b";
    let signature = "c5315d3c85b9d4907cb03395a2a97b3ba2eab393f8e45b13a5d5233acedac60a51d2a295e1b1b5ee372d18a49bdb8041a7dba9dedce722c7c6f712f78bbdfb5d";
    let component = "f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9000000006553f100c5315d3c85b9d4907cb03395a2a97b3ba2eab393f8e45b13a5d5233acedac60a51d2a295e1b1b5ee372d18a49bdb8041a7dba9dedce722c7c6f712f78bbdfb5d";
    let created_at = 1_700_000_000u64;

    // The spec's serialization, rebuilt independently from its rules.
    let rebuilt = serde_json::to_string(&serde_json::json!([
        0,
        pubkey,
        created_at,
        450,
        [
            ["d", "marmot.account-identity-proof.v2"],
            ["component", "0x8009"],
            ["ciphersuite", "0x0001"],
            ["signature_scheme", "0x0807"],
            ["mls_signature_key", mls_key]
        ],
        "Authorize this MLS leaf key for my Marmot account"
    ]))
    .expect("json");
    assert_eq!(rebuilt, serialization);
    assert_eq!(
        hex::encode(Sha256::digest(serialization.as_bytes())),
        event_id
    );

    // MDK's proof event (the engine builds every INIM leaf's proof with it).
    let request = AccountIdentityProofRequest {
        account_identity: h(pubkey),
        mls_signature_public_key: h(mls_key),
        ciphersuite: 0x0001,
        signature_scheme: 0x0807,
        created_at,
        protocol_profile: ProtocolProfile::Current,
    };
    assert_eq!(
        hex::encode(request.proof_event_id().expect("event id")),
        event_id
    );

    // INIM's signer (BIP-340 with all-zero auxiliary randomness, as the
    // vector) reproduces the signature, so the 104-byte component data
    // (signer_pubkey ‖ u64 created_at ‖ signature) is the vector's.
    let mut three = [0u8; 32];
    three[31] = 3;
    let signer =
        inim_mls::NostrProofSigner::new(&inim_core::Key32::from_bytes(three)).expect("test key");
    assert_eq!(hex::encode(signer.member_id().as_slice()), pubkey);
    let sig = signer
        .sign_account_identity_proof(&request)
        .expect("signature");
    assert_eq!(hex::encode(sig), signature);
    let mut data = h(pubkey);
    data.extend_from_slice(&created_at.to_be_bytes());
    data.extend_from_slice(&sig);
    assert_eq!(data.len(), 104);
    assert_eq!(hex::encode(&data), component);

    // It verifies under the account key; any changed signed input does not.
    let vk = VerifyingKey::from_slice(&h(pubkey)).expect("x-only key");
    let s = Signature::try_from(h(signature).as_slice()).expect("signature");
    assert!(vk.verify_raw(&h(event_id), &s).is_ok());
    let mut refused = 0;
    for changed in [
        AccountIdentityProofRequest {
            created_at: created_at + 1,
            ..request.clone()
        },
        AccountIdentityProofRequest {
            mls_signature_public_key: vec![0x11; 32],
            ..request.clone()
        },
        AccountIdentityProofRequest {
            ciphersuite: 0x0003,
            ..request.clone()
        },
    ] {
        let id = changed.proof_event_id().expect("event id");
        assert!(vk.verify_raw(&id, &s).is_err());
        refused += 1;
    }
    report(&format!(
        "X5 account-identity-proof v2 vector (Marmot 487afcd1): serialization, event id {event_id}, INIM's signature and the 104-byte component reproduced byte for byte; {refused} changed inputs refused"
    ));
}

/// A reader of RFC 9420 TLS presentation-language bytes, written for X7
/// from the RFC (§2.1.2 variable-size vectors), independent of OpenMLS.
struct Tls<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Tls<'a> {
    fn new(b: &'a [u8]) -> Self {
        Tls { b, at: 0 }
    }
    fn take(&mut self, n: usize) -> &'a [u8] {
        assert!(self.at + n <= self.b.len(), "truncated at {}", self.at);
        let s = &self.b[self.at..self.at + n];
        self.at += n;
        s
    }
    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn u16(&mut self) -> u16 {
        u16::from_be_bytes(self.take(2).try_into().expect("2"))
    }
    fn u32(&mut self) -> u32 {
        u32::from_be_bytes(self.take(4).try_into().expect("4"))
    }
    fn u64(&mut self) -> u64 {
        u64::from_be_bytes(self.take(8).try_into().expect("8"))
    }
    /// A variable-size vector `<V>`: a minimal QUIC-style varint length.
    fn v(&mut self) -> &'a [u8] {
        let first = self.u8();
        let (len, min) = match first >> 6 {
            0 => (u64::from(first & 0x3f), 0),
            1 => ((u64::from(first & 0x3f) << 8) | u64::from(self.u8()), 64),
            2 => {
                let rest = self.take(3);
                (
                    (u64::from(first & 0x3f) << 24)
                        | (u64::from(rest[0]) << 16)
                        | (u64::from(rest[1]) << 8)
                        | u64::from(rest[2]),
                    16384,
                )
            }
            _ => panic!("invalid varint prefix"),
        };
        assert!(len >= min, "varint not minimal");
        self.take(usize::try_from(len).expect("len"))
    }
    fn u16s(&mut self) -> Vec<u16> {
        let mut r = Tls::new(self.v());
        let mut out = Vec::new();
        while !r.done() {
            out.push(r.u16());
        }
        out
    }
    fn done(&self) -> bool {
        self.at == self.b.len()
    }
}

/// RFC 9420 §5.1.2 `SignWithLabel` content and §5.2 `RefHash` input.
fn labelled(label: &str, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in [format!("MLS 1.0 {label}").as_bytes(), content] {
        let n = part.len();
        if n < 64 {
            out.push(u8::try_from(n).expect("n"));
        } else if n < 16384 {
            out.extend_from_slice(&(0x4000 | u16::try_from(n).expect("n")).to_be_bytes());
        } else {
            out.extend_from_slice(&(0x8000_0000 | u32::try_from(n).expect("n")).to_be_bytes());
        }
        out.extend_from_slice(part);
    }
    out
}

fn ed25519_ok(key: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    let (Ok(k), Ok(s)) = (<[u8; 32]>::try_from(key), <[u8; 64]>::try_from(sig)) else {
        return false;
    };
    ed25519_dalek::VerifyingKey::from_bytes(&k).is_ok_and(|vk| {
        vk.verify_strict(msg, &ed25519_dalek::Signature::from_bytes(&s))
            .is_ok()
    })
}

/// What X7 reads from a LeafNode with `leaf_node_source = key_package`.
struct Leaf {
    signature_key: Vec<u8>,
    identity: Vec<u8>,
    components: Vec<u16>,
    proof: Vec<u8>,
}

/// Reads and checks a KeyPackage-sourced LeafNode against RFC 9420 §7.2 and
/// Marmot (`foundation/key-packages.md`, account-identity-proof v2).
fn read_leaf(r: &mut Tls) -> Leaf {
    let start = r.at;
    assert_eq!(r.v().len(), 32, "X25519 encryption_key");
    let signature_key = r.v().to_vec();
    assert_eq!(signature_key.len(), 32, "Ed25519 signature_key");
    assert_eq!(r.u16(), 1, "basic credential");
    let identity = r.v().to_vec();
    assert_eq!(identity.len(), 32, "raw x-only account key");
    let versions = r.u16s();
    let suites = r.u16s();
    let extensions = r.u16s();
    let proposals = r.u16s();
    let credentials = r.u16s();
    assert!(versions.contains(&1) && suites.contains(&1) && credentials.contains(&1));
    assert!(
        extensions.contains(&0x0006),
        "app_data_dictionary advertised"
    );
    assert!(proposals.contains(&0x0008), "app_data_update advertised");
    assert_eq!(r.u8(), 1, "leaf_node_source key_package");
    let (not_before, not_after) = (r.u64(), r.u64());
    assert!(not_before < not_after, "lifetime");
    let mut ext = Tls::new(r.v());
    let mut dictionaries = 0;
    let (mut components, mut proofs) = (Vec::new(), Vec::new());
    while !ext.done() {
        let t = ext.u16();
        let data = ext.v();
        if t != 0x0006 {
            continue;
        }
        dictionaries += 1;
        let mut d = Tls::new(data);
        let mut list = Tls::new(d.v());
        assert!(d.done());
        while !list.done() {
            let id = list.u16();
            let value = list.v();
            match id {
                0x0001 => {
                    let mut ids = Tls::new(value);
                    components = ids.u16s();
                    assert!(ids.done());
                }
                0x8009 => proofs.push(value.to_vec()),
                _ => {}
            }
        }
    }
    let tbs_end = r.at;
    let signature = r.v().to_vec();
    assert_eq!(dictionaries, 1, "one app_data_dictionary in the leaf");
    assert_eq!(proofs.len(), 1, "exactly one 0x8009 data entry");
    assert!(ed25519_ok(
        &signature_key,
        &labelled("LeafNodeTBS", &r.b[start..tbs_end]),
        &signature
    ));
    Leaf {
        signature_key,
        identity,
        components,
        proof: proofs.remove(0),
    }
}

/// The 0x8009 proof checked by the v2 rules from the spec text alone.
fn proof_verifies(leaf: &Leaf) -> bool {
    let p = &leaf.proof;
    if p.len() != 104 || p[..32] != leaf.identity[..] {
        return false;
    }
    let created_at = u64::from_be_bytes(p[32..40].try_into().expect("8"));
    let serialization = serde_json::to_string(&serde_json::json!([
        0,
        hex::encode(&leaf.identity),
        created_at,
        450,
        [
            ["d", "marmot.account-identity-proof.v2"],
            ["component", "0x8009"],
            ["ciphersuite", "0x0001"],
            ["signature_scheme", "0x0807"],
            ["mls_signature_key", hex::encode(&leaf.signature_key)]
        ],
        "Authorize this MLS leaf key for my Marmot account"
    ]))
    .expect("json");
    let id: [u8; 32] = Sha256::digest(serialization.as_bytes()).into();
    let (Ok(vk), Ok(sig)) = (
        VerifyingKey::from_slice(&leaf.identity),
        Signature::try_from(&p[40..]),
    ) else {
        return false;
    };
    vk.verify_raw(&id, &sig).is_ok()
}

/// An `MLSMessage` header: `version = mls10`, then the wire format.
fn mls_message(r: &mut Tls) -> u16 {
    assert_eq!(r.u16(), 1, "mls10");
    r.u16()
}

/// X7 (AC-T-22, KeyPackages, Welcomes, group messages): the objects an INIM
/// node puts on the wire, decoded by the RFC 9420 reader above and checked
/// against RFC 9420 and Marmot — a KeyPackage from `KP_RESP`, the Welcome
/// made from it, a commit and an application message (opened from their
/// group wrap, ADR-021 item 1).
#[test]
fn x7_inim_objects_are_marmot_objects() {
    use inim_wire::{EventBody, EventKind, FrameType};
    let mut net = SimNet::new(&["alice", "bob"], 37).expect("net");
    let bob = net.npub("bob");

    // KeyPackage.
    let op = net
        .call("alice", |n, now| n.fetch_key_package(bob, now))
        .expect("fetch");
    assert!(net.settle(60_000).expect("settle"));
    let kp = net
        .events("alice")
        .into_iter()
        .find_map(|e| match e {
            NodeEvent::KeyPackage {
                op: o, key_package, ..
            } if o == op => Some(key_package),
            _ => None,
        })
        .expect("KeyPackage");
    let mut r = Tls::new(&kp);
    assert_eq!(mls_message(&mut r), 5, "mls_key_package");
    let kp_start = r.at;
    assert_eq!(r.u16(), 1, "KeyPackage version mls10");
    assert_eq!(r.u16(), 0x0001, "cipher suite");
    assert_eq!(r.v().len(), 32, "X25519 init_key");
    let leaf = read_leaf(&mut r);
    let mut kp_ext = Tls::new(r.v());
    let mut last_resort = false;
    while !kp_ext.done() {
        let t = kp_ext.u16();
        let data = kp_ext.v();
        if t == 0x0006 {
            let mut d = Tls::new(data);
            let mut list = Tls::new(d.v());
            while !list.done() {
                last_resort |= list.u16() == 0x0004;
                list.v();
            }
        }
    }
    let kp_tbs_end = r.at;
    let kp_sig = r.v().to_vec();
    assert!(r.done(), "KeyPackage consumed exactly");
    assert!(ed25519_ok(
        &leaf.signature_key,
        &labelled("KeyPackageTBS", &kp[kp_start..kp_tbs_end]),
        &kp_sig
    ));
    assert_eq!(
        leaf.identity,
        bob.to_vec(),
        "credential = the peer's account"
    );
    assert!(leaf.components.contains(&0x8009), "0x8009 advertised");
    assert!(!leaf.components.contains(&0x8004), "no Nostr routing");
    assert!(proof_verifies(&leaf), "0x8009 proof (v2 rules)");
    let kp_ref: [u8; 32] = Sha256::digest(labelled("KeyPackage Reference", &kp[kp_start..])).into();

    // The Welcome made from exactly that KeyPackage.
    let since = net.log.len();
    let op = net
        .call("alice", |n, now| {
            n.create_group_with("x7", &[], vec![kp.clone()], &[], now)
        })
        .expect("create");
    assert!(net.settle(600_000).expect("settle"));
    let group = net
        .events("alice")
        .into_iter()
        .find_map(|e| match e {
            NodeEvent::GroupCreated { op: o, group } if o == op => Some(group),
            _ => None,
        })
        .expect("group");
    let events = |net: &SimNet, since: usize| -> Vec<EventBody> {
        frames(net, "alice", "bob", since)
            .into_iter()
            .filter(|(_, f)| f.t == FrameType::Event && f.frag.is_none())
            .map(|(_, f)| EventBody::decode(&f.body).expect("event"))
            .collect()
    };
    let welcome = events(&net, since)
        .into_iter()
        .find(|e| e.kind == EventKind::Welcome)
        .expect("Welcome EVENT")
        .m;
    let mut r = Tls::new(&welcome);
    assert_eq!(mls_message(&mut r), 3, "mls_welcome");
    assert_eq!(r.u16(), 0x0001, "cipher suite");
    let mut secrets = Tls::new(r.v());
    let mut refs = Vec::new();
    while !secrets.done() {
        refs.push(secrets.v().to_vec());
        assert_eq!(secrets.v().len(), 32, "X25519 kem_output");
        assert!(!secrets.v().is_empty(), "group secrets ciphertext");
    }
    assert!(!r.v().is_empty(), "encrypted_group_info");
    assert!(r.done(), "Welcome consumed exactly");
    assert_eq!(
        refs,
        vec![kp_ref.to_vec()],
        "one secret, for that KeyPackageRef"
    );

    // A commit and an application message, opened from their group wrap.
    let gid = inim_mls::cgka_traits::types::GroupId::new(group.clone());
    let e1 = epoch(&mut net, "alice", &group);
    let key = net.n("bob").host().exporter(&gid).expect("key");
    let since = net.log.len();
    net.call("alice", |n, now| n.rename(&group, "x7 commit", now))
        .expect("rename");
    assert!(net.settle(60_000).expect("settle"));
    let commit = events(&net, since)
        .into_iter()
        .find(|e| matches!(e.kind, EventKind::Group { .. }))
        .expect("commit EVENT");
    let commit = inim_mls::unwrap_group_bytes(&key, &commit.m).expect("opens");
    let mut r = Tls::new(&commit);
    assert_eq!(mls_message(&mut r), 1, "a commit is a public_message");
    assert_eq!(r.v(), group.as_slice(), "group_id");
    assert_eq!(r.u64(), e1, "epoch");
    assert_eq!(r.u8(), 1, "sender member");
    let sender_leaf = r.u32();
    assert!(r.v().len() < 4096, "authenticated_data");
    assert_eq!(r.u8(), 3, "content_type commit");
    r.v(); // proposals
    if r.u8() == 1 {
        let path_leaf_start = r.at;
        // UpdatePath leaf: source commit, so not read_leaf; skip by fields.
        r.v();
        r.v();
        r.u16();
        r.v();
        for _ in 0..5 {
            r.v();
        }
        assert_eq!(r.u8(), 3, "update path leaf source commit");
        r.v(); // parent_hash
        r.v(); // extensions
        r.v(); // signature
        assert!(r.at > path_leaf_start);
        r.v(); // nodes
    }
    assert_eq!(r.v().len(), 64, "Ed25519 signature");
    assert_eq!(r.v().len(), 32, "confirmation_tag");
    assert_eq!(r.v().len(), 32, "membership_tag");
    assert!(r.done(), "commit consumed exactly");

    let e2 = epoch(&mut net, "alice", &group);
    let key = net.n("bob").host().exporter(&gid).expect("key");
    let since = net.log.len();
    say_now(&mut net, "alice", &group, "x7 application");
    assert!(net.settle(60_000).expect("settle"));
    let app = events(&net, since)
        .into_iter()
        .find(|e| matches!(e.kind, EventKind::Group { .. }))
        .expect("app EVENT");
    let app = inim_mls::unwrap_group_bytes(&key, &app.m).expect("opens");
    let mut r = Tls::new(&app);
    assert_eq!(
        mls_message(&mut r),
        2,
        "an application message is a private_message"
    );
    assert_eq!(r.v(), group.as_slice(), "group_id");
    assert_eq!(r.u64(), e2, "epoch");
    assert_eq!(r.u8(), 1, "content_type application");
    r.v(); // authenticated_data
    assert!(!r.v().is_empty(), "encrypted_sender_data");
    assert!(!r.v().is_empty(), "ciphertext");
    assert!(r.done(), "application message consumed exactly");
    assert!(
        texts(&mut net, "bob", &group)
            .iter()
            .any(|(_, t)| t == "x7 application")
    );
    report(&format!(
        "X7 INIM objects decoded by an RFC 9420 reader: KeyPackage {} B (suite 0x0001, leaf and package signatures, 0x8009 proof by the v2 rules, components {:?}, last resort {last_resort}); Welcome {} B with one secret for its KeyPackageRef; commit {} B public_message (epoch {e1}, sender leaf {sender_leaf}); application {} B private_message (epoch {e2})",
        kp.len(),
        leaf.components,
        welcome.len(),
        commit.len(),
        app.len()
    ));
    g0(&net, "x7");
}

#[test]
fn x4_no_relay_list() {
    let mut net = SimNet::new(&["alice", "bob"], 34).expect("net");
    let bob = net.npub("bob");
    let op = net
        .call("alice", |n, now| n.fetch_key_package(bob, now))
        .expect("fetch");
    assert!(net.settle(60_000).expect("settle"));
    let kp = net
        .events("alice")
        .into_iter()
        .find_map(|e| match e {
            NodeEvent::KeyPackage {
                op: o, key_package, ..
            } if o == op => Some(key_package),
            _ => None,
        })
        .expect("KeyPackage");
    let meta = inim_mls::cgka_engine::key_package_metadata(
        &KeyPackage::new(kp.clone()).with_protocol_profile(ProtocolProfile::Current),
    )
    .expect("metadata");
    assert!(!meta.app_components.contains(&NOSTR_ROUTING_COMPONENT_ID));
    // An engine that does speak Nostr routing cannot found a group requiring
    // it with an INIM member.
    let storage = inim_mls::storage_sqlite::SqliteAccountStorage::in_memory().expect("storage");
    let nostr = key_of("nostr/relay-user");
    let signer = inim_mls::NostrProofSigner::new(&nostr).expect("signer");
    let mut foreign = EngineBuilder::new(storage)
        .identity(signer.member_id().as_slice().to_vec())
        .account_identity_proof_signer(Arc::new(signer))
        .supported_app_components([
            GROUP_PROFILE_COMPONENT_ID,
            GROUP_ADMIN_POLICY_COMPONENT_ID,
            GROUP_LIFECYCLE_COMPONENT_ID,
            NOSTR_ROUTING_COMPONENT_ID,
        ])
        .peeler(Box::new(inim_mls::I2pPeeler))
        .build()
        .expect("foreign engine");
    let routing =
        NostrRoutingV1::new([7u8; 32], vec!["wss://relay.example".into()]).expect("routing");
    let r = foreign.create_group(CreateGroupRequest {
        name: "with relays".into(),
        description: String::new(),
        members: vec![KeyPackage::new(kp).with_protocol_profile(ProtocolProfile::Current)],
        required_features: vec![],
        app_components: vec![AppComponentData {
            component_id: NOSTR_ROUTING_COMPONENT_ID,
            data: encode_nostr_routing_v1(&routing).expect("encode"),
        }],
        initial_admins: vec![],
    });
    assert!(
        r.is_err(),
        "a group requiring 0x8004 cannot add an INIM KeyPackage"
    );
    report(&format!(
        "X4 INIM KeyPackage components {:?} (no 0x8004); a group requiring 0x8004 refused it: {}; frames of every test are scanned for URL schemes (G0 helper)",
        meta.app_components,
        r.err()
            .map(|e| e.to_string())
            .unwrap_or_default()
            .chars()
            .take(120)
            .collect::<String>()
    ));
    g0(&net, "x4");
}

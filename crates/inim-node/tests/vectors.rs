//! Vectors (AC-P3-D08): X1 BIP-340, X2 Marmot app events, X3 MDK portable
//! vectors over the INIM binding, X4 no relay list (AC-T-23).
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

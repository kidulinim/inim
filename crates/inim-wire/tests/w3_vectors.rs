//! W3: byte vectors of the binding. The code builds them; the committed file
//! must equal what it builds, and an independent Python decoder
//! (`crates/ci/wire-vectors.py`) must agree on every vector.
//! `INIM_WIRE_REGEN=1` rewrites the file. Criteria: docs/plans/p3-test-matrix.md.

use std::path::PathBuf;
use std::process::Command;

use inim_cbor::Value as V;
use inim_wire::body::empty_body;
use inim_wire::{
    AckBody, AckEntry, AckLevel, EventBody, EventKind, FRAME_SIZE, Frame, FrameType, HelloBody,
    KpResp, KpResult, OfferState, OfferStateBody, RecoveryBody, RecoverySource, RecoveryStep,
    frame_id_of, group_message_id, split, welcome_id,
};
use serde_json::{Value as J, json};
use sha2::{Digest, Sha256};

fn h(b: &[u8]) -> String {
    hex::encode(b)
}

fn pattern(n: usize, k: usize) -> Vec<u8> {
    (0..n).map(|i| ((i * k + 3) % 256) as u8).collect()
}

fn frame_json(name: &str, f: &Frame, body: J) -> J {
    json!({
        "name": name,
        "hex": h(&f.encode().expect("encode")),
        "frame": {"t": f.t.code(), "type": f.t.name(), "id": h(&f.id),
                  "fr": f.frag.map(|(i, n)| json!([i, n])), "b": h(&f.body)},
        "body": body,
    })
}

fn invalid(name: &str, bytes: Vec<u8>, level: &str) -> J {
    let err = match level {
        "frame" => Frame::decode(&bytes).expect_err(name).category(),
        "event" => EventBody::decode(&bytes).expect_err(name).category(),
        "ack" => AckBody::decode(&bytes).expect_err(name).category(),
        "kp_resp" => KpResp::decode(&bytes).expect_err(name).category(),
        "offer_state" => OfferStateBody::decode(&bytes).expect_err(name).category(),
        "recovery" => RecoveryBody::decode(&bytes).expect_err(name).category(),
        _ => unreachable!(),
    };
    json!({"name": name, "level": level, "hex": h(&bytes), "error": err})
}

fn enc(v: V) -> Vec<u8> {
    inim_cbor::encode(&v).expect("test data")
}

fn build() -> J {
    let mut valid = Vec::new();
    let hello = HelloBody {
        versions: vec![1],
        features: vec!["inim.p3".into()],
        max_frame: FRAME_SIZE as u64,
    };
    valid.push(frame_json(
        "hello",
        &Frame::new(
            FrameType::Hello,
            [1; 16],
            hello.encode().expect("test data"),
        ),
        json!({"vs": [1], "fs": ["inim.p3"], "mf": FRAME_SIZE}),
    ));

    let gm = pattern(352, 5);
    let gid = vec![0x11u8; 32];
    let tid = group_message_id(&gm);
    let ev = EventBody {
        kind: EventKind::Group { g: gid.clone() },
        m: gm.clone(),
    };
    valid.push(frame_json(
        "event_group",
        &Frame::new(
            FrameType::Event,
            frame_id_of(&tid),
            ev.encode().expect("test data"),
        ),
        json!({"k": 0, "g": h(&gid), "m": h(&gm), "transport_id": h(&tid)}),
    ));

    let wm = pattern(1185, 11);
    let recipient = vec![0x22u8; 32];
    let wid = welcome_id(&recipient, &wm);
    let ew = EventBody {
        kind: EventKind::Welcome,
        m: wm.clone(),
    };
    valid.push(frame_json(
        "event_welcome",
        &Frame::new(
            FrameType::Event,
            frame_id_of(&wid),
            ew.encode().expect("test data"),
        ),
        json!({"k": 1, "m": h(&wm), "recipient": h(&recipient), "transport_id": h(&wid)}),
    ));

    let ack1 = AckBody {
        entries: vec![AckEntry {
            id: [0x31; 16],
            level: AckLevel::Received,
            frags: Some(vec![0, 2, 5]),
        }],
        diag: None,
    };
    valid.push(frame_json(
        "ack_received",
        &Frame::new(
            FrameType::Ack,
            [0x30; 16],
            ack1.encode().expect("test data"),
        ),
        json!({"a": [{"i": h(&[0x31; 16]), "l": 0, "f": [0, 2, 5]}]}),
    ));
    let ack0 = AckBody {
        entries: vec![AckEntry {
            id: [0x35; 16],
            level: AckLevel::Received,
            frags: Some(vec![]),
        }],
        diag: None,
    };
    valid.push(frame_json(
        "ack_nothing_held",
        &Frame::new(
            FrameType::Ack,
            [0x36; 16],
            ack0.encode().expect("test data"),
        ),
        json!({"a": [{"i": h(&[0x35; 16]), "l": 0, "f": []}]}),
    ));
    let ack2 = AckBody {
        entries: vec![
            AckEntry {
                id: [0x32; 16],
                level: AckLevel::Delivered,
                frags: None,
            },
            AckEntry {
                id: [0x33; 16],
                level: AckLevel::Received,
                frags: None,
            },
        ],
        diag: Some((7, [1, 2, 3, 4, 5, 6, 7, 8])),
    };
    valid.push(frame_json("ack_delivered_diag", &Frame::new(FrameType::Ack, [0x34; 16], ack2.encode().expect("test data")),
        json!({"a": [{"i": h(&[0x32; 16]), "l": 1}, {"i": h(&[0x33; 16]), "l": 0}], "d": [7, "0102030405060708"]})));
    let ack3 = AckBody {
        entries: vec![AckEntry {
            id: [0x35; 16],
            level: AckLevel::Unreadable,
            frags: None,
        }],
        diag: Some((9, [8, 7, 6, 5, 4, 3, 2, 1])),
    };
    valid.push(frame_json(
        "ack_unreadable",
        &Frame::new(
            FrameType::Ack,
            [0x36; 16],
            ack3.encode().expect("test data"),
        ),
        json!({"a": [{"i": h(&[0x35; 16]), "l": 2}], "d": [9, "0807060504030201"]}),
    ));

    valid.push(frame_json(
        "kp_fetch",
        &Frame::new(FrameType::KpFetch, [0x41; 16], empty_body()),
        json!({}),
    ));
    let kp = pattern(448, 13);
    let r = KpResp {
        q: [0x41; 16],
        result: KpResult::KeyPackage(kp.clone()),
    };
    valid.push(frame_json(
        "kp_resp_ok",
        &Frame::new(
            FrameType::KpResp,
            [0x42; 16],
            r.encode().expect("test data"),
        ),
        json!({"q": h(&[0x41; 16]), "k": h(&kp)}),
    ));
    let r = KpResp {
        q: [0x43; 16],
        result: KpResult::Error("kp_unavailable".into()),
    };
    valid.push(frame_json(
        "kp_resp_error",
        &Frame::new(
            FrameType::KpResp,
            [0x44; 16],
            r.encode().expect("test data"),
        ),
        json!({"q": h(&[0x43; 16]), "e": "kp_unavailable"}),
    ));
    valid.push(frame_json(
        "ping",
        &Frame::new(FrameType::Ping, [0x51; 16], empty_body()),
        json!({}),
    ));
    for (name, state, n, b) in [
        (
            "offer_state_withdrawn",
            Some(OfferState::Withdrawn),
            1u64,
            0x55u8,
        ),
        ("offer_state_current", Some(OfferState::Current), 2, 0x56),
        ("offer_state_query", None, 0, 0x57),
    ] {
        let body = OfferStateBody {
            welcome: wid,
            state: state.map(|s| (n, s)),
        };
        let expected = match state {
            None => json!({"w": h(&wid)}),
            Some(s) => {
                json!({"w": h(&wid), "n": n, "s": u64::from(s == OfferState::Withdrawn)})
            }
        };
        valid.push(frame_json(
            name,
            &Frame::new(
                FrameType::OfferState,
                [b; 16],
                body.encode().expect("test data"),
            ),
            expected,
        ));
    }
    let source = RecoverySource {
        epoch: 3,
        epoch_authenticator_hash: [0xa1; 32],
        leaf_index: 2,
        leaf_hash: [0xa2; 32],
        device_key_hash: [0xa3; 32],
        coordinator_key_hash: [0xa4; 32],
    };
    let source_json = json!({
        "e": 3, "a": h(&[0xa1; 32]), "l": 2, "h": h(&[0xa2; 32]), "d": h(&[0xa3; 32]),
        "c": h(&[0xa4; 32])
    });
    for (name, step, expected, b) in [
        (
            "recovery_request",
            RecoveryStep::Request {
                device_key_hash: [0xa3; 32],
            },
            json!({"k": 0, "d": h(&[0xa3; 32])}),
            0x58u8,
        ),
        (
            "recovery_challenge",
            RecoveryStep::Challenge {
                source: source.clone(),
            },
            json!({"k": 1, "s": source_json.clone()}),
            0x59,
        ),
        (
            "recovery_grant",
            RecoveryStep::Grant {
                source: source.clone(),
                key_package: vec![0xb1; 40],
                device_signature: vec![0xb2; 64],
            },
            json!({"k": 2, "s": source_json.clone(), "p": h(&[0xb1; 40]), "sig": h(&[0xb2; 64])}),
            0x5a,
        ),
    ] {
        let body = RecoveryBody {
            group: vec![0x42; 32],
            request: [0xa5; 32],
            expires_at: 1_800_000_000,
            step,
        };
        let mut expected = expected;
        expected["g"] = json!(h(&[0x42; 32]));
        expected["r"] = json!(h(&[0xa5; 32]));
        expected["x"] = json!(1_800_000_000u64);
        valid.push(frame_json(
            name,
            &Frame::new(
                FrameType::Recovery,
                [b; 16],
                body.encode().expect("test data"),
            ),
            expected,
        ));
    }
    for (t, b) in [
        (FrameType::SyncReq, 0x61u8),
        (FrameType::SyncResp, 0x62),
        (FrameType::EnrollReq, 0x63),
        (FrameType::EnrollResp, 0x64),
    ] {
        valid.push(frame_json(
            &format!("{}_frame_only", t.name().to_lowercase()),
            &Frame::new(t, [b; 16], empty_body()),
            json!(null),
        ));
    }

    // Fragmentation of a fixed 20 000-byte body.
    let fb = pattern(20_000, 7);
    let frames = split(FrameType::Event, [0x71; 16], &fb).expect("test data");
    let fragments = json!({
        "body_len": fb.len(),
        "body_sha256": h(&Sha256::digest(&fb)),
        "frames": frames.iter().map(|f| h(&f.encode().expect("test data"))).collect::<Vec<_>>(),
    });

    // Malformed inputs.
    let fr = |pairs: Vec<(&str, V)>| enc(V::map(pairs));
    let ok = || {
        vec![
            ("v", V::Uint(1)),
            ("t", V::Uint(2)),
            ("id", V::bytes(vec![1; 16])),
            ("b", V::bytes(vec![0xa0])),
        ]
    };
    let with = |k: &str, v: V| {
        let mut p = ok();
        p.retain(|(pk, _)| *pk != k);
        p.push((k, v));
        fr(p)
    };
    let mut noncanon = fr(ok());
    let pos = noncanon
        .windows(2)
        .position(|w| w == [0x61, b'v'])
        .expect("test data")
        + 2;
    noncanon.splice(pos..pos + 1, [0x18, 0x01]);
    let mut trailing = fr(ok());
    trailing.push(0);
    let mut unordered = vec![0xa4];
    for (k, v) in [
        ("v", V::Uint(1)),
        ("b", V::bytes(vec![0xa0])),
        ("t", V::Uint(2)),
        ("id", V::bytes(vec![1; 16])),
    ] {
        unordered.extend(enc(V::text(k)));
        unordered.extend(enc(v));
    }
    let too_long = {
        let mut b = Frame::new(FrameType::Event, [1; 16], vec![0; 6539])
            .encode()
            .expect("test data");
        b.extend_from_slice(&[0; 1]);
        b
    };
    let invalid = vec![
        invalid("version_2", with("v", V::Uint(2)), "frame"),
        invalid("unknown_type_13", with("t", V::Uint(13)), "frame"),
        invalid("reserved_type_33", with("t", V::Uint(33)), "frame"),
        invalid("id_15_bytes", with("id", V::bytes(vec![1; 15])), "frame"),
        invalid("extra_key", with("x", V::Uint(0)), "frame"),
        invalid(
            "missing_b",
            fr(ok().into_iter().filter(|(k, _)| *k != "b").collect()),
            "frame",
        ),
        invalid(
            "fr_index_not_below_count",
            with("fr", V::Array(vec![V::Uint(2), V::Uint(2)])),
            "frame",
        ),
        invalid(
            "fr_count_1",
            with("fr", V::Array(vec![V::Uint(0), V::Uint(1)])),
            "frame",
        ),
        invalid(
            "fr_count_65",
            with("fr", V::Array(vec![V::Uint(0), V::Uint(65)])),
            "frame",
        ),
        invalid("non_shortest_v", noncanon, "frame"),
        invalid("trailing_byte", trailing, "frame"),
        invalid("keys_out_of_order", unordered, "frame"),
        invalid("longer_than_frame_size", too_long, "frame"),
        invalid(
            "event_group_without_g",
            fr(vec![("k", V::Uint(0)), ("m", V::bytes(vec![1]))]),
            "event",
        ),
        invalid(
            "event_welcome_with_g",
            fr(vec![
                ("k", V::Uint(1)),
                ("g", V::bytes(vec![1])),
                ("m", V::bytes(vec![1])),
            ]),
            "event",
        ),
        invalid(
            "event_empty_m",
            fr(vec![("k", V::Uint(1)), ("m", V::bytes(vec![]))]),
            "event",
        ),
        invalid("ack_no_entries", fr(vec![("a", V::Array(vec![]))]), "ack"),
        invalid(
            "ack_delivered_with_f",
            fr(vec![(
                "a",
                V::Array(vec![V::map([
                    ("i", V::bytes(vec![1; 16])),
                    ("l", V::Uint(1)),
                    ("f", V::Array(vec![V::Uint(0)])),
                ])]),
            )]),
            "ack",
        ),
        invalid(
            "ack_unreadable_with_f",
            fr(vec![(
                "a",
                V::Array(vec![V::map([
                    ("i", V::bytes(vec![1; 16])),
                    ("l", V::Uint(2)),
                    ("f", V::Array(vec![V::Uint(0)])),
                ])]),
            )]),
            "ack",
        ),
        invalid(
            "ack_unknown_level",
            fr(vec![(
                "a",
                V::Array(vec![V::map([
                    ("i", V::bytes(vec![1; 16])),
                    ("l", V::Uint(3)),
                ])]),
            )]),
            "ack",
        ),
        invalid(
            "ack_f_not_ascending",
            fr(vec![(
                "a",
                V::Array(vec![V::map([
                    ("i", V::bytes(vec![1; 16])),
                    ("l", V::Uint(0)),
                    ("f", V::Array(vec![V::Uint(2), V::Uint(1)])),
                ])]),
            )]),
            "ack",
        ),
        invalid(
            "kp_resp_k_and_e",
            fr(vec![
                ("q", V::bytes(vec![1; 16])),
                ("k", V::bytes(vec![1])),
                ("e", V::text("x")),
            ]),
            "kp_resp",
        ),
        invalid(
            "kp_resp_bad_code",
            fr(vec![("q", V::bytes(vec![1; 16])), ("e", V::text("Bad"))]),
            "kp_resp",
        ),
        invalid(
            "offer_state_n_without_s",
            fr(vec![("w", V::bytes(vec![1; 32])), ("n", V::Uint(1))]),
            "offer_state",
        ),
        invalid(
            "offer_state_s_2",
            fr(vec![
                ("w", V::bytes(vec![1; 32])),
                ("n", V::Uint(1)),
                ("s", V::Uint(2)),
            ]),
            "offer_state",
        ),
        invalid(
            "offer_state_w_16_bytes",
            fr(vec![("w", V::bytes(vec![1; 16]))]),
            "offer_state",
        ),
        invalid(
            "recovery_request_with_source",
            fr(vec![
                ("g", V::bytes(vec![1; 32])),
                ("r", V::bytes(vec![2; 32])),
                ("x", V::Uint(1)),
                ("k", V::Uint(0)),
                ("d", V::bytes(vec![3; 32])),
                ("s", V::map(Vec::<(&str, V)>::new())),
            ]),
            "recovery",
        ),
        invalid(
            "recovery_k_3",
            fr(vec![
                ("g", V::bytes(vec![1; 32])),
                ("r", V::bytes(vec![2; 32])),
                ("x", V::Uint(1)),
                ("k", V::Uint(3)),
            ]),
            "recovery",
        ),
        invalid(
            "recovery_x_0",
            fr(vec![
                ("g", V::bytes(vec![1; 32])),
                ("r", V::bytes(vec![2; 32])),
                ("x", V::Uint(0)),
                ("k", V::Uint(0)),
                ("d", V::bytes(vec![3; 32])),
            ]),
            "recovery",
        ),
        invalid(
            "recovery_g_empty",
            fr(vec![
                ("g", V::bytes(vec![])),
                ("r", V::bytes(vec![2; 32])),
                ("x", V::Uint(1)),
                ("k", V::Uint(0)),
                ("d", V::bytes(vec![3; 32])),
            ]),
            "recovery",
        ),
    ];
    json!({
        "description": "INIM frame vectors (spec v0.12 §6.3, docs/plans/p3-binding.md). Hex is the datagram payload; ids per ADR-021.",
        "wire_version": 1,
        "frame_size": FRAME_SIZE,
        "valid": valid,
        "fragments": fragments,
        "invalid": invalid,
    })
}

#[test]
fn w3_vectors() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = dir.join("vectors/wire.v1.json");
    let text = serde_json::to_string_pretty(&build()).expect("test data") + "\n";
    if std::env::var_os("INIM_WIRE_REGEN").is_some() {
        std::fs::write(&path, &text).expect("test data");
    }
    let committed = std::fs::read_to_string(&path).expect("vectors/wire.v1.json");
    assert_eq!(
        committed, text,
        "the committed vectors differ from what the code builds"
    );
    // Every committed valid vector decodes to its fields.
    let v: J = serde_json::from_str(&committed).expect("test data");
    for e in v["valid"].as_array().expect("test data") {
        let f =
            Frame::decode(&hex::decode(e["hex"].as_str().expect("test data")).expect("test data"))
                .expect("test data");
        assert_eq!(h(&f.id), e["frame"]["id"].as_str().expect("test data"));
    }
    let script = dir.join("../ci/wire-vectors.py");
    let out = Command::new("python3")
        .arg("-I")
        .arg(&script)
        .arg(&path)
        .output()
        .expect("python3 is required for W3");
    let stdout = String::from_utf8_lossy(&out.stdout);
    report(&format!("W3 python: {}", stdout.trim()));
    assert!(
        out.status.success(),
        "python check failed: {stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("ALL OK"));
}

/// Prints a measurement and appends it to `INIM_P3_REPORT` when set (CI
/// evidence, as the node tests do).
fn report(line: &str) {
    println!("{line}");
    if let Some(path) = std::env::var_os("INIM_P3_REPORT") {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .expect("P3 report file");
        writeln!(f, "{line}").expect("write P3 report");
    }
}

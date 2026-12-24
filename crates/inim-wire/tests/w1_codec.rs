//! W1: every frame type round-trips canonically; the decoder refuses
//! everything outside the frame shape. Criteria: docs/plans/p3-test-matrix.md.

use inim_wire::body::{decode_empty, empty_body};
use inim_wire::{
    AckBody, AckEntry, AckLevel, EventBody, EventKind, FRAME_SIZE, Frame, FrameType, HelloBody,
    KpResp, KpResult, WireError,
};

fn enc(v: &inim_cbor::Value) -> Vec<u8> {
    inim_cbor::encode(v).expect("encode")
}

fn frame_value(pairs: Vec<(&str, inim_cbor::Value)>) -> Vec<u8> {
    enc(&inim_cbor::Value::map(pairs))
}

#[test]
fn w1_codec() {
    let id = [7u8; 16];
    // Every type round-trips, unfragmented and fragmented.
    for t in FrameType::ALL {
        for frag in [None, Some((0u16, 2u16)), Some((63, 64))] {
            let f = Frame {
                t,
                id,
                frag,
                body: vec![0xa0],
            };
            let bytes = f.encode().expect("encode");
            assert_eq!(Frame::decode(&bytes).expect("decode"), f, "{t:?} {frag:?}");
            // Canonical: decoding then re-encoding gives the same bytes.
            assert_eq!(
                Frame::decode(&bytes)
                    .expect("test data")
                    .encode()
                    .expect("test data"),
                bytes
            );
        }
    }
    // Bodies round-trip.
    let source = inim_wire::RecoverySource {
        epoch: 7,
        epoch_authenticator_hash: [1; 32],
        leaf_index: u32::MAX,
        leaf_hash: [2; 32],
        device_key_hash: [3; 32],
        coordinator_key_hash: [4; 32],
    };
    for step in [
        inim_wire::RecoveryStep::Request {
            device_key_hash: [3; 32],
        },
        inim_wire::RecoveryStep::Challenge {
            source: source.clone(),
        },
        inim_wire::RecoveryStep::Grant {
            source: source.clone(),
            key_package: vec![5; 16 * 1024],
            device_signature: vec![6; 64],
        },
    ] {
        let r = inim_wire::RecoveryBody {
            group: vec![9; 1024],
            request: [8; 32],
            expires_at: u64::MAX,
            step,
        };
        let bytes = r.encode().expect("test data");
        assert_eq!(
            inim_wire::RecoveryBody::decode(&bytes).expect("test data"),
            r
        );
    }
    for state in [
        None,
        Some((0, inim_wire::OfferState::Current)),
        Some((u64::MAX, inim_wire::OfferState::Withdrawn)),
    ] {
        let o = inim_wire::OfferStateBody {
            welcome: [3; 32],
            state,
        };
        let bytes = o.encode().expect("test data");
        assert_eq!(
            inim_wire::OfferStateBody::decode(&bytes).expect("test data"),
            o
        );
    }
    let ev = EventBody {
        kind: EventKind::Group { g: vec![1; 32] },
        m: vec![9; 100],
    };
    assert_eq!(
        EventBody::decode(&ev.encode().expect("test data")).expect("test data"),
        ev
    );
    let w = EventBody {
        kind: EventKind::Welcome,
        m: vec![8; 50],
    };
    assert_eq!(
        EventBody::decode(&w.encode().expect("test data")).expect("test data"),
        w
    );
    let ack = AckBody {
        entries: vec![
            AckEntry {
                id,
                level: AckLevel::Received,
                frags: Some(vec![0, 3, 5]),
            },
            AckEntry {
                id: [1; 16],
                level: AckLevel::Delivered,
                frags: None,
            },
            AckEntry {
                id: [2; 16],
                level: AckLevel::Unreadable,
                frags: None,
            },
        ],
        diag: Some((42, [5; 8])),
    };
    assert_eq!(
        AckBody::decode(&ack.encode().expect("test data")).expect("test data"),
        ack
    );
    for r in [
        KpResult::KeyPackage(vec![3; 448]),
        KpResult::Error("kp_unavailable".into()),
    ] {
        let k = KpResp { q: id, result: r };
        assert_eq!(
            KpResp::decode(&k.encode().expect("test data")).expect("test data"),
            k
        );
    }
    let h = HelloBody {
        versions: vec![1],
        features: vec!["inim.p3".into()],
        max_frame: FRAME_SIZE as u64,
    };
    assert_eq!(
        HelloBody::decode(&h.encode().expect("test data")).expect("test data"),
        h
    );
    decode_empty(&empty_body()).expect("empty");

    // Refusals.
    use inim_cbor::Value as V;
    let base = |extra: Vec<(&str, V)>| {
        let mut pairs = vec![
            ("v", V::Uint(1)),
            ("t", V::Uint(2)),
            ("id", V::bytes(vec![1; 16])),
            ("b", V::bytes(vec![0xa0])),
        ];
        for (k, v) in extra {
            pairs.retain(|(pk, _)| *pk != k);
            pairs.push((k, v));
        }
        frame_value(pairs)
    };
    let cat = |b: &[u8]| Frame::decode(b).expect_err("must be refused").category();
    assert_eq!(cat(&base(vec![("v", V::Uint(2))])), "protocol_mismatch");
    assert_eq!(cat(&base(vec![("t", V::Uint(13))])), "unknown_type");
    assert_eq!(cat(&base(vec![("t", V::Uint(33))])), "reserved_type");
    assert_eq!(cat(&base(vec![("t", V::Uint(49))])), "reserved_type");
    assert_eq!(cat(&base(vec![("id", V::bytes(vec![1; 15]))])), "shape");
    assert_eq!(cat(&base(vec![("x", V::Uint(0))])), "shape");
    assert_eq!(
        cat(&base(vec![("fr", V::Array(vec![V::Uint(2), V::Uint(2)]))])),
        "fragment"
    );
    assert_eq!(
        cat(&base(vec![("fr", V::Array(vec![V::Uint(0), V::Uint(1)]))])),
        "fragment"
    );
    assert_eq!(
        cat(&base(vec![("fr", V::Array(vec![V::Uint(0), V::Uint(65)]))])),
        "fragment"
    );
    let mut no_b = base(vec![]);
    no_b = {
        let v = inim_cbor::decode(&no_b).expect("test data");
        let mut m = v.as_map().expect("test data").clone();
        m.remove(&inim_cbor::Key::from("b"));
        enc(&V::Map(m))
    };
    assert_eq!(cat(&no_b), "shape");
    // Non-canonical: v encoded with a non-shortest argument.
    let mut nc = base(vec![]);
    let pos = nc
        .windows(2)
        .position(|w| w == [0x61, b'v'])
        .expect("test data")
        + 2;
    nc.splice(pos..pos + 1, [0x18, 0x01]);
    assert_eq!(cat(&nc), "cbor");
    // Trailing byte.
    let mut tr = base(vec![]);
    tr.push(0);
    assert_eq!(cat(&tr), "cbor");
    // Too long.
    let big = Frame::new(FrameType::Event, id, vec![0; FRAME_SIZE]);
    assert!(matches!(big.encode(), Err(WireError::TooLong(_))));
    assert_eq!(cat(&vec![0u8; FRAME_SIZE + 1]), "too_long");

    // Body refusals.
    let ev_bad = |pairs: Vec<(&str, V)>| {
        EventBody::decode(&frame_value(pairs))
            .expect_err("must be refused")
            .category()
    };
    assert_eq!(
        ev_bad(vec![("k", V::Uint(0)), ("m", V::bytes(vec![1]))]),
        "shape"
    );
    assert_eq!(
        ev_bad(vec![
            ("k", V::Uint(1)),
            ("g", V::bytes(vec![1])),
            ("m", V::bytes(vec![1]))
        ]),
        "shape"
    );
    assert_eq!(
        ev_bad(vec![("k", V::Uint(1)), ("m", V::bytes(vec![]))]),
        "shape"
    );
    assert_eq!(
        ev_bad(vec![("k", V::Uint(2)), ("m", V::bytes(vec![1]))]),
        "shape"
    );
    let ack_bad = |v: V| {
        AckBody::decode(&enc(&v))
            .expect_err("must be refused")
            .category()
    };
    assert_eq!(ack_bad(V::map([("a", V::Array(vec![]))])), "shape");
    let entry = |l: u64, f: Option<Vec<u64>>| {
        let mut p = vec![("i", V::bytes(vec![1; 16])), ("l", V::Uint(l))];
        if let Some(f) = f {
            p.push(("f", V::Array(f.into_iter().map(V::Uint).collect())));
        }
        V::map(p)
    };
    assert_eq!(
        ack_bad(V::map([("a", V::Array(vec![entry(1, Some(vec![0]))]))])),
        "shape"
    );
    assert_eq!(
        ack_bad(V::map([("a", V::Array(vec![entry(2, Some(vec![0]))]))])),
        "shape"
    );
    // an empty list: nothing is held; it too belongs to RECEIVED only
    let nothing = enc(&V::map([("a", V::Array(vec![entry(0, Some(vec![]))]))]));
    let nothing = AckBody::decode(&nothing).expect("an empty list");
    assert_eq!(nothing.entries[0].frags, Some(vec![]));
    assert_eq!(
        ack_bad(V::map([("a", V::Array(vec![entry(1, Some(vec![]))]))])),
        "shape"
    );
    let long: Vec<u64> = (0..65).collect();
    assert_eq!(
        ack_bad(V::map([("a", V::Array(vec![entry(0, Some(long))]))])),
        "shape"
    );
    assert_eq!(
        ack_bad(V::map([("a", V::Array(vec![entry(0, Some(vec![2, 1]))]))])),
        "shape"
    );
    assert_eq!(
        ack_bad(V::map([("a", V::Array(vec![entry(3, None)]))])),
        "shape"
    );
    let kp_bad = |v: V| {
        KpResp::decode(&enc(&v))
            .expect_err("must be refused")
            .category()
    };
    assert_eq!(
        kp_bad(V::map([
            ("q", V::bytes(vec![1; 16])),
            ("k", V::bytes(vec![1])),
            ("e", V::text("x"))
        ])),
        "shape"
    );
    assert_eq!(
        kp_bad(V::map([
            ("q", V::bytes(vec![1; 16])),
            ("e", V::text("Bad"))
        ])),
        "shape"
    );
    assert!(decode_empty(&enc(&V::map([("x", V::Uint(1))]))).is_err());
}

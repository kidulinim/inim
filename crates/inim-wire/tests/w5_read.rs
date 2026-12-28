//! W5 (docs/plans/p5-test-matrix.md, "P5.5"): the payload of a read receipt.

use inim_cbor::{Key, Map, Value};
use inim_wire::contact::{ContactError, b64url_encode};
use inim_wire::read::{MAX_READ, READ_ID, Read};

fn content(fields: &[(&str, Value)]) -> String {
    let m: Map = fields
        .iter()
        .map(|(k, v)| (Key::from(*k), v.clone()))
        .collect();
    b64url_encode(&inim_cbor::encode(&Value::Map(m)).expect("cbor"))
}

fn ids(n: usize) -> Vec<[u8; READ_ID]> {
    (0..n as u64).map(|i| (i << 7).to_be_bytes()).collect()
}

#[test]
fn w5_read() {
    for group in [None, Some(vec![7u8; 16]), Some(vec![1]), Some(vec![9; 64])] {
        for n in [1, 2, MAX_READ] {
            let r = Read {
                group: group.clone(),
                ids: ids(n),
            };
            let c = r.to_content().expect("content");
            assert!(c.len() < 3_000, "{} characters", c.len());
            assert_eq!(Read::from_content(&c).expect("back"), r);
        }
    }
    // the bytes, once for all
    let r = Read {
        group: Some(vec![0xab; 2]),
        ids: vec![[1, 2, 3, 4, 5, 6, 7, 8]],
    };
    assert_eq!(
        r.to_content().expect("content"),
        "o2FnQqurYW1IAQIDBAUGBwhhdgE"
    );
    for bad in [ids(0), ids(MAX_READ + 1)] {
        let r = Read {
            group: None,
            ids: bad,
        };
        assert_eq!(r.to_content(), Err(ContactError::Shape("m")));
    }
    let one = Value::Bytes(vec![1; READ_ID]);
    let v = Value::Uint(1);
    let refused = [
        (
            vec![("v", Value::Uint(2)), ("m", one.clone()), ("z", v.clone())],
            "protocol_mismatch",
        ),
        (vec![("m", one.clone())], "shape"),
        (vec![("v", v.clone())], "shape"),
        (
            vec![("v", v.clone()), ("m", one.clone()), ("z", v.clone())],
            "shape",
        ),
        (vec![("v", v.clone()), ("m", Value::Bytes(vec![]))], "shape"),
        (
            vec![("v", v.clone()), ("m", Value::Bytes(vec![1; 15]))],
            "shape",
        ),
        (
            vec![
                ("v", v.clone()),
                ("m", Value::Bytes(vec![1; READ_ID * (MAX_READ + 1)])),
            ],
            "shape",
        ),
        (
            vec![("v", v.clone()), ("m", Value::Text("12345678".into()))],
            "shape",
        ),
        (
            vec![
                ("v", v.clone()),
                ("m", one.clone()),
                ("g", Value::Bytes(vec![])),
            ],
            "shape",
        ),
        (
            vec![
                ("v", v.clone()),
                ("m", one.clone()),
                ("g", Value::Bytes(vec![1; 65])),
            ],
            "shape",
        ),
        (vec![("v", v), ("m", one), ("g", Value::Uint(3))], "shape"),
    ];
    for (f, why) in &refused {
        let e = Read::from_content(&content(f)).expect_err(why);
        assert_eq!(e.category(), *why, "{f:?}");
    }
    for (bad, why) in [
        ("!", "uri"),
        ("AAAA", "cbor"),
        (&"A".repeat(4_097), "too_large"),
    ] {
        assert_eq!(Read::from_content(bad).expect_err(why).category(), why);
    }
}

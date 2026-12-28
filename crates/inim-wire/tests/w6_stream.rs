//! W6 (docs/plans/e13-test-matrix.md): byte vectors of the stream headers and
//! of `inim.stream.key.v1`. As with W3 the committed file must equal what the
//! code builds, and an independent Python decoder
//! (`crates/ci/stream-vectors.py`) must agree on every vector.
//! `INIM_WIRE_REGEN=1` rewrites the file.

use std::path::PathBuf;
use std::process::Command;

use inim_cbor::{Key, Map, Value as V};
use inim_wire::contact::b64url_encode;
use inim_wire::stream::{
    Answer, Entry, Listing, MAX_ENTRIES, Request, Status, StreamKeyMsg, is_name, take,
};
use serde_json::{Value as J, json};

const OFFER: [u8; 16] = [0x0f; 16];
const SERVICE: [u8; 16] = [0x5e; 16];

fn h(b: &[u8]) -> String {
    hex::encode(b)
}

fn map(m: &[(&str, V)]) -> V {
    V::Map(
        m.iter()
            .map(|(k, v)| (Key::from(*k), v.clone()))
            .collect::<Map>(),
    )
}

/// Any map with a true length in front.
fn framed(m: &[(&str, V)]) -> Vec<u8> {
    let b = inim_cbor::encode(&map(m)).expect("cbor");
    let n = u16::try_from(b.len()).expect("short");
    [&n.to_be_bytes()[..], &b].concat()
}

fn body(b: &[u8]) -> &[u8] {
    let (m, rest) = take(b).expect("a length").expect("whole");
    assert!(rest.is_empty());
    m
}

fn item(path: &[&str], from: u64) -> Request {
    Request::Item {
        service: SERVICE,
        path: path.iter().map(|n| (*n).to_owned()).collect(),
        from,
    }
}

fn build() -> J {
    let requests = [
        (
            "file_from_the_start",
            Request::File {
                offer: OFFER,
                from: 0,
            },
        ),
        (
            "file_goes_on",
            Request::File {
                offer: OFFER,
                from: 5_000_000_000,
            },
        ),
        ("service", Request::Service { service: SERVICE }),
        ("item_itself", item(&[], 0)),
        ("item_below", item(&["photos 2026", "Ёлка.jpg"], 1 << 40)),
        ("item_deep", item(&["a"; 32], 0)),
    ]
    .map(|(name, r)| {
        let b = r.encode().expect(name);
        assert_eq!(Request::decode(body(&b)).as_ref(), Ok(&r), "{name}");
        let fields = match &r {
            Request::File { offer, from } => json!({"t": 1, "o": h(offer), "f": from}),
            Request::Service { service } => json!({"t": 2, "i": h(service)}),
            Request::Item {
                service,
                path,
                from,
            } => {
                json!({"t": 5, "i": h(service), "p": path, "f": from})
            }
        };
        json!({"name": name, "hex": h(&b), "fields": fields})
    });

    let file = Request::File {
        offer: OFFER,
        from: 0,
    };
    let service = Request::Service { service: SERVICE };
    let no = [
        Status::Refused,
        Status::Waiting,
        Status::Gone,
        Status::Busy,
        Status::Unavailable,
        Status::Version,
    ];
    let mut answers = vec![
        (
            "file",
            1,
            &file,
            Answer::File { bytes: 0 },
            json!({"s": 0, "l": 0}),
        ),
        (
            "file_large",
            1,
            &file,
            Answer::File { bytes: 1 << 33 },
            json!({"s": 0, "l": 1_u64 << 33}),
        ),
        ("service", 2, &service, Answer::Service, json!({"s": 0})),
    ];
    let root = item(&[], 0);
    answers.push((
        "item_file",
        5,
        &root,
        Answer::ItemFile { bytes: 17 },
        json!({"s": 0, "k": 0, "l": 17}),
    ));
    answers.push((
        "item_folder",
        5,
        &root,
        Answer::ItemFolder { bytes: 300 },
        json!({"s": 0, "k": 1, "l": 300}),
    ));
    for s in no {
        let name = [
            "",
            "refused",
            "waiting",
            "gone",
            "busy",
            "unavailable",
            "version",
        ][s as usize];
        for (t, r) in [(1, &file), (2, &service), (5, &root)] {
            answers.push((name, t, r, Answer::No(s), json!({"s": s as u8})));
        }
    }
    let answers: Vec<J> = answers
        .into_iter()
        .map(|(name, t, r, a, fields)| {
            let b = a.encode().expect(name);
            assert_eq!(Answer::decode(body(&b), r), Ok(a), "{name}");
            json!({"name": name, "to": t, "hex": h(&b), "fields": fields})
        })
        .collect();

    let entries = [
        Entry {
            name: "a folder".into(),
            size: None,
        },
        Entry {
            name: "a.txt".into(),
            size: Some(0),
        },
        Entry {
            name: "Ёлка.jpg".into(),
            size: Some(3_141_592),
        },
    ];
    let listing: Vec<u8> = entries
        .iter()
        .flat_map(|e| e.encode().expect("entry"))
        .collect();
    let listed: Vec<J> = entries
        .iter()
        .map(|e| json!({"n": e.name, "k": u8::from(e.size.is_none()), "l": e.size}))
        .collect();

    let long = "x".repeat(255);
    let v = || ("v", V::Uint(1));
    let id = || V::Bytes(vec![7; 16]);
    let path = |p: Vec<V>| {
        framed(&[
            v(),
            ("t", V::Uint(5)),
            ("i", id()),
            ("p", V::Array(p)),
            ("f", V::Uint(0)),
        ])
    };
    let text = |s: &str| V::Text(s.to_owned());
    let bad_requests = [
        ("empty", vec![0, 0], "shape"),
        ("longer_than_1024", vec![4, 1], "too_long"),
        ("not_a_map", vec![0, 1, 0x80], "shape"),
        ("not_cbor", vec![0, 1, 0xff], "cbor"),
        (
            "no_version",
            framed(&[("t", V::Uint(2)), ("i", id())]),
            "shape",
        ),
        (
            "later_version",
            framed(&[("v", V::Uint(2)), ("t", V::Uint(9)), ("new", id())]),
            "protocol_mismatch",
        ),
        (
            "type_3",
            framed(&[v(), ("t", V::Uint(3)), ("i", id())]),
            "unknown_type",
        ),
        ("no_type", framed(&[v(), ("i", id())]), "shape"),
        (
            "service_without_id",
            framed(&[v(), ("t", V::Uint(2))]),
            "shape",
        ),
        (
            "service_id_15",
            framed(&[v(), ("t", V::Uint(2)), ("i", V::Bytes(vec![7; 15]))]),
            "shape",
        ),
        (
            "service_and_more",
            framed(&[v(), ("t", V::Uint(2)), ("i", id()), ("f", V::Uint(0))]),
            "shape",
        ),
        (
            "file_without_offset",
            framed(&[v(), ("t", V::Uint(1)), ("o", id())]),
            "shape",
        ),
        (
            "file_negative_offset",
            framed(&[v(), ("t", V::Uint(1)), ("o", id()), ("f", V::int(-1))]),
            "shape",
        ),
        (
            "file_offset_too_large",
            framed(&[v(), ("t", V::Uint(1)), ("o", id()), ("f", V::Uint(1 << 53))]),
            "shape",
        ),
        ("path_up", path(vec![text("a"), text("..")]), "shape"),
        ("path_dot", path(vec![text(".")]), "shape"),
        ("path_slash", path(vec![text("a/b")]), "shape"),
        ("path_backslash", path(vec![text("a\\b")]), "shape"),
        ("path_nul", path(vec![text("a\0b")]), "shape"),
        ("path_newline", path(vec![text("a\nb")]), "shape"),
        ("path_nothing", path(vec![text("")]), "shape"),
        ("path_name_256", path(vec![text(&"x".repeat(256))]), "shape"),
        ("path_33_names", path(vec![text("a"); 33]), "shape"),
        ("path_bytes", path(vec![V::Bytes(b"a".to_vec())]), "shape"),
    ]
    .map(|(name, b, why)| {
        let e = match take(&b) {
            Ok(Some((m, _))) => Request::decode(m).expect_err(name),
            Ok(None) => panic!("{name}: more is to come"),
            Err(e) => e,
        };
        assert_eq!(e.category(), why, "{name}");
        json!({"name": name, "hex": h(&b), "error": why})
    });
    let bad_answers = [
        (
            "status_7",
            1,
            &file,
            framed(&[v(), ("s", V::Uint(7))]),
            "shape",
        ),
        (
            "refused_with_length",
            1,
            &file,
            framed(&[v(), ("s", V::Uint(1)), ("l", V::Uint(0))]),
            "shape",
        ),
        (
            "file_without_length",
            1,
            &file,
            framed(&[v(), ("s", V::Uint(0))]),
            "shape",
        ),
        (
            "service_with_length",
            2,
            &service,
            framed(&[v(), ("s", V::Uint(0)), ("l", V::Uint(0))]),
            "shape",
        ),
        (
            "item_kind_2",
            5,
            &root,
            framed(&[v(), ("s", V::Uint(0)), ("k", V::Uint(2)), ("l", V::Uint(0))]),
            "shape",
        ),
        (
            "later_version",
            2,
            &service,
            framed(&[("v", V::Uint(2)), ("s", V::Uint(0))]),
            "protocol_mismatch",
        ),
    ]
    .map(|(name, t, r, b, why)| {
        let e = Answer::decode(body(&b), r).expect_err(name);
        assert_eq!(e.category(), why, "{name}");
        json!({"name": name, "to": t, "hex": h(&b), "error": why})
    });
    let one = |n: &str, k: u64, l: Option<u64>| {
        let mut m = vec![("n", text(n)), ("k", V::Uint(k))];
        m.extend(l.map(|l| ("l", V::Uint(l))));
        framed(&m)
    };
    let bad_entries = [
        ("order", [one("b", 1, None), one("a", 1, None)].concat()),
        ("twice", [one("a", 1, None), one("a", 0, Some(1))].concat()),
        ("folder_with_size", one("a", 1, Some(1))),
        ("file_without_size", one("a", 0, None)),
        ("kind_2", one("a", 2, None)),
        ("name_up", one("..", 1, None)),
        ("name_with_slash", one("a/b", 1, None)),
    ]
    .map(|(name, b)| {
        assert_eq!(list(&b).expect_err(name).category(), "shape", "{name}");
        json!({"name": name, "hex": h(&b), "error": "shape"})
    });
    assert!(is_name(&long) && item(&[&long, &long, &long], 0).encode().is_ok());
    assert_eq!(
        item(&[&long, &long, &long, &long], 0)
            .encode()
            .map_err(|e| e.category()),
        Err("too_long")
    );

    let msg = |n, holds, to| StreamKeyMsg {
        key: [0xd7; 32],
        number: n,
        holds,
        to,
    };
    let keys = [
        ("first", msg(1_767_000_000_000, 0, None)),
        ("answer", msg(1_767_000_000_001, 1_766_999_999_999, None)),
        ("the_largest", msg((1 << 53) - 1, (1 << 53) - 1, None)),
        ("in_a_group", msg(1, 2, Some([0x33; 32]))),
    ]
    .map(|(name, k)| {
        let c = k.to_content().expect(name);
        assert_eq!(StreamKeyMsg::from_content(&c), Ok(k), "{name}");
        json!({"name": name, "content": c, "k": h(&k.key), "s": k.number, "h": k.holds, "to": k.to.map(|t| h(&t))})
    });
    let (k, n) = (|| ("k", V::Bytes(vec![9; 32])), |k, n| (k, V::Uint(n)));
    let bad_keys = [
        (
            "later_version",
            map(&[n("v", 2), n("x", 1)]),
            "protocol_mismatch",
        ),
        (
            "zero_key",
            map(&[v(), ("k", V::Bytes(vec![0; 32])), n("s", 1), n("h", 0)]),
            "shape",
        ),
        (
            "key_33",
            map(&[v(), ("k", V::Bytes(vec![9; 33])), n("s", 1), n("h", 0)]),
            "shape",
        ),
        (
            "number_too_large",
            map(&[v(), k(), n("s", 1 << 53), n("h", 0)]),
            "shape",
        ),
        (
            "holds_too_large",
            map(&[v(), k(), n("s", 1), n("h", 1 << 53)]),
            "shape",
        ),
        (
            "key_31",
            map(&[v(), ("k", V::Bytes(vec![9; 31])), n("s", 1), n("h", 0)]),
            "shape",
        ),
        ("number_0", map(&[v(), k(), n("s", 0), n("h", 0)]), "shape"),
        ("without_holds", map(&[v(), k(), n("s", 1)]), "shape"),
        (
            "to_nobody",
            map(&[
                v(),
                k(),
                n("s", 1),
                n("h", 0),
                ("to", V::Bytes(vec![0; 32])),
            ]),
            "shape",
        ),
        (
            "and_more",
            map(&[v(), k(), n("s", 1), n("h", 0), n("z", 0)]),
            "shape",
        ),
    ]
    .map(|(name, m, why)| {
        let c = b64url_encode(&inim_cbor::encode(&m).expect("cbor"));
        let e = StreamKeyMsg::from_content(&c).expect_err(name);
        assert_eq!(e.category(), why, "{name}");
        json!({"name": name, "content": c, "error": why})
    });
    json!({
        "description": "INIM stream headers, listed folders and inim.stream.key.v1 (spec v0.13 §7.11, ADR-026).",
        "version": 1,
        "requests": requests,
        "answers": answers,
        "listing": {"hex": h(&listing), "entries": listed},
        "keys": keys,
        "invalid": {
            "requests": bad_requests,
            "answers": bad_answers,
            "listings": bad_entries,
            "keys": bad_keys,
        },
    })
}

fn list(mut b: &[u8]) -> Result<Vec<Entry>, inim_wire::WireError> {
    let (mut l, mut all) = (Listing::default(), vec![]);
    while let Some((m, rest)) = take(b)? {
        all.push(l.entry(m)?);
        b = rest;
    }
    assert!(b.is_empty(), "cut");
    Ok(all)
}

#[test]
fn w6_vectors() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = dir.join("vectors/stream.v1.json");
    let text = serde_json::to_string_pretty(&build()).expect("json") + "\n";
    if std::env::var_os("INIM_WIRE_REGEN").is_some() {
        std::fs::write(&path, &text).expect("written");
    }
    let committed = std::fs::read_to_string(&path).expect("vectors/stream.v1.json");
    assert_eq!(
        committed, text,
        "the committed vectors differ from what the code builds"
    );
    let out = Command::new("python3")
        .arg("-I")
        .arg(dir.join("../ci/stream-vectors.py"))
        .arg(&path)
        .output()
        .expect("python3 is required for W6");
    let stdout = String::from_utf8_lossy(&out.stdout);
    println!("W6 python: {}", stdout.trim());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "python check failed: {stdout}{stderr}"
    );
    assert!(stdout.contains("ALL OK"));
}

/// A header comes in pieces, and what follows it is not touched.
#[test]
fn w6_a_header_in_pieces() {
    let r = item(&["a"], 9);
    let mut b = r.encode().expect("encode");
    for n in 0..b.len() {
        assert_eq!(take(&b[..n]), Ok(None), "{n} bytes");
    }
    b.extend(b"and then the bytes");
    let (m, rest) = take(&b).expect("good").expect("whole");
    assert_eq!(rest, b"and then the bytes");
    assert_eq!(Request::decode(m), Ok(r));
    // a length that cannot be is known at once
    assert!(take(&[0xff, 0xff]).is_err());
}

#[test]
fn w6_so_many_entries() {
    let mut l = Listing::default();
    let entry = |n: usize| {
        let name = format!("{n:06}");
        Entry {
            name,
            size: Some(1),
        }
        .encode()
        .expect("entry")
    };
    for n in 0..MAX_ENTRIES {
        l.entry(body(&entry(n))).expect("room");
    }
    assert!(l.entry(body(&entry(MAX_ENTRIES))).is_err());
}

/// Whatever comes instead of a header: an error, no panic, and nothing is
/// accepted that would be written another way.
#[test]
fn w6_noise() {
    let r = item(&["photos", "Ёлка.jpg"], 77).encode().expect("encode");
    let mut x = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let (mut good, file) = (
        0,
        Request::File {
            offer: OFFER,
            from: 0,
        },
    );
    for _ in 0..200_000 {
        let mut b = r.clone();
        for _ in 0..=next() % 3 {
            let i = usize::try_from(next()).expect("64 bit") % b.len();
            b[i] = next().to_le_bytes()[0];
        }
        if let Ok(Some((m, _))) = take(&b) {
            let _ = Answer::decode(m, &file);
            let _ = Listing::default().entry(m);
            if let Ok(q) = Request::decode(m) {
                assert_eq!(body(&q.encode().expect("again")), m);
                good += 1;
            }
        }
    }
    assert!(
        good > 100,
        "{good}: changes of the id, the name or the offset pass"
    );
}

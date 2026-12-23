//! BF1 and BF2: the frozen format of the request box (ADR-024, patch D10).
//! Criteria: docs/plans/p4-test-matrix.md, "Patch D10".

mod support;

use std::path::PathBuf;
use std::process::Command;

use inim_cbor::{Key, Map, Value};
use inim_wire::contact::{ContactError, EXPIRY_SKEW_S, FUTURE_SKEW_S, InviteMode, StaticKey};
use inim_wire::request_box::{
    BOX_SLOTS, BoxRecord, BoxRequest, CELL_LEN, Cell, CellKind, DOMAIN_BOX_REQUEST,
    DOMAIN_BOX_SLOT, EXT_RESERVE, MAX_BOX_LIFETIME_S, MAX_REQUEST_BYTES, MAX_TEXT_BYTES, PLAIN_LEN,
    RECORD_LEN, SEALED_LEN, is_usable_npub, open, seal, slot_seed, slot_seeds,
};
use serde_json::{Value as J, json};
use support::{ACCOUNTS, AUX, T0, account, dest, h16, h32, report};

const OWNER: &str = "bob";

/// Alice's request in Bob's box.
fn request(name: Option<&str>, note: Option<&str>, ext: Map) -> BoxRequest {
    let a = account("alice");
    let d = dest("alice-enroll");
    let mut r = BoxRequest {
        npub: a.npub,
        id: h16("INIM/test/box/id"),
        dest: d.dest_ref(),
        statics: vec![StaticKey {
            enc_type: 4,
            key: d.ls_static,
        }],
        key: h32("INIM/test/box/ik"),
        created_at: T0,
        expires_at: T0 + 30 * 86_400,
        name: name.map(str::to_owned),
        note: note.map(str::to_owned),
        ext,
        sig: [0; 64],
    };
    sign(&mut r);
    r
}

fn sign(r: &mut BoxRequest) {
    r.sign(&account("alice").secret, &account(OWNER).npub, &AUX)
        .expect("sign");
}

fn category<T>(r: Result<T, ContactError>) -> &'static str {
    match r {
        Ok(_) => "ok",
        Err(e) => e.category(),
    }
}

/// An extension map whose encoding, with its key `z`, takes `n` bytes.
fn ext_of(n: usize) -> Map {
    // "z" 2, map header 1, key "q" 2, byte string header 2 (24 … 255 bytes)
    Map::from([(Key::from("q"), Value::Bytes(vec![7; n - 7]))])
}

fn unsigned_len(r: &BoxRequest) -> usize {
    r.encode().expect("encode").len()
}

#[test]
fn bf1_request_box_format() {
    let bob = account(OWNER);
    // --- sizes: the numbers the format is built on
    assert_eq!(RECORD_LEN, 3 * CELL_LEN + 2);
    assert_eq!(SEALED_LEN, 1_123);
    // a type byte and the sealed request
    const { assert!(SEALED_LEN < CELL_LEN) };
    let bare = unsigned_len(&request(None, None, Map::new()));
    // The largest texts: 488 bytes, a name of 256 and a note of 232.
    let (name, note) = ("я".repeat(64), "ж".repeat(180));
    let texts = name.len() + note.len();
    assert_eq!(texts, MAX_TEXT_BYTES);
    let largest = unsigned_len(&request(Some(&name), Some(&note), ext_of(EXT_RESERVE)));
    report(&format!(
        "BF1 sizes: bare request {bare} B, largest {largest} B of {MAX_REQUEST_BYTES}"
    ));
    assert!(largest <= MAX_REQUEST_BYTES, "{largest}");
    // One more static key type (a later encryption type) still fits without
    // the reserve.
    let mut two = request(Some(&name), Some(&note), Map::new());
    two.statics.push(StaticKey {
        enc_type: 7,
        key: h32("INIM/test/box/later"),
    });
    sign(&mut two);
    assert!(unsigned_len(&two) <= MAX_REQUEST_BYTES);

    // --- the round trip, and the plaintext length says nothing
    for r in [
        request(None, None, Map::new()),
        request(
            Some("Алиса"),
            Some("Мы виделись вчера.\nДобавь меня."),
            Map::new(),
        ),
        request(Some(&name), Some(&note), ext_of(EXT_RESERVE)),
    ] {
        assert_eq!(BoxRequest::decode(&r.encode().expect("e")).expect("d"), r);
        let p = r.pack().expect("pack");
        assert_eq!(BoxRequest::unpack(&p).expect("unpack"), r);
        r.verify(&bob.npub).expect("verify");
        let sealed = seal(&p, &bob.npub, &h32("one-time"), &h32("nonce")).expect("seal");
        assert_eq!(sealed.len(), SEALED_LEN);
        assert_eq!(open(&sealed, &bob.secret).expect("open"), p);
    }
    let mut p = request(None, None, Map::new()).pack().expect("pack");
    p[PLAIN_LEN - 1] = 1;
    assert_eq!(category(BoxRequest::unpack(&p)), "shape", "padding");
    assert_eq!(category(BoxRequest::unpack(&p[..PLAIN_LEN - 1])), "shape");
    p[0] = 0xff;
    assert_eq!(category(BoxRequest::unpack(&p)), "shape", "length");

    // --- signed for one owner: every field and the owner are covered
    let r = request(Some("Алиса"), Some("привет"), ext_of(20));
    assert_eq!(category(r.verify(&account("carol").npub)), "signature");
    let d0 = r.digest(&bob.npub).expect("digest");
    type Change = (&'static str, fn(&mut BoxRequest));
    let changes: [Change; 9] = [
        ("i", |r| r.id[0] ^= 1),
        ("d", |r| r.dest.padding[0] ^= 1),
        ("x", |r| r.statics[0].key[0] ^= 1),
        ("k", |r| r.key[0] ^= 1),
        ("t", |r| r.created_at += 1),
        ("e", |r| r.expires_at += 1),
        ("nm", |r| r.name = Some("Боб".into())),
        ("nt", |r| r.note = None),
        ("z", |r| r.ext = ext_of(21)),
    ];
    for (what, change) in changes {
        let mut m = r.clone();
        change(&mut m);
        assert_ne!(m.digest(&bob.npub).expect("digest"), d0, "{what}");
        assert_eq!(category(m.verify(&bob.npub)), "signature", "{what}");
    }
    let mut m = r.clone();
    m.npub = account("mallory").npub;
    assert_eq!(category(m.verify(&bob.npub)), "signature", "n");
    // nobody signs for another npub
    assert_eq!(
        category(m.sign(&account("alice").secret, &bob.npub, &AUX)),
        "shape"
    );

    // --- the term
    let day = 86_400;
    let mut long = request(None, None, Map::new());
    long.expires_at = T0 + MAX_BOX_LIFETIME_S;
    assert_eq!(category(long.encode()), "ok");
    long.expires_at += 1;
    assert_eq!(category(long.encode()), "future", "more than 365 days");
    long.expires_at = T0;
    assert_eq!(category(long.encode()), "shape", "no term at all");
    let r = request(None, None, Map::new());
    assert_eq!(category(r.check_time(T0)), "ok");
    assert_eq!(category(r.check_time(T0 - FUTURE_SKEW_S)), "ok");
    assert_eq!(category(r.check_time(T0 - FUTURE_SKEW_S - 1)), "future");
    assert_eq!(category(r.check_time(T0 + 30 * day + EXPIRY_SKEW_S)), "ok");
    assert_eq!(
        category(r.check_time(T0 + 30 * day + EXPIRY_SKEW_S + 1)),
        "expired"
    );

    // --- the invitation it stands for
    let inv = r.invitation();
    assert_eq!(
        (inv.mode, inv.expires_at),
        (InviteMode::Once, Some(r.expires_at))
    );
    assert_eq!((inv.npub, inv.id, inv.key), (r.npub, r.id, r.key));
    inv.encode().expect("stored as an invitation");

    // --- unknown things: extension keys are taken, other keys refused
    let mut v = inim_cbor::decode(&r.encode().expect("e")).expect("cbor");
    let Value::Map(m) = &mut v else { panic!("map") };
    m.insert(Key::from("q"), Value::Uint(1));
    let b = inim_cbor::encode(&v).expect("cbor");
    assert_eq!(category(BoxRequest::decode(&b)), "shape", "unknown key");
    let nested = Map::from([
        (Key::from("hub"), Value::map([("a", Value::Uint(1))])),
        (
            Key::from("later"),
            Value::Array(vec![Value::Null, Value::Bool(true)]),
        ),
    ]);
    let e = request(Some("Алиса"), None, nested.clone());
    let back = BoxRequest::decode(&e.encode().expect("e")).expect("extensions are taken");
    assert_eq!(back.ext, nested);
    back.verify(&bob.npub)
        .expect("and stay under the signature");
    // `z` is a map that is not empty
    for z in [Value::Map(Map::new()), Value::Uint(1)] {
        let Value::Map(m) = &mut v else { panic!("map") };
        m.remove(&Key::from("q"));
        m.insert(Key::from("z"), z);
        assert_eq!(
            category(BoxRequest::decode(&inim_cbor::encode(&v).expect("cbor"))),
            "shape"
        );
    }

    // --- cells and records
    let sealed = seal(&r.pack().expect("p"), &bob.npub, &h32("one"), &h32("n")).expect("seal");
    let c = Cell::request(&sealed).expect("cell");
    assert_eq!(
        (c.kind(), c.sealed()),
        (CellKind::Request, Some(&sealed[..]))
    );
    assert!(c.as_bytes()[1 + SEALED_LEN..].iter().all(|b| *b == 0));
    let mut later = vec![0x2a; CELL_LEN];
    later[0] = 9;
    let later = Cell::from_bytes(&later).expect("cell");
    assert_eq!((later.kind(), later.sealed()), (CellKind::Unknown(9), None));
    let rec = BoxRecord {
        cells: [later.clone(), Cell::empty(), c.clone()],
    };
    let mut b = rec.encode();
    assert_eq!(b.len(), RECORD_LEN);
    assert_eq!(BoxRecord::decode(&b).expect("record"), rec);
    assert_eq!(rec.occupied().count(), 2);
    // the reserved bytes are not read
    b[RECORD_LEN - 1] = 1;
    assert_eq!(BoxRecord::decode(&b).expect("record"), rec);
    assert_eq!(category(BoxRecord::decode(&b[1..])), "shape");
    // bytes after the sealed request are not read either
    let mut filled = c.as_bytes().to_vec();
    filled[CELL_LEN - 1] = 1;
    let filled = Cell::from_bytes(&filled).expect("cell");
    assert_eq!(filled.sealed(), Some(&sealed[..]));

    // --- sealing: another key, a changed byte, a key that is no point
    assert_eq!(
        category(open(&sealed, &account("carol").secret)),
        "signature"
    );
    for i in [0, 40, 80, SEALED_LEN - 1] {
        let mut s = sealed.clone();
        s[i] ^= 1;
        assert_ne!(category(open(&s, &bob.secret)), "ok", "byte {i}");
    }
    let mut s = sealed.clone();
    s[32] = 1;
    assert_eq!(category(open(&s, &bob.secret)), "shape", "another version");
    let not_a_point = [0xff; 32];
    assert!(!is_usable_npub(&not_a_point) && is_usable_npub(&bob.npub));
    assert_eq!(
        category(seal(
            &r.pack().expect("p"),
            &not_a_point,
            &h32("one"),
            &h32("n")
        )),
        "shape"
    );

    // --- slots: eight different ones per npub
    let seeds = slot_seeds(&bob.npub);
    let all: std::collections::BTreeSet<_> = seeds
        .iter()
        .chain(slot_seeds(&account("carol").npub).iter())
        .copied()
        .collect();
    assert_eq!(all.len(), 2 * usize::from(BOX_SLOTS));
    assert_eq!(seeds[3], slot_seed(&bob.npub, 3));
}

fn h(b: &[u8]) -> String {
    hex::encode(b)
}

fn build() -> J {
    let bob = account(OWNER);
    let accounts: Vec<J> = ACCOUNTS
        .iter()
        .map(|n| {
            let a = account(n);
            json!({ "name": n, "secret": h(&a.secret), "npub": h(&a.npub) })
        })
        .collect();
    let (name, note) = ("я".repeat(64), "ж".repeat(180));
    let nested = Map::from([
        (Key::from("hub"), Value::map([("a", Value::Uint(1))])),
        (
            Key::from("later"),
            Value::Array(vec![Value::Null, Value::Bool(true)]),
        ),
    ]);
    let mut year = request(Some("Alice"), None, Map::new());
    year.expires_at = T0 + MAX_BOX_LIFETIME_S;
    sign(&mut year);
    let requests = [
        ("bare", request(None, None, Map::new())),
        (
            "texts",
            request(
                Some("Алиса"),
                Some("Мы виделись вчера.\nДобавь меня."),
                Map::new(),
            ),
        ),
        ("year", year),
        ("extensions", request(Some("Alice"), None, nested)),
        (
            "largest",
            request(Some(&name), Some(&note), ext_of(EXT_RESERVE)),
        ),
    ];
    let mut cells = Vec::new();
    let valid: Vec<J> = requests
        .iter()
        .map(|(n, r)| {
            let one_time = h32(&format!("INIM/test/box/one-time/{n}"));
            let nonce = h32(&format!("INIM/test/box/nonce/{n}"));
            let sealed =
                seal(&r.pack().expect("pack"), &bob.npub, &one_time, &nonce).expect("seal");
            let cell = Cell::request(&sealed).expect("cell");
            cells.push(cell.clone());
            json!({
                "name": n,
                "request": h(&r.encode().expect("encode")),
                "digest": h(&r.digest(&bob.npub).expect("digest")),
                "one_time": h(&one_time),
                "nonce": h(&nonce),
                "cell": h(cell.as_bytes()),
            })
        })
        .collect();
    let mut later = vec![0x2a; CELL_LEN];
    later[0] = 9;
    let record = BoxRecord {
        cells: [
            cells[1].clone(),
            Cell::from_bytes(&later).expect("cell"),
            Cell::empty(),
        ],
    };
    // refusals: the encoding, and what is wrong with it
    let ok = request(Some("Alice"), None, Map::new());
    let with = |f: &dyn Fn(&mut Map)| {
        let mut v = inim_cbor::decode(&ok.encode().expect("e")).expect("cbor");
        let Value::Map(m) = &mut v else { panic!("map") };
        f(m);
        h(&inim_cbor::encode(&v).expect("cbor"))
    };
    let set = |k: &'static str, v: Value| {
        with(&move |m: &mut Map| {
            m.insert(Key::from(k), v.clone());
        })
    };
    let refused = [
        ("unknown_key", set("q", Value::Uint(1)), "shape"),
        (
            "later_version",
            set("v", Value::Uint(2)),
            "protocol_mismatch",
        ),
        ("e_not_after_t", set("e", Value::Uint(T0)), "shape"),
        (
            "e_beyond_365_days",
            set("e", Value::Uint(T0 + MAX_BOX_LIFETIME_S + 1)),
            "future",
        ),
        (
            "empty_extensions",
            set("z", Value::Map(Map::new())),
            "shape",
        ),
        (
            "name_with_a_line_feed",
            set("nm", Value::text("a\nb")),
            "text",
        ),
        ("zero_key", set("k", Value::Bytes(vec![0; 32])), "shape"),
        (
            "another_name",
            set("nm", Value::text("Mallory")),
            "signature",
        ),
        (
            "another_seeker",
            set("n", Value::Bytes(account("mallory").npub.to_vec())),
            "signature",
        ),
    ];
    json!({
        "description": "The INIM request box (ADR-024). Test keys only. Signatures use all-zero BIP-340 auxiliary randomness, and the one-time keys and nonces are fixed, so that the bytes are reproducible; the product draws them fresh.",
        "version": 1,
        "domains": { "request": DOMAIN_BOX_REQUEST, "slot": DOMAIN_BOX_SLOT },
        "accounts": accounts,
        "seeker": "alice",
        "owner": OWNER,
        "slot_seeds": slot_seeds(&bob.npub).iter().map(|s| h(s)).collect::<Vec<_>>(),
        "valid": valid,
        "record": { "hex": h(&record.encode()), "cells": ["request", "unknown", "empty"] },
        "refused": refused.iter().map(|(n, x, c)| json!({ "name": n, "request": x, "category": c })).collect::<Vec<_>>(),
    })
}

#[test]
fn bf2_request_box_vectors() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = dir.join("vectors/box.v1.json");
    let text = serde_json::to_string_pretty(&build()).expect("test data") + "\n";
    if std::env::var_os("INIM_WIRE_REGEN").is_some() {
        std::fs::write(&path, &text).expect("test data");
    }
    let committed = std::fs::read_to_string(&path).expect("vectors/box.v1.json");
    assert_eq!(
        committed, text,
        "the committed box vectors differ from what the code builds"
    );
    // The committed refusals give their categories here too.
    let v: J = serde_json::from_str(&committed).expect("test data");
    let refused = v["refused"].as_array().expect("refused");
    for c in refused {
        let b = hex::decode(c["request"].as_str().expect("hex")).expect("hex");
        let got = category(BoxRequest::decode(&b).and_then(|r| r.verify(&account(OWNER).npub)));
        assert_eq!(
            got,
            c["category"].as_str().expect("category"),
            "{}",
            c["name"]
        );
    }
    let out = Command::new("python3")
        .arg("-I")
        .arg(dir.join("../ci/box-vectors.py"))
        .arg(&path)
        .output()
        .expect("python3");
    let stdout = String::from_utf8_lossy(&out.stdout);
    report(&format!("BF2 python: {}", stdout.trim()));
    assert!(
        out.status.success() && stdout.contains("ALL OK"),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

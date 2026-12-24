//! Records of the request box (ADR-024; `inim_els::record`), rows W9 and W10
//! of docs/plans/p4-test-matrix.md: the committed vectors
//! (`vectors/box-record.txt`) are what the code builds, an independent
//! checker (`crates/ci/box-record-vectors.py`, written from the documents)
//! agrees on every one, and what must not open does not.
//!
//! `INIM_ELS_REGEN=1` writes the vectors anew.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use common::Replay;
use inim_els::record::{LAST_DAY, SlotDay, seal};
use inim_els::{Error, LEASESET_LEN};
use inim_i2cp::LocalKeys;
use sha2::{Digest, Sha256};

/// Bytes of a payload of the box (`inim_wire::request_box::RECORD_LEN`).
const PAYLOAD: usize = 3_851;

/// `n` reproducible bytes.
fn bytes(name: &str, n: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(n + 32);
    let mut i = 0u32;
    while v.len() < n {
        let mut h = Sha256::new();
        h.update(name.as_bytes());
        h.update(i.to_be_bytes());
        v.extend_from_slice(&h.finalize());
        i += 1;
    }
    v.truncate(n);
    v
}

fn seed(npub: &[u8], slot: u8) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"INIM/box-slot/v1");
    h.update(npub);
    h.update([slot]);
    h.finalize().into()
}

struct Case {
    name: &'static str,
    npub: [u8; 32],
    slot: u8,
    published: u32,
    expires: u16,
    payload: Vec<u8>,
}

fn cases() -> Vec<Case> {
    let npub = |n: &str| <[u8; 32]>::try_from(bytes(n, 32)).expect("32 bytes");
    let day = 20_811u32; // 2026-12-24
    vec![
        // as the core puts it on i2pd floodfills: 23:00 of its day, 18.2 h
        Case {
            name: "today",
            npub: npub("bob"),
            slot: 0,
            published: day * 86_400 + 23 * 3_600,
            expires: u16::MAX,
            payload: bytes("cells", PAYLOAD),
        },
        // the day after a leap day, the last slot
        Case {
            name: "ahead",
            npub: npub("bob"),
            slot: 7,
            published: 1_835_481_600,
            expires: u16::MAX,
            payload: vec![0; PAYLOAD],
        },
        // on Java floodfills: a quarter of an hour
        Case {
            name: "live",
            npub: npub("carol"),
            slot: 3,
            published: day * 86_400 + 43_211,
            expires: 840,
            payload: bytes("live", PAYLOAD),
        },
        // what somebody else may put: another length, the last second there is
        Case {
            name: "short",
            npub: npub("bob"),
            slot: 1,
            published: u32::MAX,
            expires: 1,
            payload: bytes("short", 100),
        },
        Case {
            name: "empty",
            npub: npub("bob"),
            slot: 2,
            published: day * 86_400,
            expires: 0,
            payload: vec![],
        },
    ]
}

fn build() -> String {
    let mut out = String::from(
        "# Records of the request box (ADR-024), made by crates/inim-els/tests/box_record.rs\n\
         # with fixed random bytes; the product draws them fresh. Checked by\n\
         # crates/ci/box-record-vectors.py.\n",
    );
    let mut line = |k: &str, v: String| {
        out.push_str(k);
        out.push(' ');
        out.push_str(&v);
        out.push('\n');
    };
    let mut first = None;
    for c in cases() {
        let s = seed(&c.npub, c.slot);
        let (salt, t) = (
            bytes(&format!("salt {}", c.name), 32),
            bytes(&format!("t {}", c.name), 80),
        );
        let mut rng = Replay([salt.clone(), t.clone()].concat(), 0);
        let (r, hash) = seal(&s, c.published, c.expires, &c.payload, &mut rng).expect("seal");
        assert_eq!(rng.1, 112, "random bytes drawn");
        line("record", c.name.into());
        line("npub", hex::encode(c.npub));
        line("slot", c.slot.to_string());
        line("seed", hex::encode(s));
        line("day", (c.published / 86_400).to_string());
        line("published", c.published.to_string());
        line("expires", c.expires.to_string());
        line("salt", hex::encode(salt));
        line("t", hex::encode(t));
        line("payload", format!("0x{}", hex::encode(&c.payload)));
        line("store_hash", hex::encode(hash));
        line("bytes", hex::encode(&r));
        if c.name == "short" {
            first = Some((s, c.published / 86_400, r));
        }
    }
    // refused with the keys of `seed` on `day`
    let (s, day, good) = first.expect("short");
    let flip = |at: usize| {
        let mut r = good.clone();
        r[at] ^= 1;
        r
    };
    let refused: Vec<(&str, u32, Vec<u8>)> = vec![
        ("another_day", day - 1, good.clone()),
        ("another_key", day, flip(5)),
        ("a_changed_key_type", day, flip(1)),
        ("a_changed_time", day, flip(37)),
        ("a_changed_term", day, flip(39)),
        ("offline_keys", day, flip(41)),
        ("a_changed_payload", day, flip(44 + 32 + 50)),
        ("a_changed_signature", day, flip(good.len() - 1)),
        ("cut", day, good[..good.len() - 1].to_vec()),
        ("longer", day, [good.clone(), vec![0]].concat()),
        ("a_length_that_does_not_add_up", day, flip(43)),
        ("nothing", day, vec![]),
    ];
    for (name, day, r) in refused {
        line("refused", name.into());
        line("seed", hex::encode(s));
        line("day", day.to_string());
        line("bytes", format!("0x{}", hex::encode(r)));
    }
    out
}

/// The blocks of a vector file: each begins with `record` or `refused`.
fn blocks(text: &str) -> Vec<BTreeMap<String, String>> {
    let mut v: Vec<BTreeMap<String, String>> = vec![];
    for l in text.lines().filter(|l| !l.starts_with('#')) {
        let (k, x) = l.split_once(' ').expect("key value");
        if matches!(k, "record" | "refused") {
            v.push(BTreeMap::new());
        }
        let x = x.trim_start_matches("0x");
        v.last_mut().expect("block").insert(k.into(), x.into());
    }
    v
}

fn unhex(b: &BTreeMap<String, String>, k: &str) -> Vec<u8> {
    hex::decode(&b[k]).expect("hex")
}

/// W9: the committed vectors are what the code builds, they open, and the
/// independent checker agrees.
#[test]
fn w9_box_record_vectors() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = dir.join("tests/vectors/box-record.txt");
    let text = build();
    if std::env::var_os("INIM_ELS_REGEN").is_some() {
        std::fs::write(&path, &text).expect("write");
    }
    let committed = std::fs::read_to_string(&path).expect("vectors/box-record.txt");
    assert!(
        committed == text,
        "the committed vectors differ from what the code builds"
    );
    let (mut good, mut bad) = (0, 0);
    for b in blocks(&committed) {
        let seed: [u8; 32] = unhex(&b, "seed").try_into().expect("seed");
        let k = SlotDay::new(&seed, b["day"].parse().expect("day")).expect("day");
        let bytes = unhex(&b, "bytes");
        match k.open(&bytes) {
            Ok(r) => {
                assert_eq!(b["store_hash"], hex::encode(k.store_hash()));
                assert_eq!(r.payload, unhex(&b, "payload"), "{}", b["record"]);
                assert_eq!(b["published"], r.published.to_string());
                assert_eq!(b["expires"], r.expires.to_string());
                if r.payload.len() == PAYLOAD {
                    assert_eq!(bytes.len(), LEASESET_LEN, "as long as every LeaseSet");
                }
                good += 1;
            }
            Err(e) => {
                assert!(b.contains_key("refused"), "{b:?}: {e}");
                bad += 1;
            }
        }
    }
    assert_eq!((good, bad), (5, 12));
    let out = Command::new("python3")
        .arg("-I")
        .arg(dir.join("../ci/box-record-vectors.py"))
        .arg(&path)
        .output()
        .expect("python3");
    let stdout = String::from_utf8_lossy(&out.stdout);
    println!("W9 python: {}", stdout.trim());
    assert!(
        out.status.success() && stdout.contains("ALL OK n=17"),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// W10: a record opens by the day it is asked for, whatever its `published`
/// says; every other day's key and every other slot's opens nothing; the
/// keys are a Destination's; nothing is printed.
#[test]
fn w10_records_of_others() {
    let s = seed(&bytes("bob", 32), 4);
    let day = 20_811u32;
    // The key is the seed's as a Destination's signing key: i2pd's own code
    // blinds that one (W1, W10 of the stand job).
    let dest = LocalKeys::from_parts(&s, &[8; 32], &[7; 32]);
    let a_pub = dest.destination().signing_key();
    for d in [0, day, LAST_DAY] {
        let date = inim_els::blind::utc_date(d * 86_400);
        let blinded = inim_els::blind::blinded_public(&a_pub, &date).expect("point");
        assert_eq!(
            SlotDay::new(&s, d).expect("day").store_hash(),
            inim_els::blind::store_hash(&blinded)
        );
    }
    assert!(matches!(
        SlotDay::new(&s, LAST_DAY + 1),
        Err(Error::Unsupported(_))
    ));
    // sealed twice: nothing alike but the header
    let p = bytes("cells", PAYLOAD);
    let mut os = inim_els::OsRandom;
    let (a, ha) = seal(&s, day * 86_400 + 5, 600, &p, &mut os).expect("seal");
    let (b, hb) = seal(&s, day * 86_400 + 5, 600, &p, &mut os).expect("seal");
    assert_eq!(ha, hb);
    assert_eq!(a[..44], b[..44]);
    let same = a[44..].iter().zip(&b[44..]).filter(|(x, y)| x == y).count();
    assert!(same < 100, "{same} equal bytes of {}", a.len() - 44);
    // other days, other slots
    for d in [day - 1, day + 1] {
        assert!(SlotDay::new(&s, d).expect("day").open(&a).is_err());
    }
    let other = seed(&bytes("bob", 32), 5);
    assert!(SlotDay::new(&other, day).expect("day").open(&a).is_err());
    // a writer who puts another time under this day's key: the reader gets
    // it, with the time it says (i2pd keeps the largest)
    let forged = common::record_of_day(&s, day, day * 86_400 + 9 * 86_400, 0, &p);
    let r = SlotDay::new(&s, day)
        .expect("day")
        .open(&forged)
        .expect("opens by the day asked for");
    assert_eq!(r.published, (day + 9) * 86_400);
    assert!(r.payload == p);
    assert!(
        SlotDay::new(&s, day + 9)
            .expect("day")
            .open(&forged)
            .is_err()
    );
    // flags, well signed: keys that sign for the slot's, which nobody needs
    // here and the router refuses
    let offline = common::record_of_day(&s, day, day * 86_400, 1, &p);
    assert!(matches!(
        SlotDay::new(&s, day).expect("day").open(&offline),
        Err(Error::Unsupported(_))
    ));
    // too long for a LeaseSet
    assert_eq!(
        seal(&s, 1, 1, &vec![0; 65_504], &mut os).err(),
        Some(Error::TooLarge)
    );
    let k = SlotDay::new(&s, day).expect("day");
    assert_eq!(format!("{k:?} {r:?}"), "SlotDay { .. } Record(3851 bytes)");
}

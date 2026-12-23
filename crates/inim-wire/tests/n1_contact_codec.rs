//! N1: every contact object round-trips canonically; the decoders refuse
//! everything outside the frozen format (ADR-005 "Wire formats (frozen)").
//! Criteria: docs/plans/p4-test-matrix.md, WP4.

mod support;

use inim_wire::contact::{
    CardUpdate, ContactCard, ContactError, EnrollReq, EnrollResp, Invitation, Offer, Rotate,
    is_usable_x25519,
};
use support::{Kind, T0, check_all, fixtures, refusals};

fn round_trip<T: PartialEq + std::fmt::Debug>(
    name: &str,
    bytes: Vec<u8>,
    decode: impl Fn(&[u8]) -> Result<T, ContactError>,
    encode: impl Fn(&T) -> Result<Vec<u8>, ContactError>,
    expected: &T,
) {
    let decoded = decode(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(&decoded, expected, "{name}: decoded fields");
    assert_eq!(
        encode(&decoded).expect("re-encode"),
        bytes,
        "{name}: canonical"
    );
    // Canonical CBOR of the ADR-003 profile: inim-cbor refuses any other form.
    assert_eq!(
        inim_cbor::encode(&inim_cbor::decode(&bytes).expect("profile")).expect("profile"),
        bytes
    );
}

#[test]
fn n1_contact_codec() {
    let f = fixtures();
    for (n, c) in [("card_alice", &f.card_alice), ("card_bob", &f.card_bob)] {
        round_trip(
            n,
            c.encode().expect("encode"),
            ContactCard::decode,
            ContactCard::encode,
            c,
        );
    }
    for (n, i) in [
        ("invite_once", &f.invite_once),
        ("invite_once_auto", &f.invite_once_auto),
        ("invite_link", &f.invite_link),
        ("invite_link_expiring", &f.invite_link_expiring),
    ] {
        round_trip(
            n,
            i.encode().expect("encode"),
            Invitation::decode,
            Invitation::encode,
            i,
        );
    }
    for (n, r) in [("req_once", &f.req_once.req), ("req_link", &f.req_link.req)] {
        round_trip(
            n,
            r.encode().expect("encode"),
            EnrollReq::decode,
            EnrollReq::encode,
            r,
        );
    }
    for (n, r) in [
        ("resp_accepted", &f.resp_accepted),
        ("resp_crossed", &f.resp_crossed),
        ("resp_consumed", &f.resp_consumed),
        ("resp_expired", &f.resp_expired),
    ] {
        round_trip(
            n,
            r.encode().expect("encode"),
            EnrollResp::decode,
            EnrollResp::encode,
            r,
        );
    }
    for (n, r) in [
        ("rotate_new", &f.rotate_new),
        ("rotate_applied", &f.rotate_applied),
    ] {
        round_trip(
            n,
            r.encode().expect("encode"),
            Rotate::decode,
            Rotate::encode,
            r,
        );
        let content = r.to_content().expect("content");
        assert_eq!(
            &Rotate::from_content(&content).expect("content"),
            r,
            "{n} content"
        );
    }
    round_trip(
        "offer",
        f.offer.encode().expect("encode"),
        Offer::decode,
        Offer::encode,
        &f.offer,
    );
    let content = f.offer.to_content().expect("content");
    assert_eq!(Offer::from_content(&content).expect("content"), f.offer);
    round_trip(
        "card_update",
        f.card_update.encode().expect("encode"),
        CardUpdate::decode,
        CardUpdate::encode,
        &f.card_update,
    );
    let content = f.card_update.to_content().expect("content");
    assert_eq!(
        CardUpdate::from_content(&content).expect("content"),
        f.card_update
    );

    // The secrets an Invitation and a request carry never reach `Debug`.
    let dbg = format!("{:?} {:?}", f.invite_once, f.req_once.req);
    for secret in [f.invite_once.key, f.req_once.req.kab_priv] {
        let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        assert!(!dbg.contains(&hex), "Debug prints a secret");
    }
    assert!(!dbg.contains("Alice"), "Debug prints the unverified name");

    // Encoding refuses what decoding refuses.
    let mut bad = f.card_alice.clone();
    bad.statics.clear();
    assert_eq!(bad.encode(), Err(ContactError::Shape("x count")));
    let mut bad = f.invite_once.clone();
    bad.expires_at = None;
    assert!(matches!(bad.encode(), Err(ContactError::Shape(_))));
    let mut bad = f.req_once.req.clone();
    bad.note = Some("\u{202E}".into());
    assert!(matches!(bad.encode(), Err(ContactError::Text(_))));

    // The X25519 public-key rule: the seven keys of small order and their
    // top-bit twins are unusable, real public keys are usable.
    for h in support::SMALL_ORDER {
        let mut k: [u8; 32] = hex::decode(h).expect("hex").try_into().expect("32 bytes");
        assert!(!is_usable_x25519(&k), "{h}");
        k[31] |= 0x80;
        assert!(!is_usable_x25519(&k), "{h} with the top bit");
    }
    for i in 0..256 {
        let (_, public) = support::client_key(&format!("usable/{i}"));
        assert!(is_usable_x25519(&public), "public key {i}");
        let mut top = public;
        top[31] |= 0x80;
        assert!(!is_usable_x25519(&top), "public key {i} with the top bit");
    }

    // Every decode-stage refusal of the battery.
    let mut n = 0;
    for c in refusals(&f) {
        let Some(cat @ ("cbor" | "protocol_mismatch" | "shape" | "text" | "too_large")) =
            c.category
        else {
            continue;
        };
        let got = check_all(c.kind, &c.bytes, c.now);
        assert_eq!(
            got.as_ref().map_err(ContactError::category),
            Err(cat),
            "{}: {got:?}",
            c.name
        );
        n += 1;
    }
    assert!(n >= 80, "decode-stage refusals: {n}");
    let _ = (Kind::Card, T0);
    println!("N1: 17 objects round-trip canonically; {n} decode-stage refusals as expected");
}

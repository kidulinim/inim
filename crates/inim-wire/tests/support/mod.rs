//! Shared fixtures of the WP4 contact-object tests (rows N1 … N7,
//! docs/plans/p4-test-matrix.md): deterministic test identities, INIM
//! Destinations built by `inim-i2cp`, one object of every kind.
#![allow(dead_code, reason = "each test binary uses part of the fixtures")]

use inim_cbor::{Key, Value};
use inim_i2cp::keys::{LocalKeys, x25519_public};
use inim_wire::contact::{
    CardUpdate, ContactCard, ContactError, DestRef, EnrollReq, EnrollResp, EnrollResult,
    Invitation, InviteMode, Offer, Policy, Rotate, RotateStep, StaticKey, npub_of, request_hash,
};
use sha2::{Digest, Sha256};

/// 2026-12-18 12:00:00 UTC: the time every vector is checked at.
pub const T0: u64 = 1_797_595_200;
/// BIP-340 auxiliary randomness of the vectors (the product draws it fresh).
pub const AUX: [u8; 32] = [0u8; 32];

/// Prints a measurement and, when `INIM_P3_REPORT` names a file, appends it
/// there (the evidence of the CI run).
pub fn report(line: &str) {
    println!("{line}");
    if let Some(path) = std::env::var_os("INIM_P3_REPORT") {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .expect("report file");
        writeln!(f, "{line}").expect("write report");
    }
}

pub fn h32(label: &str) -> [u8; 32] {
    Sha256::digest(label.as_bytes()).into()
}

pub fn h16(label: &str) -> [u8; 16] {
    let d = h32(label);
    let mut out = [0u8; 16];
    out.copy_from_slice(&d[..16]);
    out
}

/// A test account: its Nostr secret and npub.
#[derive(Debug, Clone, Copy)]
pub struct Account {
    pub name: &'static str,
    pub secret: [u8; 32],
    pub npub: [u8; 32],
}

pub fn account(name: &'static str) -> Account {
    let secret = h32(&format!("INIM/test/nostr/{name}"));
    Account {
        name,
        secret,
        npub: npub_of(&secret).expect("test key is a valid secp256k1 scalar"),
    }
}

pub const ACCOUNTS: [&str; 4] = ["alice", "bob", "carol", "mallory"];

/// A test Destination: its keys (via `inim-i2cp`) and its LeaseSet key.
#[derive(Debug)]
pub struct Dest {
    pub name: &'static str,
    pub keys: LocalKeys,
    /// The LeaseSet encryption key's public half (`ecies_static_pub[]`).
    pub ls_static: [u8; 32],
}

pub fn dest(name: &'static str) -> Dest {
    let keys = LocalKeys::from_parts(
        &h32(&format!("INIM/test/dest/{name}/seed")),
        &h32(&format!("INIM/test/dest/{name}/crypto")),
        &h32(&format!("INIM/test/dest/{name}/padding")),
    );
    Dest {
        name,
        keys,
        ls_static: x25519_public(&h32(&format!("INIM/test/dest/{name}/ls"))),
    }
}

pub const DESTS: [&str; 6] = [
    "alice-lane1",
    "alice-lane2",
    "alice-enroll",
    "alice-link",
    "bob-lane1",
    "carol-lane1",
];

impl Dest {
    /// The compact form: signing key, identity X25519 key, padding block.
    pub fn dest_ref(&self) -> DestRef {
        let d = self.keys.destination();
        let mut padding = [0u8; 32];
        padding.copy_from_slice(&d.as_bytes()[32..64]);
        DestRef {
            signing: d.signing_key(),
            crypto: d.crypto_key(),
            padding,
        }
    }

    pub fn statics(&self) -> Vec<StaticKey> {
        vec![StaticKey {
            enc_type: 4,
            key: self.ls_static,
        }]
    }

    pub fn hash(&self) -> [u8; 32] {
        self.keys.destination().ident_hash()
    }
}

/// An X25519 client key: (private, public).
pub fn client_key(label: &str) -> ([u8; 32], [u8; 32]) {
    let k = h32(&format!("INIM/test/client/{label}"));
    (k, x25519_public(&k))
}

/// Opaque bytes standing in for a TLS-serialized KeyPackage (the format
/// carries it as bytes; the engine validates it in patch B1).
pub fn fake_key_package(label: &str, len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    let mut ctr = 0u32;
    while out.len() < len {
        out.extend_from_slice(&h32(&format!("INIM/test/kp/{label}/{ctr}")));
        ctr += 1;
    }
    out.truncate(len);
    out
}

pub fn card(who: Account, lane: &Dest, features: &[&str], created_at: u64) -> ContactCard {
    let mut c = ContactCard {
        npub: who.npub,
        dest: lane.dest_ref(),
        statics: lane.statics(),
        features: features.iter().map(|s| (*s).to_owned()).collect(),
        created_at,
        sig: [0; 64],
    };
    c.sign(&who.secret, &AUX).expect("sign card");
    c
}

#[allow(clippy::too_many_arguments, reason = "a fixture with every field")]
pub fn invitation(
    who: Account,
    mode: InviteMode,
    id_label: &str,
    dest: &Dest,
    key: [u8; 32],
    expires_at: Option<u64>,
    policy: Policy,
    name: Option<&str>,
) -> Invitation {
    let mut i = Invitation {
        mode,
        npub: who.npub,
        id: h16(&format!("INIM/test/id/{id_label}")),
        dest: dest.dest_ref(),
        statics: dest.statics(),
        key,
        expires_at,
        policy,
        name: name.map(str::to_owned),
        sig: [0; 64],
    };
    i.sign(&who.secret, &AUX).expect("sign invitation");
    i
}

pub struct Request {
    pub req: EnrollReq,
    pub kba_priv: [u8; 32],
}

#[allow(clippy::too_many_arguments, reason = "a fixture with every field")]
pub fn request(
    who: Account,
    lane: &Dest,
    inv: &Invitation,
    inv_dest: &Dest,
    label: &str,
    kp_len: usize,
    name: Option<&str>,
    note: Option<&str>,
) -> Request {
    let (kba_priv, kba_pub) = client_key(&format!("{label}/kBA"));
    let (kab_priv, _) = client_key(&format!("{label}/kAB"));
    let mut req = EnrollReq {
        id: inv.id,
        inviter: inv.npub,
        dest_hash: inv_dest.hash(),
        card: card(who, lane, &[], T0 - 60),
        kba_pub,
        kab_priv,
        key_package: fake_key_package(label, kp_len),
        nonce: h16(&format!("INIM/test/nonce/{label}")),
        created_at: T0 - 30,
        name: name.map(str::to_owned),
        note: note.map(str::to_owned),
        sig: [0; 64],
    };
    req.sign(&who.secret, &AUX).expect("sign request");
    Request { req, kba_priv }
}

pub fn response(who: Account, req_body: &[u8], id: [u8; 16], result: EnrollResult) -> EnrollResp {
    let mut r = EnrollResp {
        id,
        inviter: who.npub,
        req_hash: request_hash(req_body),
        result,
        own_request: None,
        sig: [0; 64],
    };
    r.sign(&who.secret, &AUX).expect("sign response");
    r
}

/// Every object kind of the format, in one place.
pub struct Fixtures {
    pub alice: Account,
    pub bob: Account,
    pub carol: Account,
    pub alice_lane1: Dest,
    pub alice_lane2: Dest,
    pub alice_enroll: Dest,
    pub alice_link: Dest,
    pub bob_lane1: Dest,
    pub carol_lane1: Dest,
    pub card_alice: ContactCard,
    pub card_bob: ContactCard,
    pub invite_once: Invitation,
    pub invite_once_auto: Invitation,
    pub invite_link: Invitation,
    pub invite_link_expiring: Invitation,
    pub req_once: Request,
    pub req_link: Request,
    pub resp_accepted: EnrollResp,
    pub resp_crossed: EnrollResp,
    pub resp_consumed: EnrollResp,
    pub resp_expired: EnrollResp,
    pub rotate_new: Rotate,
    pub rotate_applied: Rotate,
    pub offer: Offer,
    pub card_update: CardUpdate,
}

pub fn fixtures() -> Fixtures {
    let alice = account("alice");
    let bob = account("bob");
    let carol = account("carol");
    let alice_lane1 = dest("alice-lane1");
    let alice_lane2 = dest("alice-lane2");
    let alice_enroll = dest("alice-enroll");
    let alice_link = dest("alice-link");
    let bob_lane1 = dest("bob-lane1");
    let carol_lane1 = dest("carol-lane1");
    let card_alice = card(alice, &alice_lane1, &[], T0 - 3_600);
    let card_bob = card(bob, &bob_lane1, &["test-b_1", "test.a"], T0 - 7_200);
    let invite_once = invitation(
        alice,
        InviteMode::Once,
        "once",
        &alice_enroll,
        client_key("ik/once").0,
        Some(T0 + 86_400),
        Policy::Ask,
        Some("Alice"),
    );
    let invite_once_auto = invitation(
        alice,
        InviteMode::Once,
        "once-auto",
        &alice_enroll,
        client_key("ik/once-auto").0,
        Some(T0 + 600),
        Policy::AutoAccept,
        None,
    );
    let invite_link = invitation(
        alice,
        InviteMode::Link,
        "link",
        &alice_link,
        client_key("lk/link").0,
        None,
        Policy::Ask,
        Some("Алиса 👩\u{200D}💻"),
    );
    let invite_link_expiring = invitation(
        alice,
        InviteMode::Link,
        "link-expiring",
        &alice_link,
        client_key("lk/link-expiring").0,
        Some(T0 + 30 * 86_400),
        Policy::Ask,
        None,
    );
    let req_once = request(
        bob,
        &bob_lane1,
        &invite_once,
        &alice_enroll,
        "req-once",
        450,
        Some("Bob"),
        Some("We met at the meetup.\nSee you!"),
    );
    let req_link = request(
        carol,
        &carol_lane1,
        &invite_link,
        &alice_link,
        "req-link",
        4096,
        None,
        None,
    );
    let req_once_body = req_once.req.encode().expect("encode request");
    let card_for_bob = card(alice, &alice_lane2, &[], T0 - 10);
    let resp_accepted = response(
        alice,
        &req_once_body,
        invite_once.id,
        EnrollResult::Accepted(Box::new(card_for_bob)),
    );
    // The same answer from an inviter that asked Bob too (patch D4).
    let mut resp_crossed = EnrollResp {
        own_request: Some(client_key("own-request").1),
        ..resp_accepted.clone()
    };
    resp_crossed
        .sign(&alice.secret, &AUX)
        .expect("sign response");
    let resp_consumed = response(
        alice,
        &req_once_body,
        invite_once.id,
        EnrollResult::Consumed,
    );
    let resp_expired = response(alice, &req_once_body, invite_once.id, EnrollResult::Expired);
    let rotate_new = Rotate {
        seq: 1,
        step: RotateStep::NewKey {
            key: client_key("rotate/kAB'").1,
        },
    };
    let rotate_applied = Rotate {
        seq: 1,
        step: RotateStep::Applied,
    };
    let offer = Offer {
        to: carol.npub,
        key: client_key("offer/alice-for-carol").1,
        card: card(alice, &alice_lane1, &[], T0 - 5),
    };
    let card_update = CardUpdate {
        card: card(bob, &carol_lane1, &[], T0 - 1),
    };
    Fixtures {
        alice,
        bob,
        carol,
        alice_lane1,
        alice_lane2,
        alice_enroll,
        alice_link,
        bob_lane1,
        carol_lane1,
        card_alice,
        card_bob,
        invite_once,
        invite_once_auto,
        invite_link,
        invite_link_expiring,
        req_once,
        req_link,
        resp_accepted,
        resp_crossed,
        resp_consumed,
        resp_expired,
        rotate_new,
        rotate_applied,
        offer,
        card_update,
    }
}

/// The object kinds a vector can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Card,
    Invitation,
    EnrollReq,
    EnrollResp,
    Rotate,
    Offer,
    CardUpdate,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Card => "card",
            Kind::Invitation => "invitation",
            Kind::EnrollReq => "enroll_req",
            Kind::EnrollResp => "enroll_resp",
            Kind::Rotate => "rotate",
            Kind::Offer => "offer",
            Kind::CardUpdate => "card_update",
        }
    }
}

/// The receiver's whole check of one object, in the order every implementation
/// uses: decode (CBOR, version, shape, text, size) → signatures → time.
pub fn check_all(kind: Kind, bytes: &[u8], now: u64) -> Result<(), ContactError> {
    match kind {
        Kind::Card => {
            let c = ContactCard::decode(bytes)?;
            c.verify()?;
            c.check_time(now)
        }
        Kind::Invitation => {
            let i = Invitation::decode(bytes)?;
            i.verify()?;
            i.check_time(now)
        }
        Kind::EnrollReq => {
            let r = EnrollReq::decode(bytes)?;
            r.verify()?;
            r.check_time(now)
        }
        Kind::EnrollResp => {
            let r = EnrollResp::decode(bytes)?;
            r.verify()?;
            if let EnrollResult::Accepted(c) = &r.result {
                c.check_time(now)?;
            }
            Ok(())
        }
        Kind::Rotate => Rotate::decode(bytes).map(|_| ()),
        Kind::Offer => {
            let o = Offer::decode(bytes)?;
            o.verify()?;
            o.card.check_time(now)
        }
        Kind::CardUpdate => {
            let u = CardUpdate::decode(bytes)?;
            u.verify()?;
            u.card.check_time(now)
        }
    }
}

/// Encodes a CBOR value (test data).
pub fn enc(v: &Value) -> Vec<u8> {
    inim_cbor::encode(v).expect("encode test value")
}

pub fn dec(b: &[u8]) -> Value {
    inim_cbor::decode(b).expect("decode test value")
}

/// Returns `v` (a map) with key `k` set to `x` (or removed when `None`).
pub fn with(v: &Value, k: &str, x: Option<Value>) -> Value {
    let Value::Map(m) = v else {
        panic!("not a map")
    };
    let mut m = m.clone();
    match x {
        Some(x) => {
            m.insert(Key::from(k), x);
        }
        None => {
            m.remove(&Key::from(k));
        }
    }
    Value::Map(m)
}

/// `with` applied to the map under `outer`.
pub fn with_in(v: &Value, outer: &str, k: &str, x: Option<Value>) -> Value {
    let inner = v.get(outer).expect("outer key").clone();
    with(v, outer, Some(with(&inner, k, x)))
}

/// Re-signs a mutated object so that only the mutation can make it fail
/// (a signature check would otherwise hide a shape refusal in the test).
pub fn resign(domain: &str, secret: &[u8; 32], v: &Value) -> Value {
    let unsigned = with(v, "sig", None);
    let mut hsh = Sha256::new();
    hsh.update(domain.as_bytes());
    hsh.update(enc(&unsigned));
    let digest: [u8; 32] = hsh.finalize().into();
    let sk = k256::schnorr::SigningKey::from_slice(secret).expect("test key");
    let sig = sk.sign_raw(&digest, &AUX).expect("sign").to_bytes();
    with(v, "sig", Some(Value::Bytes(sig.to_vec())))
}

// ------------------------------------------------------------ batteries

/// One refused or checked object: name, kind, bytes, the time it is checked
/// at, and the category expected from [`check_all`] (`None`: accepted).
#[derive(Debug, Clone)]
pub struct Case {
    pub name: String,
    pub kind: Kind,
    pub bytes: Vec<u8>,
    pub now: u64,
    pub category: Option<&'static str>,
}

fn case(name: &str, kind: Kind, bytes: Vec<u8>, now: u64, category: Option<&'static str>) -> Case {
    Case {
        name: name.to_owned(),
        kind,
        bytes,
        now,
        category,
    }
}

fn b(x: &[u8]) -> Value {
    Value::Bytes(x.to_vec())
}

fn flip_sig(v: &Value) -> Value {
    let mut s = v
        .get("sig")
        .and_then(Value::as_bytes)
        .expect("sig")
        .to_vec();
    s[63] ^= 1;
    with(v, "sig", Some(Value::Bytes(s)))
}

fn statics(entries: &[(u64, [u8; 32])]) -> Value {
    Value::Array(
        entries
            .iter()
            .map(|(t, k)| Value::Array(vec![Value::Uint(*t), b(k)]))
            .collect(),
    )
}

/// Replaces the first occurrence of `from` in `bytes` by `to`.
fn splice(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let at = bytes
        .windows(from.len())
        .position(|w| w == from)
        .expect("pattern present");
    let mut out = bytes[..at].to_vec();
    out.extend_from_slice(to);
    out.extend_from_slice(&bytes[at + from.len()..]);
    out
}

use inim_wire::contact::{DOMAIN_CARD, DOMAIN_ENROLL_REQ, DOMAIN_ENROLL_RESP, DOMAIN_INVITE};

/// The seven X25519 public keys of small order with the top bit clear
/// (libsodium's blocklist, little-endian).
pub const SMALL_ORDER: [&str; 7] = [
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0100000000000000000000000000000000000000000000000000000000000000",
    "e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b800",
    "5f9c95bca3508c24b1d0b1559c83ef5b04445cc4581c8e86d8224eddd09f1157",
    "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    "edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    "eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
];

/// Unusable X25519 public keys of the vectors: a valid key with the top bit
/// set, and two keys of small order (u = 1, and a point of order 8).
pub fn bad_x25519() -> [(&'static str, [u8; 32]); 3] {
    let mut top = client_key("bad/top-bit").1;
    top[31] |= 0x80;
    let small = |i: usize| -> [u8; 32] {
        hex::decode(SMALL_ORDER[i])
            .expect("hex")
            .try_into()
            .expect("32 bytes")
    };
    [
        ("top_bit", top),
        ("small_order_1", small(1)),
        ("small_order_8", small(2)),
    ]
}

/// Every refusal of the format (rows N1, N2, N4; vectors `refused`).
pub fn refusals(f: &Fixtures) -> Vec<Case> {
    let mallory = account("mallory");
    let mut out = Vec::new();
    let k = |l: &str| client_key(l).1;

    // ---- ContactCard (Bob's, with features)
    let card = dec(&f.card_bob.encode().expect("card"));
    let rs = |v: &Value| enc(&resign(DOMAIN_CARD, &f.bob.secret, v));
    let c = Kind::Card;
    let cb = enc(&card);
    out.push(case(
        "card_v2",
        c,
        enc(&with(&card, "v", Some(Value::Uint(2)))),
        T0,
        Some("protocol_mismatch"),
    ));
    out.push(case(
        "card_without_v",
        c,
        rs(&with(&card, "v", None)),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_unknown_key",
        c,
        rs(&with(&card, "zz", Some(Value::Uint(1)))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_without_t",
        c,
        rs(&with(&card, "t", None)),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_t_negative",
        c,
        rs(&with(&card, "t", Some(Value::Nint(0)))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_npub_31_bytes",
        c,
        rs(&with(&card, "n", Some(b(&[7; 31])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_sig_63_bytes",
        c,
        enc(&with(&card, "sig", Some(b(&[7; 63])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_x_empty",
        c,
        rs(&with(&card, "x", Some(Value::Array(vec![])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_x_without_type_4",
        c,
        rs(&with(&card, "x", Some(statics(&[(5, k("x5"))])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_x_unsorted",
        c,
        rs(&with(
            &card,
            "x",
            Some(statics(&[(5, k("x5")), (4, k("x4"))])),
        )),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_x_duplicate_type",
        c,
        rs(&with(
            &card,
            "x",
            Some(statics(&[(4, k("x4")), (4, k("x4b"))])),
        )),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_x_five_keys",
        c,
        rs(&with(
            &card,
            "x",
            Some(statics(&[
                (4, k("a")),
                (5, k("b")),
                (6, k("c")),
                (7, k("d")),
                (8, k("e")),
            ])),
        )),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_x_key_31_bytes",
        c,
        rs(&with(
            &card,
            "x",
            Some(Value::Array(vec![Value::Array(vec![
                Value::Uint(4),
                b(&[9; 31]),
            ])])),
        )),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_x_zero_key",
        c,
        rs(&with(&card, "x", Some(statics(&[(4, [0; 32])])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_x_type_above_u16",
        c,
        rs(&with(
            &card,
            "x",
            Some(statics(&[(4, k("x4")), (65_536, k("big"))])),
        )),
        T0,
        Some("shape"),
    ));
    for (n, key) in bad_x25519() {
        if n != "small_order_1" {
            out.push(case(
                &format!("card_x_type_4_{n}"),
                c,
                rs(&with(&card, "x", Some(statics(&[(4, key)])))),
                T0,
                Some("shape"),
            ));
        }
    }
    out.push(case(
        "card_f_empty",
        c,
        rs(&with(&card, "f", Some(Value::Array(vec![])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_f_unsorted",
        c,
        rs(&with(
            &card,
            "f",
            Some(Value::Array(vec![
                Value::text("test.b"),
                Value::text("test.a"),
            ])),
        )),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_f_duplicate",
        c,
        rs(&with(
            &card,
            "f",
            Some(Value::Array(vec![Value::text("a"), Value::text("a")])),
        )),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_f_upper_case",
        c,
        rs(&with(
            &card,
            "f",
            Some(Value::Array(vec![Value::text("Test")])),
        )),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_f_33_bytes",
        c,
        rs(&with(
            &card,
            "f",
            Some(Value::Array(vec![Value::text("a".repeat(33))])),
        )),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_d_unknown_key",
        c,
        rs(&with_in(&card, "d", "q", Some(b(&[1; 32])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_d_signing_zero",
        c,
        rs(&with_in(&card, "d", "s", Some(b(&[0; 32])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_d_without_p",
        c,
        rs(&with_in(&card, "d", "p", None)),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "card_cbor_non_shortest",
        c,
        splice(&cb, &[0x61, b'v', 0x01], &[0x61, b'v', 0x18, 0x01]),
        T0,
        Some("cbor"),
    ));
    out.push(case(
        "card_cbor_trailing_byte",
        c,
        [cb.clone(), vec![0x00]].concat(),
        T0,
        Some("cbor"),
    ));
    let mut indefinite = cb.clone();
    indefinite[0] = 0xbf;
    indefinite.push(0xff);
    out.push(case(
        "card_cbor_indefinite_map",
        c,
        indefinite,
        T0,
        Some("cbor"),
    ));
    out.push(case(
        "card_sig_flipped",
        c,
        enc(&flip_sig(&card)),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "card_t_changed",
        c,
        enc(&with(&card, "t", Some(Value::Uint(T0 - 7_199)))),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "card_signed_as_invitation",
        c,
        enc(&resign(DOMAIN_INVITE, &f.bob.secret, &card)),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "card_signed_by_mallory",
        c,
        enc(&resign(DOMAIN_CARD, &mallory.secret, &card)),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "card_sig_s_out_of_range",
        c,
        enc(&with(&card, "sig", Some(b(&[0xff; 64])))),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "card_created_in_the_future",
        c,
        rs(&with(&card, "t", Some(Value::Uint(T0 + 601)))),
        T0,
        Some("future"),
    ));

    // ---- Invitation (Alice's one-time and link)
    let inv = dec(&f.invite_once.encode().expect("invitation"));
    let link = dec(&f.invite_link.encode().expect("invitation"));
    let ri = |v: &Value| enc(&resign(DOMAIN_INVITE, &f.alice.secret, v));
    let i = Kind::Invitation;
    out.push(case(
        "invitation_v2",
        i,
        enc(&with(&inv, "v", Some(Value::Uint(2)))),
        T0,
        Some("protocol_mismatch"),
    ));
    out.push(case(
        "invitation_mode_2",
        i,
        ri(&with(&inv, "m", Some(Value::Uint(2)))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "invitation_once_without_e",
        i,
        ri(&with(&inv, "e", None)),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "invitation_link_auto_accept",
        i,
        ri(&with(&link, "h", Some(Value::Uint(1)))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "invitation_h_2",
        i,
        ri(&with(&inv, "h", Some(Value::Uint(2)))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "invitation_without_h",
        i,
        ri(&with(&inv, "h", None)),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "invitation_k_zero",
        i,
        ri(&with(&inv, "k", Some(b(&[0; 32])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "invitation_i_15_bytes",
        i,
        ri(&with(&inv, "i", Some(b(&[1; 15])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "invitation_name_bytes",
        i,
        ri(&with(&inv, "nm", Some(b(b"Alice")))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "invitation_name_empty",
        i,
        ri(&with(&inv, "nm", Some(Value::text("")))),
        T0,
        Some("text"),
    ));
    out.push(case(
        "invitation_name_65_chars",
        i,
        ri(&with(&inv, "nm", Some(Value::text("ä".repeat(65))))),
        T0,
        Some("text"),
    ));
    out.push(case(
        "invitation_name_rlo",
        i,
        ri(&with(&inv, "nm", Some(Value::text("Alice\u{202E}gpj.exe")))),
        T0,
        Some("text"),
    ));
    out.push(case(
        "invitation_name_line_feed",
        i,
        ri(&with(&inv, "nm", Some(Value::text("Al\nice")))),
        T0,
        Some("text"),
    ));
    out.push(case(
        "invitation_name_tag_smuggling",
        i,
        ri(&with(
            &inv,
            "nm",
            Some(Value::text(format!("Alice{}", tags("ignore")))),
        )),
        T0,
        Some("text"),
    ));
    out.push(case(
        "invitation_too_large",
        i,
        ri(&with(&inv, "zz", Some(b(&[5; 700])))),
        T0,
        Some("too_large"),
    ));
    out.push(case(
        "invitation_sig_flipped",
        i,
        enc(&flip_sig(&inv)),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "invitation_k_changed",
        i,
        enc(&with(&inv, "k", Some(b(&k("ik/other"))))),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "invitation_once_expired",
        i,
        enc(&inv),
        T0 + 86_400 + 61,
        Some("expired"),
    ));
    out.push(case(
        "invitation_once_expiry_too_far",
        i,
        ri(&with(&inv, "e", Some(Value::Uint(T0 + 7 * 86_400 + 61)))),
        T0,
        Some("future"),
    ));
    let link_exp = enc(&dec(&f.invite_link_expiring.encode().expect("invitation")));
    out.push(case(
        "invitation_link_expired",
        i,
        link_exp,
        T0 + 30 * 86_400 + 61,
        Some("expired"),
    ));

    // ---- ENROLL_REQ (Bob's request for the one-time invitation)
    let req = dec(&f.req_once.req.encode().expect("request"));
    let rr = |v: &Value| enc(&resign(DOMAIN_ENROLL_REQ, &f.bob.secret, v));
    let q = Kind::EnrollReq;
    out.push(case(
        "enroll_req_v2",
        q,
        enc(&with(&req, "v", Some(Value::Uint(2)))),
        T0,
        Some("protocol_mismatch"),
    ));
    out.push(case(
        "enroll_req_kp_empty",
        q,
        rr(&with(&req, "kp", Some(b(&[])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "enroll_req_kp_4097_bytes",
        q,
        rr(&with(&req, "kp", Some(b(&fake_key_package("big", 4097))))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "enroll_req_ka_zero",
        q,
        rr(&with(&req, "ka", Some(b(&[0; 32])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "enroll_req_kb_zero",
        q,
        rr(&with(&req, "kb", Some(b(&[0; 32])))),
        T0,
        Some("shape"),
    ));
    for (n, key) in bad_x25519() {
        out.push(case(
            &format!("enroll_req_kb_{n}"),
            q,
            rr(&with(&req, "kb", Some(b(&key)))),
            T0,
            Some("shape"),
        ));
    }
    out.push(case(
        "enroll_req_note_variation_selector_chain",
        q,
        rr(&with(
            &req,
            "nt",
            Some(Value::text("hi\u{E0100}\u{E0101}\u{E0102}")),
        )),
        T0,
        Some("text"),
    ));
    out.push(case(
        "enroll_req_dh_31_bytes",
        q,
        rr(&with(&req, "dh", Some(b(&[3; 31])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "enroll_req_r_17_bytes",
        q,
        rr(&with(&req, "r", Some(b(&[3; 17])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "enroll_req_without_c",
        q,
        rr(&with(&req, "c", None)),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "enroll_req_note_257_chars",
        q,
        rr(&with(&req, "nt", Some(Value::text("x".repeat(257))))),
        T0,
        Some("text"),
    ));
    out.push(case(
        "enroll_req_note_paragraph_separator",
        q,
        rr(&with(&req, "nt", Some(Value::text("a\u{2029}b")))),
        T0,
        Some("text"),
    ));
    out.push(case(
        "enroll_req_note_rlm",
        q,
        rr(&with(&req, "nt", Some(Value::text("\u{200F}שלום")))),
        T0,
        Some("text"),
    ));
    out.push(case(
        "enroll_req_note_nul",
        q,
        rr(&with(&req, "nt", Some(Value::text("a\u{0}b")))),
        T0,
        Some("text"),
    ));
    out.push(case(
        "enroll_req_name_line_feed",
        q,
        rr(&with(&req, "nm", Some(Value::text("B\nob")))),
        T0,
        Some("text"),
    ));
    let card_in = req.get("c").expect("card").clone();
    let bad_card = resign(
        DOMAIN_CARD,
        &f.bob.secret,
        &with(&card_in, "zz", Some(Value::Uint(0))),
    );
    out.push(case(
        "enroll_req_card_unknown_key",
        q,
        rr(&with(&req, "c", Some(bad_card))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "enroll_req_card_sig_flipped",
        q,
        rr(&with(&req, "c", Some(flip_sig(&card_in)))),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "enroll_req_signed_by_mallory",
        q,
        enc(&resign(DOMAIN_ENROLL_REQ, &mallory.secret, &req)),
        T0,
        Some("signature"),
    ));
    let carol_card = dec(&self::card(f.carol, &f.carol_lane1, &[], T0 - 60)
        .encode()
        .expect("card"));
    out.push(case(
        "enroll_req_card_of_another_npub",
        q,
        rr(&with(&req, "c", Some(carol_card))),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "enroll_req_note_changed",
        q,
        enc(&with(&req, "nt", Some(Value::text("Pay me.")))),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "enroll_req_signed_as_card",
        q,
        enc(&resign(DOMAIN_CARD, &f.bob.secret, &req)),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "enroll_req_created_in_the_future",
        q,
        rr(&with(&req, "t", Some(Value::Uint(T0 + 601)))),
        T0,
        Some("future"),
    ));

    // ---- ENROLL_RESP (Alice's acceptance)
    let resp = dec(&f.resp_accepted.encode().expect("response"));
    let consumed = dec(&f.resp_consumed.encode().expect("response"));
    let rp = |v: &Value| enc(&resign(DOMAIN_ENROLL_RESP, &f.alice.secret, v));
    let p = Kind::EnrollResp;
    out.push(case(
        "enroll_resp_v2",
        p,
        enc(&with(&resp, "v", Some(Value::Uint(2)))),
        T0,
        Some("protocol_mismatch"),
    ));
    out.push(case(
        "enroll_resp_accepted_without_c",
        p,
        rp(&with(&resp, "c", None)),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "enroll_resp_consumed_with_c",
        p,
        rp(&with(&consumed, "c", resp.get("c").cloned())),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "enroll_resp_s_3",
        p,
        rp(&with(&consumed, "s", Some(Value::Uint(3)))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "enroll_resp_o_31_bytes",
        p,
        rp(&with(&resp, "o", Some(b(&[4; 31])))),
        T0,
        Some("shape"),
    ));
    for (n, key) in bad_x25519() {
        out.push(case(
            &format!("enroll_resp_o_{n}"),
            p,
            rp(&with(&resp, "o", Some(b(&key)))),
            T0,
            Some("shape"),
        ));
    }
    out.push(case(
        "enroll_resp_consumed_with_o",
        p,
        rp(&with(&consumed, "o", Some(b(&client_key("own-request").1)))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "enroll_resp_o_added",
        p,
        enc(&with(&resp, "o", Some(b(&client_key("own-request").1)))),
        T0,
        Some("signature"),
    ));
    let bob_card = dec(&f.card_bob.encode().expect("card"));
    out.push(case(
        "enroll_resp_card_not_the_inviters",
        p,
        rp(&with(&resp, "c", Some(bob_card))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "enroll_resp_q_31_bytes",
        p,
        rp(&with(&resp, "q", Some(b(&[4; 31])))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "enroll_resp_sig_flipped",
        p,
        enc(&flip_sig(&resp)),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "enroll_resp_q_changed",
        p,
        enc(&with(&resp, "q", Some(b(&[4; 32])))),
        T0,
        Some("signature"),
    ));

    // ---- MLS app payloads
    let rot = dec(&f.rotate_new.encode().expect("rotate"));
    let app = dec(&f.rotate_applied.encode().expect("rotate"));
    let r = Kind::Rotate;
    out.push(case(
        "rotate_v2",
        r,
        enc(&with(&rot, "v", Some(Value::Uint(2)))),
        T0,
        Some("protocol_mismatch"),
    ));
    out.push(case(
        "rotate_new_key_without_k",
        r,
        enc(&with(&rot, "k", None)),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "rotate_applied_with_k",
        r,
        enc(&with(&app, "k", Some(b(&k("x"))))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "rotate_q_0",
        r,
        enc(&with(&rot, "q", Some(Value::Uint(0)))),
        T0,
        Some("shape"),
    ));
    out.push(case(
        "rotate_k_zero",
        r,
        enc(&with(&rot, "k", Some(b(&[0; 32])))),
        T0,
        Some("shape"),
    ));
    for (n, key) in bad_x25519() {
        out.push(case(
            &format!("rotate_k_{n}"),
            r,
            enc(&with(&rot, "k", Some(b(&key)))),
            T0,
            Some("shape"),
        ));
    }
    out.push(case(
        "rotate_s_2",
        r,
        enc(&with(&app, "s", Some(Value::Uint(2)))),
        T0,
        Some("shape"),
    ));
    let off = dec(&f.offer.encode().expect("offer"));
    let o = Kind::Offer;
    out.push(case(
        "offer_k_zero",
        o,
        enc(&with(&off, "k", Some(b(&[0; 32])))),
        T0,
        Some("shape"),
    ));
    for (n, key) in bad_x25519() {
        out.push(case(
            &format!("offer_k_{n}"),
            o,
            enc(&with(&off, "k", Some(b(&key)))),
            T0,
            Some("shape"),
        ));
    }
    out.push(case(
        "offer_to_31_bytes",
        o,
        enc(&with(&off, "to", Some(b(&[2; 31])))),
        T0,
        Some("shape"),
    ));
    let off_card = off.get("c").expect("card").clone();
    out.push(case(
        "offer_card_sig_flipped",
        o,
        enc(&with(&off, "c", Some(flip_sig(&off_card)))),
        T0,
        Some("signature"),
    ));
    let upd = dec(&f.card_update.encode().expect("update"));
    let u = Kind::CardUpdate;
    out.push(case(
        "card_update_unknown_key",
        u,
        enc(&with(&upd, "zz", Some(Value::Uint(0)))),
        T0,
        Some("shape"),
    ));
    let upd_card = upd.get("c").expect("card").clone();
    let future_card = resign(
        DOMAIN_CARD,
        &f.bob.secret,
        &with(&upd_card, "t", Some(Value::Uint(T0 + 3_600))),
    );
    out.push(case(
        "card_update_card_in_the_future",
        u,
        enc(&with(&upd, "c", Some(future_card))),
        T0,
        Some("future"),
    ));
    out
}

/// AC-T-01 at the object level: valid accepted, tampered and expired
/// rejected, the time limits at their boundaries (row N4; vectors
/// `validity`).
pub fn validity(f: &Fixtures) -> Vec<Case> {
    let mut out = Vec::new();
    let card = f.card_alice.encode().expect("card");
    let card_v = dec(&card);
    let rs = |v: &Value| enc(&resign(DOMAIN_CARD, &f.alice.secret, v));
    let (c, i, q) = (Kind::Card, Kind::Invitation, Kind::EnrollReq);
    out.push(case("card_valid", c, card.clone(), T0, None));
    out.push(case(
        "card_tampered",
        c,
        enc(&flip_sig(&card_v)),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "card_created_600_s_ahead",
        c,
        rs(&with(&card_v, "t", Some(Value::Uint(T0 + 600)))),
        T0,
        None,
    ));
    out.push(case(
        "card_created_601_s_ahead",
        c,
        rs(&with(&card_v, "t", Some(Value::Uint(T0 + 601)))),
        T0,
        Some("future"),
    ));
    let once = f.invite_once.encode().expect("invitation");
    let e = f.invite_once.expires_at.expect("once has e");
    out.push(case("once_valid", i, once.clone(), T0, None));
    out.push(case(
        "once_tampered",
        i,
        enc(&flip_sig(&dec(&once))),
        T0,
        Some("signature"),
    ));
    out.push(case(
        "once_60_s_after_expiry",
        i,
        once.clone(),
        e + 60,
        None,
    ));
    out.push(case(
        "once_61_s_after_expiry",
        i,
        once.clone(),
        e + 61,
        Some("expired"),
    ));
    let far = resign(
        DOMAIN_INVITE,
        &f.alice.secret,
        &with(&dec(&once), "e", Some(Value::Uint(T0 + 7 * 86_400 + 60))),
    );
    out.push(case(
        "once_expiry_7_days_60_s_ahead",
        i,
        enc(&far),
        T0,
        None,
    ));
    let auto = f.invite_once_auto.encode().expect("invitation");
    out.push(case("once_auto_accept_valid", i, auto, T0, None));
    let link = f.invite_link.encode().expect("invitation");
    out.push(case("link_valid", i, link.clone(), T0, None));
    out.push(case(
        "link_without_expiry_10_years_on",
        i,
        link,
        T0 + 3_650 * 86_400,
        None,
    ));
    let link_exp = f.invite_link_expiring.encode().expect("invitation");
    let le = f.invite_link_expiring.expires_at.expect("e");
    out.push(case(
        "link_with_expiry_valid",
        i,
        link_exp.clone(),
        T0,
        None,
    ));
    out.push(case(
        "link_with_expiry_expired",
        i,
        link_exp,
        le + 61,
        Some("expired"),
    ));
    let req = f.req_once.req.encode().expect("request");
    out.push(case("enroll_req_valid", q, req.clone(), T0, None));
    out.push(case(
        "enroll_req_tampered",
        q,
        enc(&flip_sig(&dec(&req))),
        T0,
        Some("signature"),
    ));
    out
}

/// One URI case: the text and the expected category (`None`: accepted, the
/// invitation it carries named by `invitation`).
#[derive(Debug, Clone)]
pub struct UriCase {
    pub name: String,
    pub uri: String,
    pub category: Option<&'static str>,
}

/// The valid URIs of the fixtures' invitations and every way to break one
/// (row N6; vectors `uri`).
pub fn uri_cases(f: &Fixtures) -> Vec<UriCase> {
    use inim_wire::contact::{INVITE_URI_PREFIX, MAX_INVITATION_BYTES, b64url_encode, b64url_len};
    let mut out = Vec::new();
    let mut push = |name: &str, uri: String, category: Option<&'static str>| {
        out.push(UriCase {
            name: name.to_owned(),
            uri,
            category,
        });
    };
    let invs = [
        ("once", &f.invite_once),
        ("once_auto", &f.invite_once_auto),
        ("link", &f.invite_link),
        ("link_expiring", &f.invite_link_expiring),
    ];
    for (n, inv) in invs {
        push(&format!("uri_{n}"), inv.to_uri().expect("uri"), None);
    }
    let once = f.invite_once.to_uri().expect("uri");
    let body = &once[INVITE_URI_PREFIX.len()..];
    push("uri_with_padding", format!("{once}="), Some("uri"));
    push(
        "uri_standard_alphabet",
        format!("{INVITE_URI_PREFIX}+{}", &body[1..]),
        Some("uri"),
    );
    push("uri_other_path", format!("inim://x/{body}"), Some("uri"));
    push(
        "uri_upper_case_scheme",
        format!("INIM://i/{body}"),
        Some("uri"),
    );
    push("uri_trailing_space", format!("{once} "), Some("uri"));
    push(
        "uri_line_break_inside",
        format!("{INVITE_URI_PREFIX}{}\n{}", &body[..10], &body[10..]),
        Some("uri"),
    );
    push("uri_empty", INVITE_URI_PREFIX.to_owned(), Some("uri"));
    push(
        "uri_length_1_mod_4",
        format!(
            "{INVITE_URI_PREFIX}{}",
            &body[..body.len() - body.len() % 4 + 1]
        ),
        Some("uri"),
    );
    // A last character with unused bits set: the same bytes would have a
    // second text form.
    let with_unused = invs
        .iter()
        .map(|(_, i)| i.to_uri().expect("uri"))
        .find(|u| !(u.len() - INVITE_URI_PREFIX.len()).is_multiple_of(4))
        .expect("an invitation whose length leaves unused bits");
    // The unused bits are the lowest bits of the last character's value,
    // zero in the canonical form: set the lowest one.
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut chars: Vec<u8> = with_unused.into_bytes();
    let last = chars.len() - 1;
    let v = ALPHABET
        .iter()
        .position(|c| *c == chars[last])
        .expect("base64url character");
    assert_eq!(v & 1, 0, "canonical: unused bits are zero");
    chars[last] = ALPHABET[v | 1];
    push(
        "uri_unused_bits_set",
        String::from_utf8(chars).expect("ascii"),
        Some("uri"),
    );
    push(
        "uri_over_the_size_limit",
        format!(
            "{INVITE_URI_PREFIX}{}",
            "A".repeat(b64url_len(MAX_INVITATION_BYTES) + 1)
        ),
        Some("too_large"),
    );
    push(
        "uri_not_cbor",
        format!("{INVITE_URI_PREFIX}{}", b64url_encode(&[0xff, 0x00, 0x01])),
        Some("cbor"),
    );
    out
}

/// Parses a URI the way the product does and gives the category.
pub fn check_uri(uri: &str, now: u64) -> Result<Invitation, ContactError> {
    let i = Invitation::from_uri(uri)?;
    i.verify()?;
    i.check_time(now)?;
    Ok(i)
}

/// One text-rule case (row N7; vectors `text`).
#[derive(Debug, Clone)]
pub struct TextCase {
    pub name: &'static str,
    pub kind: inim_wire::text::TextKind,
    pub text: String,
    /// `None`: accepted.
    pub category: Option<&'static str>,
    /// What the sender's cleaning makes of it (`None`: nothing left).
    pub cleaned: Option<String>,
}

/// `s` (ASCII) as tag characters.
pub fn tags(s: &str) -> String {
    s.bytes()
        .map(|b| char::from_u32(0xE0000 + u32::from(b)).expect("tag character"))
        .collect()
}

/// A subdivision flag: U+1F3F4, the tags of `sub`, the cancel tag.
pub fn flag(sub: &str) -> String {
    format!("\u{1F3F4}{}\u{E007F}", tags(sub))
}

pub fn text_cases() -> Vec<TextCase> {
    use inim_wire::text::{TextKind, check, clean};
    let raw: Vec<(&'static str, TextKind, String)> = vec![
        ("name_ascii", TextKind::Name, "Bob".into()),
        ("name_cyrillic", TextKind::Name, "Алиса".into()),
        ("name_arabic", TextKind::Name, "مرحبا".into()),
        (
            "name_arabic_with_rlm",
            TextKind::Name,
            "\u{200F}مرحبا\u{200F}".into(),
        ),
        (
            "name_hebrew_with_lrm",
            TextKind::Name,
            "\u{200E}שלום".into(),
        ),
        (
            "name_persian_zwnj",
            TextKind::Name,
            "می\u{200C}خواهم".into(),
        ),
        ("name_emoji_zwj", TextKind::Name, "👩\u{200D}💻".into()),
        ("name_64_chars", TextKind::Name, "ж".repeat(64)),
        ("name_65_chars", TextKind::Name, "ж".repeat(65)),
        ("name_64_four_byte_chars", TextKind::Name, "😀".repeat(64)),
        ("name_empty", TextKind::Name, String::new()),
        (
            "name_only_controls",
            TextKind::Name,
            "\u{202E}\u{2066}".into(),
        ),
        ("name_line_feed", TextKind::Name, "Al\nice".into()),
        ("name_tab", TextKind::Name, "Al\tice".into()),
        ("name_del", TextKind::Name, "Al\u{7F}ice".into()),
        ("name_c1", TextKind::Name, "Al\u{85}ice".into()),
        ("name_rlo", TextKind::Name, "Alice\u{202E}gpj.exe".into()),
        ("name_alm", TextKind::Name, "\u{61C}Ali".into()),
        (
            "name_isolates",
            TextKind::Name,
            "\u{2066}A\u{2067}B\u{2068}C\u{2069}".into(),
        ),
        (
            "note_lines",
            TextKind::Note,
            "Hi!\nWe met at the meetup.\n".into(),
        ),
        ("note_cr_lf", TextKind::Note, "Hi\r\nthere".into()),
        ("note_line_separator", TextKind::Note, "a\u{2028}b".into()),
        (
            "note_paragraph_separator",
            TextKind::Note,
            "a\u{2029}b".into(),
        ),
        ("note_256_chars", TextKind::Note, "n".repeat(256)),
        ("note_257_chars", TextKind::Note, "n".repeat(257)),
        ("note_1024_bytes", TextKind::Note, "😀".repeat(256)),
        ("name_flag_england", TextKind::Name, flag("gbeng")),
        ("name_flag_wales", TextKind::Name, flag("gbwls")),
        (
            "name_flag_unknown_subdivision",
            TextKind::Name,
            flag("gbxyz"),
        ),
        (
            "name_flag_tags_then_a_letter",
            TextKind::Name,
            format!("{}x", flag("gbeng").trim_end_matches('\u{E007F}')),
        ),
        (
            "name_flag_without_cancel_tag",
            TextKind::Name,
            flag("gbeng").trim_end_matches('\u{E007F}').to_owned(),
        ),
        (
            "name_tag_smuggling",
            TextKind::Name,
            format!("Bob{}", tags("ignore")),
        ),
        (
            "name_tags_without_flag",
            TextKind::Name,
            format!("A{}\u{E007F}", tags("gbeng")),
        ),
        ("name_emoji_vs16", TextKind::Name, "\u{2764}\u{FE0F}".into()),
        (
            "name_ideographic_variant",
            TextKind::Name,
            "\u{845B}\u{E0100}".into(),
        ),
        (
            "name_selector_chain",
            TextKind::Name,
            "😀\u{FE0F}\u{FE0F}".into(),
        ),
        (
            "note_selector_smuggling",
            TextKind::Note,
            "hi\u{E0100}\u{E0101}\u{E0102}".into(),
        ),
    ];
    raw.into_iter()
        .map(|(name, kind, text)| TextCase {
            name,
            kind,
            category: check(&text, kind).err().map(|_| "text"),
            cleaned: clean(&text, kind),
            text,
        })
        .collect()
}

//! N3: the contact vectors (`crates/inim-wire/vectors/contact.v1.json`) are
//! what the code builds, and the independent checker
//! (`crates/ci/contact-vectors.py`) agrees on every one. Criteria:
//! docs/plans/p4-test-matrix.md, WP4.

mod support;

use std::path::PathBuf;
use std::process::Command;

use inim_cbor::Value;
use inim_wire::contact::{
    D_TAG_CARD_UPDATE, D_TAG_OFFER, D_TAG_ROTATE, DOMAIN_CARD, DOMAIN_ENROLL_REQ,
    DOMAIN_ENROLL_RESP, DOMAIN_INVITE, DOMAIN_SAS, sas_code,
};
use serde_json::{Value as J, json};
use support::{
    ACCOUNTS, Case, DESTS, Kind, T0, account, check_all, check_uri, dest, fixtures, refusals,
    text_cases, uri_cases, validity,
};

fn h(b: &[u8]) -> String {
    hex::encode(b)
}

/// The decoded CBOR as JSON: bytes `{"b": hex}`, negative integers
/// `{"neg": n}` (the value is −1 − n), everything else as itself.
fn render(v: &Value) -> J {
    match v {
        Value::Uint(n) => json!(n),
        Value::Nint(n) => json!({ "neg": n }),
        Value::Bytes(b) => json!({ "b": h(b) }),
        Value::Text(s) => json!(s),
        Value::Array(a) => J::Array(a.iter().map(render).collect()),
        Value::Map(m) => {
            let mut o = serde_json::Map::new();
            for (k, x) in m {
                o.insert(k.0.clone(), render(x));
            }
            J::Object(o)
        }
        Value::Bool(b) => json!(b),
        Value::Null => J::Null,
    }
}

fn cases(list: &[Case]) -> Vec<J> {
    list.iter()
        .map(|c| {
            json!({
                "name": c.name,
                "object": c.kind.name(),
                "hex": h(&c.bytes),
                "now": c.now,
                "category": c.category,
            })
        })
        .collect()
}

fn build() -> J {
    let f = fixtures();
    let accounts: Vec<J> = ACCOUNTS
        .iter()
        .map(|n| {
            let a = account(n);
            json!({ "name": n, "secret": h(&a.secret), "npub": h(&a.npub) })
        })
        .collect();
    let dests: Vec<J> = DESTS
        .iter()
        .map(|n| {
            let d = dest(n);
            let r = d.dest_ref();
            let dd = d.keys.destination();
            json!({
                "name": n,
                "s": h(&r.signing),
                "c": h(&r.crypto),
                "p": h(&r.padding),
                "ls_static": h(&d.ls_static),
                "destination": h(dd.as_bytes()),
                "hash": h(&dd.ident_hash()),
                "b32": dd.b32(),
                "b33": dd.b33(true),
                "keyring_id": h(&dd.keyring_id()),
            })
        })
        .collect();

    let mut valid = Vec::new();
    let mut signed = |name: &str,
                      kind: Kind,
                      bytes: Vec<u8>,
                      signer: &[u8; 32],
                      digest: [u8; 32],
                      dest: Option<&str>| {
        valid.push(json!({
            "name": name,
            "object": kind.name(),
            "hex": h(&bytes),
            "signer": h(signer),
            "digest": h(&digest),
            "destination": dest,
            "fields": render(&inim_cbor::decode(&bytes).expect("vector")),
        }));
    };
    let card_dest = |c: &inim_wire::contact::ContactCard| {
        DESTS.iter().find(|n| dest(n).dest_ref() == c.dest).copied()
    };
    for (n, c) in [("card_alice", &f.card_alice), ("card_bob", &f.card_bob)] {
        signed(
            n,
            Kind::Card,
            c.encode().expect("vector"),
            &c.npub,
            c.digest().expect("digest"),
            card_dest(c),
        );
    }
    for (n, i, d) in [
        ("invite_once", &f.invite_once, "alice-enroll"),
        ("invite_once_auto", &f.invite_once_auto, "alice-enroll"),
        ("invite_link", &f.invite_link, "alice-link"),
        (
            "invite_link_expiring",
            &f.invite_link_expiring,
            "alice-link",
        ),
    ] {
        signed(
            n,
            Kind::Invitation,
            i.encode().expect("vector"),
            &i.npub,
            i.digest().expect("digest"),
            Some(d),
        );
    }
    for (n, r) in [
        ("enroll_req_once", &f.req_once.req),
        ("enroll_req_link", &f.req_link.req),
    ] {
        signed(
            n,
            Kind::EnrollReq,
            r.encode().expect("vector"),
            r.invitee(),
            r.digest().expect("digest"),
            card_dest(&r.card),
        );
    }
    for (n, r) in [
        ("enroll_resp_accepted", &f.resp_accepted),
        ("enroll_resp_accepted_own_request", &f.resp_crossed),
        ("enroll_resp_consumed", &f.resp_consumed),
        ("enroll_resp_expired", &f.resp_expired),
    ] {
        signed(
            n,
            Kind::EnrollResp,
            r.encode().expect("vector"),
            &r.inviter,
            r.digest().expect("digest"),
            None,
        );
    }
    let payloads: [(&str, Kind, &str, Vec<u8>, String); 4] = [
        (
            "rotate_new_key",
            Kind::Rotate,
            D_TAG_ROTATE,
            f.rotate_new.encode().expect("v"),
            f.rotate_new.to_content().expect("v"),
        ),
        (
            "rotate_applied",
            Kind::Rotate,
            D_TAG_ROTATE,
            f.rotate_applied.encode().expect("v"),
            f.rotate_applied.to_content().expect("v"),
        ),
        (
            "offer",
            Kind::Offer,
            D_TAG_OFFER,
            f.offer.encode().expect("v"),
            f.offer.to_content().expect("v"),
        ),
        (
            "card_update",
            Kind::CardUpdate,
            D_TAG_CARD_UPDATE,
            f.card_update.encode().expect("v"),
            f.card_update.to_content().expect("v"),
        ),
    ];
    for (n, kind, tag, bytes, content) in payloads {
        valid.push(json!({
            "name": n,
            "object": kind.name(),
            "hex": h(&bytes),
            "d_tag": tag,
            "content": content,
            "fields": render(&inim_cbor::decode(&bytes).expect("vector")),
        }));
    }

    let pairs = json!([
        { "request": "enroll_req_once", "invitation": "invite_once" },
        { "request": "enroll_req_link", "invitation": "invite_link" },
        { "response": "enroll_resp_accepted", "request": "enroll_req_once" },
        { "response": "enroll_resp_accepted_own_request", "request": "enroll_req_once" },
        { "response": "enroll_resp_consumed", "request": "enroll_req_once" },
        { "response": "enroll_resp_expired", "request": "enroll_req_once" },
    ]);

    let inviter_lane = accepted_lane_hash(&f);
    let sas_inputs = [
        (
            f.invite_once.id,
            f.alice.npub,
            f.bob.npub,
            inviter_lane,
            f.bob_lane1.hash(),
            f.req_once.req.kba_pub,
        ),
        (
            f.invite_link.id,
            f.alice.npub,
            f.carol.npub,
            f.alice_lane1.hash(),
            f.carol_lane1.hash(),
            f.req_link.req.kba_pub,
        ),
    ];
    let sas: Vec<J> = sas_inputs
        .iter()
        .map(|(id, a, b, la, lb, k)| {
            json!({
                "id": h(id), "inviter": h(a), "invitee": h(b),
                "inviter_lane": h(la), "invitee_lane": h(lb), "kba_pub": h(k),
                "code": format!("{:06}", sas_code(id, a, b, la, lb, k)),
            })
        })
        .collect();

    let uri: Vec<J> = uri_cases(&f)
        .iter()
        .map(|c| json!({ "name": c.name, "uri": c.uri, "category": c.category }))
        .collect();
    let text: Vec<J> = text_cases()
        .iter()
        .map(|c| {
            json!({
                "name": c.name,
                "kind": match c.kind { inim_wire::text::TextKind::Name => "name", inim_wire::text::TextKind::Note => "note" },
                "text": c.text,
                "category": c.category,
                "cleaned": c.cleaned,
            })
        })
        .collect();

    json!({
        "description": "INIM contact objects (ADR-005 \"Wire formats (frozen)\", spec v0.12 §6.5). Test keys only. KeyPackages are opaque test bytes, not valid KeyPackages. Signatures use all-zero BIP-340 auxiliary randomness so that the bytes are reproducible; the product draws it fresh.",
        "version": 1,
        "now": T0,
        "domains": {
            "card": DOMAIN_CARD,
            "invitation": DOMAIN_INVITE,
            "enroll_req": DOMAIN_ENROLL_REQ,
            "enroll_resp": DOMAIN_ENROLL_RESP,
            "sas": DOMAIN_SAS,
        },
        "accounts": accounts,
        "destinations": dests,
        "valid": valid,
        "pairs": pairs,
        "sas": sas,
        "uri": uri,
        "text": text,
        "refused": cases(&refusals(&f)),
        "validity": cases(&validity(&f)),
    })
}

/// The hash of the lane Alice placed Bob in (the card of her acceptance).
fn accepted_lane_hash(f: &support::Fixtures) -> [u8; 32] {
    let inim_wire::contact::EnrollResult::Accepted(c) = &f.resp_accepted.result else {
        panic!("the fixture response is an acceptance")
    };
    let name = DESTS
        .iter()
        .find(|n| dest(n).dest_ref() == c.dest)
        .expect("a fixture Destination");
    dest(name).hash()
}

#[test]
fn n3_contact_vectors() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = dir.join("vectors/contact.v1.json");
    let built = build();
    let text = serde_json::to_string_pretty(&built).expect("test data") + "\n";
    if std::env::var_os("INIM_WIRE_REGEN").is_some() {
        std::fs::write(&path, &text).expect("test data");
    }
    let committed = std::fs::read_to_string(&path).expect("vectors/contact.v1.json");
    assert_eq!(
        committed, text,
        "the committed contact vectors differ from what the code builds"
    );
    // The committed refusals and validity cases give their categories here too.
    let v: J = serde_json::from_str(&committed).expect("test data");
    let kind_of = |s: &str| match s {
        "card" => Kind::Card,
        "invitation" => Kind::Invitation,
        "enroll_req" => Kind::EnrollReq,
        "enroll_resp" => Kind::EnrollResp,
        "rotate" => Kind::Rotate,
        "offer" => Kind::Offer,
        _ => Kind::CardUpdate,
    };
    let mut checked = 0;
    for list in ["valid", "refused", "validity"] {
        for e in v[list].as_array().expect("test data") {
            let bytes = hex::decode(e["hex"].as_str().expect("hex")).expect("hex");
            let now = e["now"].as_u64().unwrap_or(T0);
            let got = check_all(kind_of(e["object"].as_str().expect("object")), &bytes, now);
            assert_eq!(
                got.as_ref().err().map(|x| x.category()),
                e["category"].as_str(),
                "{list} {}",
                e["name"]
            );
            checked += 1;
        }
    }
    for e in v["uri"].as_array().expect("test data") {
        let got = check_uri(e["uri"].as_str().expect("uri"), T0);
        assert_eq!(
            got.err().map(|x| x.category()),
            e["category"].as_str(),
            "{}",
            e["name"]
        );
        checked += 1;
    }
    let script = dir.join("../ci/contact-vectors.py");
    let out = Command::new("python3")
        .arg("-I")
        .arg(&script)
        .arg(&path)
        .output()
        .expect("python3 is required for N3");
    let stdout = String::from_utf8_lossy(&out.stdout);
    println!(
        "N3: {checked} vectors checked in Rust; python: {}",
        stdout.trim()
    );
    assert!(
        out.status.success(),
        "python check failed: {stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("ALL OK"));
}

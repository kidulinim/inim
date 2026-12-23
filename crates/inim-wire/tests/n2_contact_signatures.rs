//! N2: the signatures of the contact objects — BIP-340 by the object's npub
//! over SHA-256(domain ‖ CBOR without `sig`). Criteria:
//! docs/plans/p4-test-matrix.md, WP4.

mod support;

use inim_wire::contact::{
    ContactCard, ContactError, DOMAIN_CARD, DOMAIN_ENROLL_REQ, DOMAIN_ENROLL_RESP, DOMAIN_INVITE,
    EnrollReq, EnrollResult, Invitation,
};
use sha2::{Digest, Sha256};
use support::{AUX, account, check_all, dec, enc, fixtures, refusals, with};

fn digest(domain: &str, bytes: &[u8]) -> [u8; 32] {
    let unsigned = with(&dec(bytes), "sig", None);
    let mut h = Sha256::new();
    h.update(domain.as_bytes());
    h.update(enc(&unsigned));
    h.finalize().into()
}

#[test]
fn n2_contact_signatures() {
    let f = fixtures();
    // Every signed fixture verifies, and its digest is the rule's.
    let card = f.card_bob.encode().expect("card");
    f.card_bob.verify().expect("card verifies");
    assert_eq!(
        f.card_bob.digest().expect("digest"),
        digest(DOMAIN_CARD, &card)
    );
    let inv = f.invite_once.encode().expect("invitation");
    for i in [
        &f.invite_once,
        &f.invite_once_auto,
        &f.invite_link,
        &f.invite_link_expiring,
    ] {
        i.verify().expect("invitation verifies");
    }
    assert_eq!(
        f.invite_once.digest().expect("digest"),
        digest(DOMAIN_INVITE, &inv)
    );
    let req = f.req_once.req.encode().expect("request");
    f.req_once.req.verify().expect("request verifies");
    f.req_link.req.verify().expect("request verifies");
    assert_eq!(
        f.req_once.req.digest().expect("digest"),
        digest(DOMAIN_ENROLL_REQ, &req)
    );
    let resp = f.resp_accepted.encode().expect("response");
    for r in [
        &f.resp_accepted,
        &f.resp_crossed,
        &f.resp_consumed,
        &f.resp_expired,
    ] {
        r.verify().expect("response verifies");
    }
    assert_eq!(
        f.resp_accepted.digest().expect("digest"),
        digest(DOMAIN_ENROLL_RESP, &resp)
    );
    f.offer.verify().expect("offer card verifies");
    f.card_update.verify().expect("update card verifies");

    // The signer of a request is its card's npub, of a response its `n`.
    assert_eq!(f.req_once.req.invitee(), &f.bob.npub);
    let EnrollResult::Accepted(c) = &f.resp_accepted.result else {
        panic!("accepted")
    };
    assert_eq!(c.npub, f.alice.npub);

    // Signing with another key than the object's npub is refused.
    let mallory = account("mallory");
    let mut c = f.card_bob.clone();
    assert!(matches!(
        c.sign(&mallory.secret, &AUX),
        Err(ContactError::Shape(_))
    ));

    // A flipped bit anywhere: whatever still decodes no longer verifies.
    let mut decodable = 0;
    for (name, bytes) in [("card", &card), ("invitation", &inv), ("request", &req)] {
        for i in 0..bytes.len() {
            for bit in 0..8 {
                let mut b = bytes.clone();
                b[i] ^= 1 << bit;
                let verified = match name {
                    "card" => ContactCard::decode(&b).map(|c| c.verify()),
                    "invitation" => Invitation::decode(&b).map(|x| x.verify()),
                    _ => EnrollReq::decode(&b).map(|x| x.verify()),
                };
                if let Ok(v) = verified {
                    decodable += 1;
                    assert_eq!(v, Err(ContactError::Signature), "{name} byte {i} bit {bit}");
                }
            }
        }
    }
    assert!(decodable > 1_000, "flips that still decode: {decodable}");

    // The signature refusals of the battery.
    let mut n = 0;
    for c in refusals(&f) {
        if c.category != Some("signature") {
            continue;
        }
        let got = check_all(c.kind, &c.bytes, c.now);
        assert_eq!(got, Err(ContactError::Signature), "{}", c.name);
        n += 1;
    }
    assert!(n >= 15, "signature refusals: {n}");
    println!(
        "N2: digests by rule, {decodable} decodable bit flips refused, {n} signature refusals"
    );
}

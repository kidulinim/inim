//! N5: the contact decoders and the URI parser never panic and never accept
//! a non-canonical input. Criteria: docs/plans/p4-test-matrix.md, WP4.

mod support;

use inim_wire::contact::{
    CardUpdate, ContactCard, EnrollReq, EnrollResp, Invitation, Offer, Rotate, b64url_encode,
};
use support::fixtures;

fn xorshift(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

/// Decodes `b` as every kind; an accepted input must re-encode to itself.
fn every_decoder(b: &[u8]) -> usize {
    let mut ok = 0;
    if let Ok(x) = ContactCard::decode(b) {
        assert_eq!(x.encode().expect("re-encode"), b);
        ok += 1;
    }
    if let Ok(x) = Invitation::decode(b) {
        assert_eq!(x.encode().expect("re-encode"), b);
        ok += 1;
    }
    if let Ok(x) = EnrollReq::decode(b) {
        assert_eq!(x.encode().expect("re-encode"), b);
        ok += 1;
    }
    if let Ok(x) = EnrollResp::decode(b) {
        assert_eq!(x.encode().expect("re-encode"), b);
        ok += 1;
    }
    if let Ok(x) = Rotate::decode(b) {
        assert_eq!(x.encode().expect("re-encode"), b);
        ok += 1;
    }
    if let Ok(x) = Offer::decode(b) {
        assert_eq!(x.encode().expect("re-encode"), b);
        ok += 1;
    }
    if let Ok(x) = CardUpdate::decode(b) {
        assert_eq!(x.encode().expect("re-encode"), b);
        ok += 1;
    }
    ok
}

#[test]
fn n5_contact_fuzz() {
    let f = fixtures();
    let corpus: Vec<Vec<u8>> = vec![
        f.card_alice.encode().expect("test data"),
        f.card_bob.encode().expect("test data"),
        f.invite_once.encode().expect("test data"),
        f.invite_link.encode().expect("test data"),
        f.req_once.req.encode().expect("test data"),
        f.resp_accepted.encode().expect("test data"),
        f.resp_crossed.encode().expect("test data"),
        f.resp_consumed.encode().expect("test data"),
        f.rotate_new.encode().expect("test data"),
        f.offer.encode().expect("test data"),
        f.card_update.encode().expect("test data"),
    ];
    let mut seed = 0x1e10_0f0a_5eed_0405u64;
    let mut accepted = 0usize;
    for round in 0..200_000u32 {
        let input: Vec<u8> = if round % 4 == 0 {
            let len = (xorshift(&mut seed) % 96) as usize;
            (0..len).map(|_| xorshift(&mut seed) as u8).collect()
        } else {
            let mut b = corpus[(xorshift(&mut seed) as usize) % corpus.len()].clone();
            let edits = 1 + xorshift(&mut seed) % 4;
            for _ in 0..edits {
                match xorshift(&mut seed) % 4 {
                    0 if !b.is_empty() => {
                        let i = (xorshift(&mut seed) as usize) % b.len();
                        b[i] = xorshift(&mut seed) as u8;
                    }
                    1 if !b.is_empty() => {
                        let i = (xorshift(&mut seed) as usize) % b.len();
                        b[i] ^= 1 << (xorshift(&mut seed) % 8);
                    }
                    2 => {
                        let i = (xorshift(&mut seed) as usize) % (b.len() + 1);
                        b.insert(i, xorshift(&mut seed) as u8);
                    }
                    _ if !b.is_empty() => {
                        let cut = (xorshift(&mut seed) as usize) % b.len();
                        b.truncate(cut);
                    }
                    _ => {}
                }
            }
            b
        };
        accepted += every_decoder(&input);
        if round % 16 == 0 {
            let uri = format!("inim://i/{}", b64url_encode(&input));
            if let Ok(i) = Invitation::from_uri(&uri) {
                assert_eq!(i.to_uri().expect("re-encode"), uri);
            }
        }
    }
    println!("N5: 200000 inputs, {accepted} accepted (each re-encoded to itself), no panic");
}

//! Shared by the vector and live tests: the checks of one vector set made by
//! `vectors/gen-els-vectors.sh` from i2pd's own code (`cxx/els-check.cpp`).
#![allow(dead_code)]

use std::collections::BTreeMap;

use inim_els::layers::{self, SEAL_RANDOM_BYTES};
use inim_els::{Error, Random, blind, expires_for};
use inim_i2cp::LocalKeys;
use inim_i2cp::keys::x25519_public;
use inim_i2cp::ls2::{FLAG_PUBLISHED_ENCRYPTED, leaseset2};
use inim_i2cp::msg::Lease;

pub fn vectors(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(k, v)| (k.to_owned(), v.trim().to_owned()))
        .collect()
}

pub fn hexv(v: &BTreeMap<String, String>, k: &str) -> Vec<u8> {
    hex::decode(&v[k]).unwrap_or_else(|_| panic!("hex {k}"))
}

pub fn key32(s: &str) -> [u8; 32] {
    hex::decode(s).expect("hex").try_into().expect("32 bytes")
}

/// Replays recorded random bytes.
pub struct Replay(pub Vec<u8>, pub usize);

impl Random for Replay {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), Error> {
        let end = self.1 + out.len();
        let src = self.0.get(self.1..end).ok_or(Error::Rng)?;
        out.copy_from_slice(src);
        self.1 = end;
        Ok(())
    }
}

/// Every check of one vector set.
pub fn check(text: &str) {
    let v = vectors(text);
    let keys = LocalKeys::from_i2pd_keys(&hexv(&v, "keys_file")).expect("keys file");
    let a_pub = keys.destination().signing_key();
    let mut days = 0;
    for (k, _) in v
        .iter()
        .filter(|(k, _)| k.starts_with("blind_") && k.ends_with("_blinded_pub"))
    {
        let date: [u8; 8] = k.as_bytes()[6..14].try_into().expect("date");
        let p = |s: &str| format!("blind_{}_{s}", &k[6..14]);
        let (a1, pub1) = blind::blinded_private(&keys.signing_scalar_bytes(), &a_pub, &date);
        assert_eq!(
            pub1.to_vec(),
            hexv(&v, &p("blinded_pub")),
            "blinded key {k}"
        );
        assert_eq!(
            a1.to_bytes().to_vec(),
            hexv(&v, &p("blinded_priv")),
            "blinded secret {k}"
        );
        assert_eq!(
            blind::blinded_public(&a_pub, &date).expect("point"),
            pub1,
            "public blinding {k}"
        );
        assert_eq!(
            blind::subcredential(&a_pub, &pub1).to_vec(),
            hexv(&v, &p("subcredential")),
            "subcredential {k}"
        );
        assert_eq!(
            blind::store_hash(&pub1).to_vec(),
            hexv(&v, &p("store_hash")),
            "store hash {k}"
        );
        assert_eq!(
            keys.destination().b33(true),
            format!("{}.b32.i2p", v[&p("b33")]),
            "b33 {k}"
        );
        days += 1;
    }
    assert_eq!(days, 3, "three blinding days");
    let ls_priv = key32(&v["ls_priv"]);
    let clients: Vec<[u8; 32]> = v["client_privs"].split(',').map(key32).collect();
    for case in ["a", "b"] {
        let f = |s: &str| format!("{case}_{s}");
        let published: u32 = v[&f("published")].parse().expect("published");
        let leases: Vec<Lease> = hexv(&v, &f("leases"))
            .chunks(44)
            .map(|c| Lease::parse(c).expect("lease"))
            .collect();
        let expires = expires_for(published, &leases).expect("expires");
        assert_eq!(
            expires.to_string(),
            v[&f("expires")],
            "C-3 expires, case {case}"
        );
        let inner = leaseset2(
            &keys,
            &x25519_public(&ls_priv),
            &leases,
            published,
            expires,
            FLAG_PUBLISHED_ENCRYPTED,
        );
        assert_eq!(inner, hexv(&v, &f("inner")), "inner LeaseSet2, case {case}");
        let entries: Vec<[u8; 32]> = v[&f("entries")].split(',').map(key32).collect();
        let mut rng = Replay(hexv(&v, &f("rand")), 0);
        let sealed =
            layers::seal(&keys, published, expires, &inner, &entries, &mut rng).expect("seal");
        assert_eq!(rng.1, SEAL_RANDOM_BYTES, "random bytes drawn, case {case}");
        assert_eq!(
            v[&f("rand_used")],
            SEAL_RANDOM_BYTES.to_string(),
            "random bytes i2pd drew, case {case}"
        );
        assert_eq!(
            hex::encode(&sealed.leaseset),
            v[&f("els")],
            "Encrypted LeaseSet2 byte-equal to i2pd's, case {case}"
        );
        assert_eq!(
            sealed.leaseset.len(),
            inim_els::LEASESET_LEN + 1,
            "one bucket, case {case}"
        );
        assert_eq!(
            sealed.store_hash.to_vec(),
            hexv(&v, &f("store_hash")),
            "store hash, case {case}"
        );
        for c in clients.iter().chain(std::iter::once(&ls_priv)) {
            let o = layers::open(&sealed.leaseset, &a_pub, c).expect("an authorised key opens it");
            assert_eq!(o.inner, inner);
        }
        assert_eq!(
            layers::open(&sealed.leaseset, &a_pub, &[0x42; 32]),
            Err(Error::NotAuthorised)
        );
    }
}

/// A record as anybody can make one who knows the slot's seed: signed with
/// the key of `day`, whatever `published` says, with these flags; ten
/// minutes long.
pub fn record_of_day(
    seed: &[u8; 32],
    day: u32,
    published: u32,
    flags: u16,
    payload: &[u8],
) -> Vec<u8> {
    use chacha20::cipher::{KeyIvInit, StreamCipher, StreamCipherSeek};
    let keys = LocalKeys::from_parts(seed, &[1; 32], &[2; 32]);
    let a_pub = keys.destination().signing_key();
    let date = blind::utc_date(day * 86_400);
    let (a1, pub1) = blind::blinded_private(&keys.signing_scalar_bytes(), &a_pub, &date);
    let salt = [3u8; 32];
    let mut ikm = blind::subcredential(&a_pub, &pub1).to_vec();
    ikm.extend_from_slice(&published.to_be_bytes());
    let mut k = [0u8; 44];
    hkdf::Hkdf::<sha2::Sha256>::new(Some(&salt), &ikm)
        .expand(b"ELS2_L1K", &mut k)
        .expect("hkdf");
    let mut body = payload.to_vec();
    let mut c = chacha20::ChaCha20::new_from_slices(&k[..32], &k[32..]).expect("key");
    c.seek(64u32);
    c.apply_keystream(&mut body);
    let mut r = vec![5, 0, 11];
    r.extend_from_slice(&pub1);
    r.extend_from_slice(&published.to_be_bytes());
    r.extend_from_slice(&600u16.to_be_bytes());
    r.extend_from_slice(&flags.to_be_bytes());
    r.extend_from_slice(&((32 + body.len()) as u16).to_be_bytes());
    r.extend_from_slice(&salt);
    r.extend_from_slice(&body);
    let sig = inim_els::reddsa::sign(&a1, &pub1, &r, &[4; 80]);
    r.extend_from_slice(&sig);
    r.remove(0);
    r
}

//! Shared by the vector and stand tests: the checks of one keyhelper vector
//! set (`vectors/gen-keyhelper-vectors.sh`).
#![allow(dead_code)]

use std::collections::BTreeMap;

use inim_i2cp::base::{b33_decode, b64_decode, b64_encode};
use inim_i2cp::keys::{LocalKeys, x25519_public};
use inim_i2cp::ls2::create_leaseset2_body;
use inim_i2cp::mapping;
use inim_i2cp::msg::{Lease, session_config};

pub fn vectors(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(k, v)| (k.to_owned(), v.trim().to_owned()))
        .collect()
}

pub fn hexv(v: &BTreeMap<String, String>, k: &str) -> Vec<u8> {
    hex::decode(&v[k]).expect("hex")
}

/// Every check of one vector set.
pub fn check(text: &str) {
    let v = vectors(text);
    let keys = LocalKeys::from_i2pd_keys(&hexv(&v, "keys_file")).expect("i2pd keys file loads");
    let d = keys.destination();
    assert_eq!(
        d.b32(),
        format!("{}.b32.i2p", v["ident_b32"]),
        "identity hash"
    );
    assert_eq!(b64_encode(d.as_bytes()), v["ident_b64"], "identity bytes");
    assert_eq!(
        &keys.to_i2pd_keys()[..],
        &hexv(&v, "keys_file")[..],
        "keys file written back"
    );
    let mut sk = [0u8; 32];
    sk.copy_from_slice(&b64_decode(&v["x25519_priv_b64"]).expect("b64"));
    assert_eq!(
        b64_encode(&x25519_public(&sk)),
        v["x25519_pub_b64"],
        "X25519 public key"
    );
    assert_eq!(d.b33(true), format!("{}.b32.i2p", v["b33"]), "b33 address");
    let b = b33_decode(&v["b33"]).expect("b33");
    assert_eq!(
        (b.flags, b.sig_type, b.blinded_sig_type, b.key),
        (4, 7, 11, d.signing_key())
    );
    assert_eq!(
        b64_encode(&d.keyring_id()),
        v["keyring_id_b64"],
        "key-ring id"
    );
    let opts = mapping::from_pairs(
        v["session_opts"]
            .split(';')
            .filter_map(|kv| kv.split_once('=')),
    );
    // the keyhelper writes the date as 0; Ed25519 signatures are deterministic
    assert_eq!(
        session_config(&keys, &opts, 0).expect("cfg"),
        hexv(&v, "session_config"),
        "SessionConfig"
    );
    assert_eq!(
        keys.sign(&hexv(&v, "sign_msg")).to_vec(),
        hexv(&v, "sign_sig"),
        "signature"
    );
    let want = hexv(&v, "ls2_body");
    let published = u32::from_be_bytes([want[392], want[393], want[394], want[395]]);
    let leases: Vec<Lease> = hexv(&v, "ls_leases")
        .chunks(44)
        .map(|c| Lease::parse(c).expect("lease"))
        .collect();
    let mut lp = [0u8; 32];
    lp.copy_from_slice(&hexv(&v, "ls_priv"));
    assert_eq!(
        &create_leaseset2_body(&keys, &lp, &leases, published).expect("ls2")[..],
        &want[..],
        "CreateLeaseSet2 body"
    );
}

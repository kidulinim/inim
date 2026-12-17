//! RedDSA over Ed25519 (signature type 11), as i2pd's `Ed25519::SignRedDSA`:
//! `r = SHA-512(T ‖ A' ‖ M) mod l` with 80 random bytes `T`, `R = r·B`,
//! `S = r + SHA-512(R ‖ A' ‖ M)·a' mod l`. A RedDSA signature verifies as an
//! Ed25519 signature under `A'`.

use curve25519_dalek::edwards::EdwardsPoint;
use curve25519_dalek::scalar::Scalar;
use sha2::{Digest, Sha512};
use zeroize::Zeroize;

/// Signs `msg` with the blinded secret `a1` (public key `pub1`) and the 80
/// random bytes `t`.
pub fn sign(a1: &Scalar, pub1: &[u8; 32], msg: &[u8], t: &[u8; 80]) -> [u8; 64] {
    let mut d = Sha512::new();
    d.update(t);
    d.update(pub1);
    d.update(msg);
    let mut wide: [u8; 64] = d.finalize().into();
    let r = Scalar::from_bytes_mod_order_wide(&wide);
    wide.zeroize();
    let big_r = EdwardsPoint::mul_base(&r).compress().to_bytes();
    let mut d = Sha512::new();
    d.update(big_r);
    d.update(pub1);
    d.update(msg);
    let hh: [u8; 64] = d.finalize().into();
    let s = r + Scalar::from_bytes_mod_order_wide(&hh) * a1;
    let mut sig = [0u8; 64];
    sig[..32].copy_from_slice(&big_r);
    sig[32..].copy_from_slice(&s.to_bytes());
    sig
}

/// Verifies a RedDSA (or Ed25519) signature under `pub1`.
pub fn verify(pub1: &[u8; 32], msg: &[u8], sig: &[u8; 64]) -> bool {
    let Ok(vk) = ed25519_dalek::VerifyingKey::from_bytes(pub1) else {
        return false;
    };
    vk.verify_strict(msg, &ed25519_dalek::Signature::from_bytes(sig))
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_verify_and_nonce_matters() {
        let a1 = Scalar::from_bytes_mod_order([5; 32]);
        let p1 = EdwardsPoint::mul_base(&a1).compress().to_bytes();
        let s1 = sign(&a1, &p1, b"m", &[1; 80]);
        assert!(verify(&p1, b"m", &s1));
        assert!(!verify(&p1, b"n", &s1));
        let s2 = sign(&a1, &p1, b"m", &[2; 80]);
        assert_ne!(s1, s2);
        assert!(verify(&p1, b"m", &s2));
        assert_eq!(
            s1,
            sign(&a1, &p1, b"m", &[1; 80]),
            "deterministic for a given T"
        );
    }
}

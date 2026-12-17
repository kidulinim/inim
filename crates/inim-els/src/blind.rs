//! Daily key blinding of an Encrypted LeaseSet (I2P "Encrypted LeaseSet"
//! specification; i2pd `Blinding.cpp`): signature type 7 (Ed25519) blinded
//! to type 11 (RedDSA) for one UTC day.
//!
//! - `credential = SHA-256("credential" ‖ A ‖ stA ‖ stA')`
//! - `subcredential = SHA-256("subcredential" ‖ credential ‖ A')`
//! - `seed = HKDF(SHA-256("I2PGenerateAlpha" ‖ A ‖ stA ‖ stA'), "YYYYMMDD", "i2pblinding1", 64)`,
//!   `alpha = seed (little-endian) mod l`
//! - `a' = a + alpha mod l` (a: the clamped Ed25519 secret scalar), `A' = a'·B = A + alpha·B`
//! - store hash `= SHA-256(stA' ‖ A')`

use curve25519_dalek::edwards::{CompressedEdwardsY, EdwardsPoint};
use curve25519_dalek::scalar::Scalar;
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use zeroize::Zeroize;

use crate::Error;

/// Signature type of the Destination (Ed25519) and of its blinded key (RedDSA).
pub const ST_A: [u8; 2] = [0, 7];
pub const ST_A_BLINDED: [u8; 2] = [0, 11];

/// The UTC date of `secs` as `YYYYMMDD` (the blinding day of a LeaseSet
/// published then).
pub fn utc_date(secs: u32) -> [u8; 8] {
    // days to civil date (Howard Hinnant's algorithm), proleptic Gregorian
    let z = i64::from(secs / 86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let s = format!("{y:04}{m:02}{d:02}");
    let mut out = [0u8; 8];
    out.copy_from_slice(s.as_bytes());
    out
}

/// The next 00:00:00 UTC after `secs`.
pub fn next_midnight(secs: u32) -> u64 {
    (u64::from(secs) / 86_400 + 1) * 86_400
}

fn h(prefix: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut d = Sha256::new();
    d.update(prefix);
    for p in parts {
        d.update(p);
    }
    d.finalize().into()
}

/// The blinding factor `alpha` of Destination key `a_pub` for `date`.
pub fn alpha(a_pub: &[u8; 32], date: &[u8; 8]) -> Scalar {
    let salt = h(b"I2PGenerateAlpha", &[a_pub, &ST_A, &ST_A_BLINDED]);
    let mut seed = [0u8; 64];
    // a 64-byte output is far below HKDF-SHA256's limit (8160 bytes)
    let _ = Hkdf::<Sha256>::new(Some(&salt), date).expand(b"i2pblinding1", &mut seed);
    let a = Scalar::from_bytes_mod_order_wide(&seed);
    seed.zeroize();
    a
}

/// `A' = A + alpha·B`: the blinded key of any Destination for `date` (what a
/// client computes from a b33 address).
pub fn blinded_public(a_pub: &[u8; 32], date: &[u8; 8]) -> Result<[u8; 32], Error> {
    let a = CompressedEdwardsY(*a_pub)
        .decompress()
        .ok_or(Error::BadKey(
            "Destination signing key is not a curve point",
        ))?;
    Ok((a + EdwardsPoint::mul_base(&alpha(a_pub, date)))
        .compress()
        .to_bytes())
}

/// The blinded signing key of our own Destination for `date`:
/// `(a', A')` from the clamped secret scalar `a` (see
/// [`inim_i2cp::LocalKeys::signing_scalar_bytes`]) and the public key `A`.
pub fn blinded_private(
    a_scalar_bytes: &[u8; 32],
    a_pub: &[u8; 32],
    date: &[u8; 8],
) -> (Scalar, [u8; 32]) {
    let a = Scalar::from_bytes_mod_order(*a_scalar_bytes);
    let a1 = a + alpha(a_pub, date);
    let pub1 = EdwardsPoint::mul_base(&a1).compress().to_bytes();
    (a1, pub1)
}

/// `subcredential = H("subcredential", H("credential", A ‖ stA ‖ stA') ‖ A')`.
pub fn subcredential(a_pub: &[u8; 32], blinded: &[u8; 32]) -> [u8; 32] {
    let credential = h(b"credential", &[a_pub, &ST_A, &ST_A_BLINDED]);
    h(b"subcredential", &[&credential, blinded])
}

/// The network database key of the day's LeaseSet: `SHA-256(stA' ‖ A')`.
pub fn store_hash(blinded: &[u8; 32]) -> [u8; 32] {
    h(&ST_A_BLINDED, &[blinded])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(&utc_date(0), b"19700101");
        assert_eq!(&utc_date(951_782_400), b"20000229"); // leap day of a century leap year
        assert_eq!(&utc_date(1_893_455_999), b"20291231");
        assert_eq!(&utc_date(1_893_456_000), b"20300101");
        assert_eq!(&utc_date(4_107_542_400), b"21000301"); // 2100 is not a leap year
        assert_eq!(next_midnight(1_893_455_999), 1_893_456_000);
        assert_eq!(next_midnight(1_893_456_000), 1_893_542_400);
    }

    #[test]
    fn private_and_public_blinding_agree() {
        let k = inim_i2cp::LocalKeys::from_parts(&[9; 32], &[8; 32], &[7; 32]);
        let a_pub = k.destination().signing_key();
        for d in [b"20261218", b"20300101"] {
            let (_, p1) = blinded_private(&k.signing_scalar_bytes(), &a_pub, d);
            assert_eq!(p1, blinded_public(&a_pub, d).expect("point"));
        }
        let (_, x) = blinded_private(&k.signing_scalar_bytes(), &a_pub, b"20261218");
        let (_, y) = blinded_private(&k.signing_scalar_bytes(), &a_pub, b"20261219");
        assert_ne!(x, y, "a new key every day");
    }
}

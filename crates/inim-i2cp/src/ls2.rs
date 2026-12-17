//! The plain LeaseSet2 (store type 3) a session hands the router when it
//! does not publish its LeaseSet (`i2cp.dontPublishLeaseSet=true`, flag
//! "unpublished"): the leases the router offered, one X25519 key. The
//! router uses it locally and bundles it with the session's messages (E-4).
//! Same bytes as the stand's `e1-keyhelper build-ls2`.

use zeroize::Zeroizing;

use crate::Error;
use crate::keys::{CRYPTO_TYPE_X25519, LocalKeys, x25519_public};
use crate::msg::{Lease, store_type};

/// Flag "unpublished" of a LeaseSet2 header.
pub const FLAG_UNPUBLISHED: u16 = 0x0002;
/// Flag "published encrypted" (the inner LeaseSet2 of an Encrypted LeaseSet).
pub const FLAG_PUBLISHED_ENCRYPTED: u16 = 0x0004;
/// Most leases in a standard LeaseSet2 (`MAX_NUM_LEASES`).
pub const MAX_LEASES: usize = 16;
/// Shortest `expires` written (seconds after `published`).
pub const MIN_EXPIRES: u32 = 600;

/// The body of CreateLeaseSet2 (after the session id): store type 3, the
/// signed LeaseSet2, and the X25519 private key the router decrypts with.
/// `published` is seconds since the epoch; at most [`MAX_LEASES`] leases
/// are used. Secret: holds the private key.
pub fn create_leaseset2_body(
    keys: &LocalKeys,
    ls_private: &[u8; 32],
    leases: &[Lease],
    published: u32,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let leases = &leases[..leases.len().min(MAX_LEASES)];
    let mut expires = MIN_EXPIRES;
    for l in leases {
        let end = l.end_ms / 1000;
        if end > u64::from(published) && end - u64::from(published) > u64::from(expires) {
            expires = (end - u64::from(published)).min(65_535) as u32;
        }
    }
    let signed = leaseset2(
        keys,
        &x25519_public(ls_private),
        leases,
        published,
        expires as u16,
        FLAG_UNPUBLISHED,
    );
    let mut out = Zeroizing::new(signed);
    out.push(1); // private keys
    out.extend_from_slice(&CRYPTO_TYPE_X25519.to_be_bytes());
    out.extend_from_slice(&32u16.to_be_bytes());
    out.extend_from_slice(ls_private);
    Ok(out)
}

/// A signed standard LeaseSet2 with its store type byte (3): the Destination,
/// `published`, `expires`, `flags`, no properties, one ECIES-X25519 key,
/// the leases (at most 16 are written; the caller chooses), the signature
/// over store type ‖ body.
pub fn leaseset2(
    keys: &LocalKeys,
    ls_public: &[u8; 32],
    leases: &[Lease],
    published: u32,
    expires: u16,
    flags: u16,
) -> Vec<u8> {
    let leases = &leases[..leases.len().min(MAX_LEASES)];
    let mut out = Vec::with_capacity(1 + 391 + 16 + 32 + 1 + leases.len() * 40 + 64);
    out.push(store_type::STANDARD_LEASESET2);
    out.extend_from_slice(keys.destination().as_bytes());
    out.extend_from_slice(&published.to_be_bytes());
    out.extend_from_slice(&expires.to_be_bytes());
    out.extend_from_slice(&flags.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // properties
    out.push(1); // key sections
    out.extend_from_slice(&CRYPTO_TYPE_X25519.to_be_bytes());
    out.extend_from_slice(&32u16.to_be_bytes());
    out.extend_from_slice(ls_public);
    out.push(leases.len() as u8);
    for l in leases {
        out.extend_from_slice(&l.gateway);
        out.extend_from_slice(&l.tunnel_id.to_be_bytes());
        out.extend_from_slice(&((l.end_ms / 1000) as u32).to_be_bytes());
    }
    let sig = keys.sign(&out);
    out.extend_from_slice(&sig);
    out
}

/// Seconds since the epoch, for `published`.
pub fn now_secs() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_and_signature() {
        let k = LocalKeys::from_parts(&[1; 32], &[2; 32], &[3; 32]);
        let lease = Lease {
            gateway: [9; 32],
            tunnel_id: 0x0A0B_0C0D,
            end_ms: 1_800_000_900_999,
        };
        let b = create_leaseset2_body(&k, &[5; 32], &[lease], 1_800_000_000).expect("ls2");
        assert_eq!(b[0], 3);
        let h = 1 + 391;
        assert_eq!(&b[h..h + 4], &1_800_000_000u32.to_be_bytes());
        assert_eq!(&b[h + 4..h + 6], &900u16.to_be_bytes()); // end - published > 600
        assert_eq!(&b[h + 6..h + 8], &[0, 2]);
        assert_eq!(&b[h + 8..h + 15], &[0, 0, 1, 0, 4, 0, 32]);
        assert_eq!(&b[h + 15..h + 47], &x25519_public(&[5; 32]));
        assert_eq!(b[h + 47], 1);
        let lz = h + 48;
        assert_eq!(&b[lz + 32..lz + 36], &[0x0A, 0x0B, 0x0C, 0x0D]);
        assert_eq!(&b[lz + 36..lz + 40], &1_800_000_900u32.to_be_bytes());
        let sig_at = lz + 40;
        let mut sig = [0u8; 64];
        sig.copy_from_slice(&b[sig_at..sig_at + 64]);
        assert!(k.destination().verify(&b[..sig_at], &sig));
        assert_eq!(
            &b[sig_at + 64..],
            &[&[1u8, 0, 4, 0, 32][..], &[5u8; 32][..]].concat()[..]
        );
    }

    #[test]
    fn short_leases_keep_minimum_and_cap_at_16() {
        let k = LocalKeys::from_parts(&[1; 32], &[2; 32], &[3; 32]);
        let lease = Lease {
            gateway: [9; 32],
            tunnel_id: 1,
            end_ms: 1_800_000_010_000,
        };
        let b = create_leaseset2_body(&k, &[5; 32], &[lease; 20], 1_800_000_000).expect("ls2");
        assert_eq!(&b[1 + 391 + 4..1 + 391 + 6], &600u16.to_be_bytes());
        assert_eq!(b[1 + 391 + 47], 16);
    }
}

//! The key pair a side makes for one contact (`inim.stream.key.v1`, spec
//! §7.11 "Keys"). The public half goes to the contact inside MLS; it is the
//! only thing by which the two know each other in a stream connection.

use std::fmt;
use std::sync::Arc;

use aws_lc_rs::hmac;
use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use hkdf::Hkdf;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::sign::CertifiedKey;
use sha2::Sha256;
use zeroize::Zeroizing;

/// `PrivateKeyInfo` of an Ed25519 key up to its 32 bytes (RFC 8410 §7).
const PKCS8: [u8; 16] = [
    0x30, 0x2e, 2, 1, 0, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 4, 0x22, 4, 0x20,
];
/// `SubjectPublicKeyInfo` of an Ed25519 key up to its 32 bytes (RFC 8410 §4).
const SPKI: [u8; 12] = [0x30, 0x2a, 0x30, 5, 6, 3, 0x2b, 0x65, 0x70, 3, 0x21, 0];
/// Under this label the key of the stateless resets comes from the seed.
const RESET_LABEL: &[u8] = b"INIM/stream/reset/v1";

/// The public half of a contact's stream key.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublicKey(pub [u8; 32]);

impl PublicKey {
    /// As TLS shows a raw public key (RFC 7250).
    pub(crate) fn spki(&self) -> Vec<u8> {
        [&SPKI[..], &self.0[..]].concat()
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({:02x}{:02x}…)", self.0[0], self.0[1])
    }
}

/// This side's Ed25519 key for one contact, from its 32 bytes.
#[derive(Clone)]
pub struct StreamKey {
    seed: Zeroizing<[u8; 32]>,
    public: PublicKey,
}

impl fmt::Debug for StreamKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "StreamKey({:?})", self.public)
    }
}

/// The library refused a key. It takes any 32 bytes, so this is a fault of
/// the build and not of the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the crypto library refused a key")]
pub struct KeyRefused;

impl StreamKey {
    /// The key whose secret half is `seed` (32 random bytes, kept in INIM's
    /// database).
    pub fn from_seed(seed: [u8; 32]) -> Result<StreamKey, KeyRefused> {
        let seed = Zeroizing::new(seed);
        let pair = Ed25519KeyPair::from_seed_unchecked(&seed[..]).map_err(|_| KeyRefused)?;
        let public = pair.public_key().as_ref().try_into();
        Ok(StreamKey {
            seed,
            public: PublicKey(public.map_err(|_| KeyRefused)?),
        })
    }

    #[must_use]
    pub fn public(&self) -> PublicKey {
        self.public
    }

    /// For TLS: signs, and shows the bare public key in place of a
    /// certificate.
    pub(crate) fn certified(&self) -> Result<Arc<CertifiedKey>, KeyRefused> {
        let der = Zeroizing::new([&PKCS8[..], &self.seed[..]].concat());
        let der = PrivatePkcs8KeyDer::from(&der[..]);
        let signs =
            rustls::crypto::aws_lc_rs::sign::any_eddsa_type(&der).map_err(|_| KeyRefused)?;
        let shown = CertificateDer::from(self.public.spki());
        Ok(Arc::new(CertifiedKey::new(vec![shown], signs)))
    }

    /// The key of the stateless resets. It has to be the same after a
    /// restart: only so a node that has started anew can tell the contact that
    /// it does not know a connection any more.
    pub(crate) fn reset_key(&self) -> Arc<hmac::Key> {
        let mut okm = Zeroizing::new([0u8; 32]);
        Hkdf::<Sha256>::new(None, &self.seed[..])
            .expand(RESET_LABEL, &mut okm[..])
            .expect("32 bytes are a length HKDF gives");
        Arc::new(hmac::Key::new(hmac::HMAC_SHA256, &okm[..]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8032 §7.1, test 1.
    #[test]
    fn the_public_half_is_that_of_ed25519() {
        let seed = [
            0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec,
            0x2c, 0xc4, 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19, 0x70, 0x3b, 0xac, 0x03,
            0x1c, 0xae, 0x7f, 0x60,
        ];
        let k = StreamKey::from_seed(seed).expect("key");
        assert_eq!(k.public().0[..4], [0xd7, 0x5a, 0x98, 0x01]);
        assert_eq!(k.public().0[28..], [0xf7, 0x07, 0x51, 0x1a]);
        let shown = k.certified().expect("for TLS");
        assert_eq!(shown.cert[0].as_ref(), k.public().spki());
        assert_eq!(k.public().spki().len(), 44);
    }

    #[test]
    fn nothing_secret_is_printed() {
        let k = StreamKey::from_seed([7; 32]).expect("key");
        let p = k.public().0;
        let want = format!("StreamKey(PublicKey({:02x}{:02x}…))", p[0], p[1]);
        assert_eq!(format!("{k:?}"), want);
    }

    #[test]
    fn the_reset_key_belongs_to_the_seed() {
        let tag = |n: u8| {
            let k = StreamKey::from_seed([n; 32]).expect("key").reset_key();
            hmac::sign(&k, b"a connection id").as_ref().to_vec()
        };
        assert_eq!(tag(1), tag(1), "the same after a restart");
        assert_ne!(tag(1), tag(2));
    }
}

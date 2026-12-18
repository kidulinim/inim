//! The Destination of an INIM profile and its keys.
//!
//! Every INIM Destination is the same shape (spec §7.2): signing key Ed25519
//! (sig type 7), crypto key ECIES-X25519 (type 4), a KEY certificate, 391
//! bytes. The layout and padding follow i2pd's `IdentityEx` constructor: the
//! X25519 public key, then seven copies of one random 32-byte block (224
//! bytes); three more copies (96 bytes) before the right-aligned Ed25519 key.

use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::Error;
use crate::base;

/// Signature type Ed25519 (EdDSA_SHA512_Ed25519).
pub const SIG_TYPE_ED25519: u16 = 7;
/// Signature type RedDSA (the blinded key of an Encrypted LeaseSet).
pub const SIG_TYPE_REDDSA: u16 = 11;
/// Crypto type ECIES-X25519-AEAD-Ratchet.
pub const CRYPTO_TYPE_X25519: u16 = 4;
/// Length of an INIM Destination.
pub const DEST_LEN: usize = 391;
/// Length of an Ed25519 signature.
pub const SIG_LEN: usize = 64;
/// Length of an i2pd keys file of an INIM Destination (identity, X25519
/// private key, Ed25519 seed; `PrivateKeys::ToBuffer`).
pub const KEYS_FILE_LEN: usize = DEST_LEN + 32 + 32;

const CERT_KEY: u8 = 5;
const SIGNING_KEY_AT: usize = 256 + 96;

/// A Destination (KeysAndCert) of the INIM shape.
#[derive(Clone, PartialEq, Eq)]
pub struct Destination(Box<[u8; DEST_LEN]>);

impl std::fmt::Debug for Destination {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Destination({})", self.b32())
    }
}

impl Destination {
    /// Parses a Destination at the start of `buf` (more bytes may follow).
    /// Any other shape than INIM's is `Unsupported`: INIM talks to INIM
    /// Destinations only.
    pub fn parse(buf: &[u8]) -> Result<Self, Error> {
        if buf.len() < 387 {
            return Err(Error::Malformed("destination too short"));
        }
        let cert_type = buf[384];
        let cert_len = u16::from_be_bytes([buf[385], buf[386]]) as usize;
        if buf.len() < 387 + cert_len {
            return Err(Error::Malformed("destination certificate truncated"));
        }
        if cert_type != CERT_KEY || cert_len != 4 {
            return Err(Error::Unsupported(
                "destination is not a KEY certificate of 4 bytes",
            ));
        }
        let sig = u16::from_be_bytes([buf[387], buf[388]]);
        let crypto = u16::from_be_bytes([buf[389], buf[390]]);
        if sig != SIG_TYPE_ED25519 || crypto != CRYPTO_TYPE_X25519 {
            return Err(Error::Unsupported("destination is not Ed25519 / X25519"));
        }
        let mut d = Box::new([0u8; DEST_LEN]);
        d.copy_from_slice(&buf[..DEST_LEN]);
        Ok(Destination(d))
    }

    pub fn as_bytes(&self) -> &[u8; DEST_LEN] {
        &self.0
    }

    /// The identity hash: SHA-256 of the 391 bytes.
    pub fn ident_hash(&self) -> [u8; 32] {
        Sha256::digest(&self.0[..]).into()
    }

    /// The Destination of these public parts in the INIM shape (the compact
    /// form of ADR-005: Ed25519 public key, identity X25519 public key,
    /// padding block; `RemoteRef` of ADR-025). The same 391 bytes as
    /// [`LocalKeys::from_parts`] builds from the secrets.
    pub fn from_parts(signing: &[u8; 32], crypto: &[u8; 32], padding: &[u8; 32]) -> Self {
        let mut d = Box::new([0u8; DEST_LEN]);
        d[..32].copy_from_slice(crypto);
        for i in 1..8 {
            d[32 * i..32 * (i + 1)].copy_from_slice(padding);
        }
        for i in 0..3 {
            d[256 + 32 * i..256 + 32 * (i + 1)].copy_from_slice(padding);
        }
        d[SIGNING_KEY_AT..SIGNING_KEY_AT + 32].copy_from_slice(signing);
        d[384] = CERT_KEY;
        d[385..387].copy_from_slice(&4u16.to_be_bytes());
        d[387..389].copy_from_slice(&SIG_TYPE_ED25519.to_be_bytes());
        d[389..391].copy_from_slice(&CRYPTO_TYPE_X25519.to_be_bytes());
        Destination(d)
    }

    /// The compact form (signing key, identity X25519 key, padding block)
    /// when this Destination has the INIM shape — one 32-byte padding block
    /// repeated 7 + 3 times — else `None` (such a Destination cannot be put
    /// in a card; ADR-005).
    pub fn compact(&self) -> Option<([u8; 32], [u8; 32], [u8; 32])> {
        let mut p = [0u8; 32];
        p.copy_from_slice(&self.0[32..64]);
        let blocks = (1..8)
            .map(|i| &self.0[32 * i..32 * (i + 1)])
            .chain((0..3).map(|i| &self.0[256 + 32 * i..256 + 32 * (i + 1)]));
        for b in blocks {
            if b != p {
                return None;
            }
        }
        Some((self.signing_key(), self.crypto_key(), p))
    }

    /// The Ed25519 public key.
    pub fn signing_key(&self) -> [u8; 32] {
        let mut k = [0u8; 32];
        k.copy_from_slice(&self.0[SIGNING_KEY_AT..SIGNING_KEY_AT + 32]);
        k
    }

    /// The X25519 key of the identity (i2pd uses the LeaseSet's key, §ls2).
    pub fn crypto_key(&self) -> [u8; 32] {
        let mut k = [0u8; 32];
        k.copy_from_slice(&self.0[..32]);
        k
    }

    /// The F-1 key-ring id of this Destination: `SHA256(sig type ‖ signing
    /// key)` (`BlindedPublicKey::GetIdentHash`, the `blinded` argument of
    /// `keyring.set`).
    pub fn keyring_id(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(SIG_TYPE_ED25519.to_be_bytes());
        h.update(self.signing_key());
        h.finalize().into()
    }

    /// `<base32>.b32.i2p` of the identity hash.
    pub fn b32(&self) -> String {
        base::b32_address(&self.ident_hash())
    }

    /// The b33 address (`<56 chars>.b32.i2p`) of this Destination's
    /// Encrypted LeaseSet: sig type 7, blinded sig type 11, with the
    /// client-authorisation flag when `client_auth`.
    pub fn b33(&self, client_auth: bool) -> String {
        let flags = if client_auth {
            base::B33_CLIENT_AUTH
        } else {
            0
        };
        format!(
            "{}.b32.i2p",
            base::b33_encode(
                flags,
                SIG_TYPE_ED25519 as u8,
                SIG_TYPE_REDDSA as u8,
                &self.signing_key()
            )
        )
    }

    /// Verifies an Ed25519 signature of this Destination (strict: no
    /// small-order keys, canonical S).
    pub fn verify(&self, msg: &[u8], sig: &[u8; SIG_LEN]) -> bool {
        let Ok(vk) = VerifyingKey::from_bytes(&self.signing_key()) else {
            return false;
        };
        vk.verify_strict(msg, &ed25519_dalek::Signature::from_bytes(sig))
            .is_ok()
    }
}

/// A Destination with its private keys.
pub struct LocalKeys {
    dest: Destination,
    signing: SigningKey,
    crypto: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for LocalKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LocalKeys({})", self.dest.b32())
    }
}

fn random32() -> Result<Zeroizing<[u8; 32]>, Error> {
    let mut b = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut b[..]).map_err(|_| Error::Rng)?;
    Ok(b)
}

/// The X25519 public key of a private key (clamped as X25519 does).
pub fn x25519_public(private: &[u8; 32]) -> [u8; 32] {
    let s = x25519_dalek::StaticSecret::from(*private);
    x25519_dalek::PublicKey::from(&s).to_bytes()
}

/// A fresh X25519 private key (a LeaseSet key, a client-auth key).
pub fn x25519_generate() -> Result<Zeroizing<[u8; 32]>, Error> {
    random32()
}

impl LocalKeys {
    /// A new Destination from the system's randomness.
    pub fn generate() -> Result<Self, Error> {
        let seed = random32()?;
        let crypto = random32()?;
        let padding = random32()?;
        Ok(Self::from_parts(&seed, &crypto, &padding))
    }

    /// The Destination of these secrets: Ed25519 seed, X25519 private key and
    /// the padding block (deterministic; for vectors and for reloading).
    pub fn from_parts(seed: &[u8; 32], crypto: &[u8; 32], padding: &[u8; 32]) -> Self {
        let signing = SigningKey::from_bytes(seed);
        let dest = Destination::from_parts(
            &signing.verifying_key().to_bytes(),
            &x25519_public(crypto),
            padding,
        );
        LocalKeys {
            dest,
            signing,
            crypto: Zeroizing::new(*crypto),
        }
    }

    pub fn destination(&self) -> &Destination {
        &self.dest
    }

    /// Ed25519 signature by this Destination.
    pub fn sign(&self, msg: &[u8]) -> [u8; SIG_LEN] {
        self.signing.sign(msg).to_bytes()
    }

    /// The clamped Ed25519 secret scalar `a` (the first half of SHA-512 of the
    /// seed, as i2pd's `Ed25519::ExpandPrivateKey`): the input of the daily
    /// key blinding of the Encrypted LeaseSet (`inim-els`). Secret.
    pub fn signing_scalar_bytes(&self) -> Zeroizing<[u8; 32]> {
        let mut a = Zeroizing::new(self.signing.to_scalar_bytes());
        a[0] &= 0xf8;
        a[31] &= 0x3f;
        a[31] |= 0x40;
        a
    }

    /// The i2pd keys file (`PrivateKeys::ToBuffer`): identity, X25519 private
    /// key, Ed25519 seed. Secret: the caller stores it with mode 0600.
    pub fn to_i2pd_keys(&self) -> Zeroizing<Vec<u8>> {
        let mut v = Zeroizing::new(Vec::with_capacity(KEYS_FILE_LEN));
        v.extend_from_slice(self.dest.as_bytes());
        v.extend_from_slice(&self.crypto[..]);
        v.extend_from_slice(self.signing.as_bytes());
        v
    }

    /// Reads an i2pd keys file of the INIM shape; the public keys in the
    /// identity must belong to the private keys.
    pub fn from_i2pd_keys(buf: &[u8]) -> Result<Self, Error> {
        if buf.len() != KEYS_FILE_LEN {
            return Err(Error::Unsupported(
                "keys file is not 455 bytes (offline keys or another shape)",
            ));
        }
        let dest = Destination::parse(buf)?;
        let mut crypto = Zeroizing::new([0u8; 32]);
        crypto.copy_from_slice(&buf[DEST_LEN..DEST_LEN + 32]);
        let mut seed = Zeroizing::new([0u8; 32]);
        seed.copy_from_slice(&buf[DEST_LEN + 32..]);
        let signing = SigningKey::from_bytes(&seed);
        seed.zeroize();
        if signing.verifying_key().to_bytes() != dest.signing_key() {
            return Err(Error::Malformed(
                "keys file: signing key does not match the identity",
            ));
        }
        if x25519_public(&crypto) != dest.crypto_key() {
            return Err(Error::Malformed(
                "keys file: crypto key does not match the identity",
            ));
        }
        Ok(LocalKeys {
            dest,
            signing,
            crypto,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ADR-025 `RemoteRef`: the Destination rebuilt from its public parts
    /// is byte for byte the one `LocalKeys` builds from the secrets, and its
    /// compact form gives the parts back; a Destination whose padding is not
    /// one repeated block has no compact form.
    #[test]
    fn destination_from_public_parts() {
        for _ in 0..256 {
            let k = LocalKeys::generate().expect("rng");
            let d = k.destination();
            let (s, c, p) = d.compact().expect("INIM shape");
            assert_eq!(s, d.signing_key());
            assert_eq!(c, d.crypto_key());
            let r = Destination::from_parts(&s, &c, &p);
            assert_eq!(r.as_bytes(), d.as_bytes());
            assert_eq!(r.ident_hash(), d.ident_hash());
        }
        let k = LocalKeys::from_parts(&[1; 32], &[2; 32], &[3; 32]);
        for at in [32usize, 255, 256, 351] {
            let mut b = *k.destination().as_bytes();
            b[at] ^= 1;
            let other = Destination::parse(&b).expect("parse");
            assert!(other.compact().is_none(), "padding byte {at} changed");
        }
    }

    fn fixed() -> LocalKeys {
        LocalKeys::from_parts(&[1u8; 32], &[2u8; 32], &[3u8; 32])
    }

    #[test]
    fn layout() {
        let k = fixed();
        let d = k.destination().as_bytes();
        assert_eq!(&d[..32], &x25519_public(&[2u8; 32]));
        assert!(d[32..256].iter().all(|&b| b == 3));
        assert!(d[256..352].iter().all(|&b| b == 3));
        assert_eq!(&d[384..], &[5, 0, 4, 0, 7, 0, 4]);
        assert_eq!(Destination::parse(d).expect("parse"), *k.destination());
    }

    #[test]
    fn keys_file_round_trip_and_mismatch() {
        let k = fixed();
        let f = k.to_i2pd_keys();
        assert_eq!(f.len(), KEYS_FILE_LEN);
        let k2 = LocalKeys::from_i2pd_keys(&f).expect("reload");
        assert_eq!(k2.destination(), k.destination());
        assert_eq!(k2.sign(b"x"), k.sign(b"x"));
        let mut bad = f.to_vec();
        bad[DEST_LEN] ^= 0x08; // a bit X25519 clamping keeps
        assert!(LocalKeys::from_i2pd_keys(&bad).is_err());
        let mut bad = f.to_vec();
        bad[KEYS_FILE_LEN - 1] ^= 1;
        assert!(LocalKeys::from_i2pd_keys(&bad).is_err());
        assert!(LocalKeys::from_i2pd_keys(&f[..KEYS_FILE_LEN - 1]).is_err());
    }

    #[test]
    fn sign_verify() {
        let k = fixed();
        let s = k.sign(b"payload");
        assert!(k.destination().verify(b"payload", &s));
        assert!(!k.destination().verify(b"payloaD", &s));
    }

    #[test]
    fn other_shapes_refused() {
        let k = fixed();
        let mut d = k.destination().as_bytes().to_vec();
        d[388] = 11;
        assert!(matches!(Destination::parse(&d), Err(Error::Unsupported(_))));
        let mut d = k.destination().as_bytes().to_vec();
        d[384] = 0;
        assert!(matches!(Destination::parse(&d), Err(Error::Unsupported(_))));
        assert!(Destination::parse(&k.destination().as_bytes()[..390]).is_err());
    }

    #[test]
    fn debug_shows_address_only() {
        let k = fixed();
        let s = format!("{k:?}");
        assert!(s.contains(".b32.i2p") && !s.contains("[1, 1"));
    }
}

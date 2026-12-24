//! The two encryption layers and the DH client authorisation of an Encrypted
//! LeaseSet2 (I2P "Encrypted LeaseSet" specification; i2pd
//! `LocalEncryptedLeaseSet2`, `LeaseSet2::ReadFromBufferEncrypted`).
//!
//! ```text
//! [05] [00 0B] [A' 32] [published 4] [expires 2] [flags 2 = 0] [len 2]
//!      [outerSalt 32] ChaCha20(L1K){ [01] [epk 32] [n 2] n×[clientID 8][clientCookie 32]
//!                                    [innerSalt 32] ChaCha20(L2K){ [03] inner LS2 } }
//!      [RedDSA signature 64 over everything before it, store type included]
//! ```
//! `outerInput = subcredential ‖ published`;
//! `L1K = HKDF(outerSalt, outerInput, "ELS2_L1K", 44)`;
//! per client `okm = HKDF(epk, DH(esk, cpk) ‖ cpk ‖ outerInput, "ELS2_XCA", 52)`,
//! `clientID = okm[44..52]`, `clientCookie = ChaCha20(okm[0..32], okm[32..44], authCookie)`;
//! `L2K = HKDF(innerSalt, authCookie ‖ outerInput, "ELS2_L2K", 44)`.
//! ChaCha20 is RFC 7539 with the block counter starting at 1 (i2pd).

use chacha20::ChaCha20;
use chacha20::cipher::{KeyIvInit, StreamCipher, StreamCipherSeek};
use curve25519_dalek::scalar::Scalar;
use hkdf::Hkdf;
use inim_i2cp::LocalKeys;
use inim_i2cp::keys::x25519_public;
use sha2::Sha256;
use zeroize::{Zeroize, Zeroizing};

use crate::{Error, Random, blind, reddsa};

pub const STORE_TYPE_ENCRYPTED: u8 = 5;
pub const STORE_TYPE_STANDARD: u8 = 3;
/// Layer-1 flags: client authorisation, scheme 0 (DH).
pub const FLAGS_DH: u8 = 0x01;
/// One client entry: clientID 8 ‖ clientCookie 32.
pub const ENTRY_LEN: usize = 40;
/// Random bytes one sealing draws, in this order: outer salt 32, auth cookie
/// 32, ephemeral X25519 key 32, inner salt 32, RedDSA nonce seed 80 (the
/// order of i2pd's builder, so a recorded stream reproduces its bytes).
pub const SEAL_RANDOM_BYTES: usize = 208;
const HEADER: usize = 1 + 2 + 32 + 4 + 2 + 2 + 2;

fn hkdf<const N: usize>(salt: &[u8], ikm: &[u8], info: &[u8]) -> Zeroizing<[u8; N]> {
    let mut okm = Zeroizing::new([0u8; N]);
    // N ≤ 64, far below HKDF-SHA256's limit
    let _ = Hkdf::<Sha256>::new(Some(salt), ikm).expand(info, &mut okm[..]);
    okm
}

/// ChaCha20 with key `k[0..32]`, nonce `k[32..44]`, counter 1, in place.
fn chacha(k: &[u8], buf: &mut [u8]) {
    let key: [u8; 32] = k[..32].try_into().unwrap_or([0; 32]);
    let nonce: [u8; 12] = k[32..44].try_into().unwrap_or([0; 12]);
    let mut c = ChaCha20::new(&key.into(), &nonce.into());
    c.seek(64u32);
    c.apply_keystream(buf);
}

/// X25519 as i2pd does it, refusing what it refuses: a peer key with the
/// top bit set, and an all-zero shared secret (OpenSSL).
fn dh(esk: &[u8; 32], peer: &[u8; 32]) -> Result<Zeroizing<[u8; 32]>, Error> {
    if peer[31] & 0x80 != 0 {
        return Err(Error::BadKey(
            "X25519 key with the top bit set (i2pd refuses it)",
        ));
    }
    let s = x25519_dalek::StaticSecret::from(*esk);
    let shared = Zeroizing::new(
        s.diffie_hellman(&x25519_dalek::PublicKey::from(*peer))
            .to_bytes(),
    );
    if shared.iter().all(|&b| b == 0) {
        return Err(Error::BadKey("X25519 key of small order"));
    }
    Ok(shared)
}

fn client_okm(
    epk: &[u8; 32],
    shared: &[u8; 32],
    cpk: &[u8; 32],
    outer_input: &[u8; 36],
) -> Zeroizing<[u8; 52]> {
    let mut auth_input = Zeroizing::new([0u8; 100]);
    auth_input[..32].copy_from_slice(shared);
    auth_input[32..64].copy_from_slice(cpk);
    auth_input[64..].copy_from_slice(outer_input);
    hkdf::<52>(epk, &auth_input[..], b"ELS2_XCA")
}

/// `subcredential ‖ published`: what every key of an Encrypted LeaseSet2 is
/// derived from.
fn outer_input(sub: &[u8; 32], published: u32) -> [u8; 36] {
    let mut v = [0u8; 36];
    v[..32].copy_from_slice(sub);
    v[32..].copy_from_slice(&published.to_be_bytes());
    v
}

/// The outer layer and the signature: `plain` encrypted with `L1K`, the
/// header before it, all signed with the blinded key (`a1`, `pub1`). Draws
/// the 80 random bytes of the signature.
#[allow(clippy::too_many_arguments)]
pub(crate) fn close(
    a1: &Scalar,
    pub1: &[u8; 32],
    sub: &[u8; 32],
    published: u32,
    expires: u16,
    outer_salt: &[u8; 32],
    mut plain: Vec<u8>,
    rng: &mut dyn Random,
) -> Result<Vec<u8>, Error> {
    let l1k = hkdf::<44>(outer_salt, &outer_input(sub, published), b"ELS2_L1K");
    chacha(&l1k[..], &mut plain);
    let len_outer = u16::try_from(32 + plain.len()).map_err(|_| Error::TooLarge)?;
    let mut ls = Vec::with_capacity(HEADER + 32 + plain.len() + 64);
    ls.push(STORE_TYPE_ENCRYPTED);
    ls.extend_from_slice(&blind::ST_A_BLINDED);
    ls.extend_from_slice(pub1);
    ls.extend_from_slice(&published.to_be_bytes());
    ls.extend_from_slice(&expires.to_be_bytes());
    ls.extend_from_slice(&0u16.to_be_bytes());
    ls.extend_from_slice(&len_outer.to_be_bytes());
    ls.extend_from_slice(outer_salt);
    ls.extend_from_slice(&plain);
    let mut t = Zeroizing::new([0u8; 80]);
    rng.fill(&mut t[..])?;
    let sig = reddsa::sign(a1, pub1, &ls, &t);
    ls.extend_from_slice(&sig);
    Ok(ls)
}

/// The parts of an Encrypted LeaseSet2 (store type first) that are not
/// encrypted, the lengths checked; neither its key nor its signature.
pub(crate) struct Outer<'a> {
    pub(crate) blinded: [u8; 32],
    pub(crate) published: u32,
    pub(crate) expires: u16,
    /// Everything the signature covers.
    signed: &'a [u8],
    signature: [u8; 64],
}

impl<'a> Outer<'a> {
    pub(crate) fn parse(leaseset: &'a [u8]) -> Result<Outer<'a>, Error> {
        let m = Error::Malformed;
        if leaseset.len() < HEADER + 32 + 64
            || leaseset[0] != STORE_TYPE_ENCRYPTED
            || leaseset[1..3] != blind::ST_A_BLINDED
        {
            return Err(m("not an Encrypted LeaseSet2 with a RedDSA key"));
        }
        let blinded = leaseset[3..35].try_into().map_err(|_| m("blinded key"))?;
        let published =
            u32::from_be_bytes([leaseset[35], leaseset[36], leaseset[37], leaseset[38]]);
        let expires = u16::from_be_bytes([leaseset[39], leaseset[40]]);
        if leaseset[41..43] != [0, 0] {
            return Err(Error::Unsupported("outer flags (offline keys)"));
        }
        let len_outer = u16::from_be_bytes([leaseset[43], leaseset[44]]) as usize;
        if len_outer < 32 || HEADER + len_outer + 64 != leaseset.len() {
            return Err(m("outer ciphertext length"));
        }
        let (signed, signature) = leaseset.split_at(HEADER + len_outer);
        Ok(Outer {
            blinded,
            published,
            expires,
            signed,
            signature: signature.try_into().map_err(|_| m("signature"))?,
        })
    }

    /// Checks the signature and takes the outer layer off.
    pub(crate) fn open(&self, sub: &[u8; 32]) -> Result<Zeroizing<Vec<u8>>, Error> {
        if !reddsa::verify(&self.blinded, self.signed, &self.signature) {
            return Err(Error::Malformed("outer signature"));
        }
        let (salt, body) = self.signed[HEADER..].split_at(32);
        let mut plain = Zeroizing::new(body.to_vec());
        let l1k = hkdf::<44>(salt, &outer_input(sub, self.published), b"ELS2_L1K");
        chacha(&l1k[..], &mut plain);
        Ok(plain)
    }
}

/// A sealed Encrypted LeaseSet2.
#[derive(Debug, Clone)]
pub struct Sealed {
    /// Store type 5 ‖ the LeaseSet.
    pub leaseset: Vec<u8>,
    /// The day's network database key.
    pub store_hash: [u8; 32],
    /// The day's blinded public key.
    pub blinded: [u8; 32],
}

/// Seals `inner` (store type 3 ‖ signed LeaseSet2) for the client keys in
/// `entries`, in that order, under the blinded key of `published`'s UTC day.
pub fn seal(
    keys: &LocalKeys,
    published: u32,
    expires: u16,
    inner: &[u8],
    entries: &[[u8; 32]],
    rng: &mut dyn Random,
) -> Result<Sealed, Error> {
    let n = u16::try_from(entries.len()).map_err(|_| Error::TooManyClients { max: 82 })?;
    let date = blind::utc_date(published);
    let a_pub = keys.destination().signing_key();
    let (a1, pub1) = blind::blinded_private(&keys.signing_scalar_bytes(), &a_pub, &date);
    let sub = blind::subcredential(&a_pub, &pub1);
    let outer_input = outer_input(&sub, published);

    let mut outer_salt = [0u8; 32];
    rng.fill(&mut outer_salt)?;
    let mut cookie = Zeroizing::new([0u8; 32]);
    rng.fill(&mut cookie[..])?;
    let mut esk = Zeroizing::new([0u8; 32]);
    rng.fill(&mut esk[..])?;
    let epk = x25519_public(&esk);

    let mut plain = Vec::with_capacity(1 + 34 + entries.len() * ENTRY_LEN + 32 + inner.len());
    plain.push(FLAGS_DH);
    plain.extend_from_slice(&epk);
    plain.extend_from_slice(&n.to_be_bytes());
    for cpk in entries {
        let shared = dh(&esk, cpk)?;
        let okm = client_okm(&epk, &shared, cpk, &outer_input);
        plain.extend_from_slice(&okm[44..52]);
        let mut c = *cookie;
        chacha(&okm[..44], &mut c);
        plain.extend_from_slice(&c);
    }
    let mut inner_salt = [0u8; 32];
    rng.fill(&mut inner_salt)?;
    plain.extend_from_slice(&inner_salt);
    let mut inner_input = Zeroizing::new([0u8; 68]);
    inner_input[..32].copy_from_slice(&cookie[..]);
    inner_input[32..].copy_from_slice(&outer_input);
    let l2k = hkdf::<44>(&inner_salt, &inner_input[..], b"ELS2_L2K");
    let at = plain.len();
    plain.extend_from_slice(inner);
    chacha(&l2k[..], &mut plain[at..]);
    let ls = close(
        &a1,
        &pub1,
        &sub,
        published,
        expires,
        &outer_salt,
        plain,
        rng,
    )?;
    Ok(Sealed {
        leaseset: ls,
        store_hash: blind::store_hash(&pub1),
        blinded: pub1,
    })
}

/// What a client reads from an Encrypted LeaseSet2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub published: u32,
    pub expires: u16,
    /// Number of client entries (real ones and dummies alike).
    pub entries: usize,
    /// Store type ‖ inner LeaseSet2.
    pub inner: Vec<u8>,
}

/// Opens an Encrypted LeaseSet2 (store type 5 first) of the Destination
/// whose signing key is `a_pub`, as the client holding `client_private`:
/// checks the blinded key for the day of `published`, the signature, the
/// DH scheme, finds this client's entry and decrypts both layers. The inner
/// LeaseSet2 is returned as bytes, not verified (the router does that).
pub fn open(leaseset: &[u8], a_pub: &[u8; 32], client_private: &[u8; 32]) -> Result<Opened, Error> {
    let m = Error::Malformed;
    let outer = Outer::parse(leaseset)?;
    let (published, expires, pub1) = (outer.published, outer.expires, outer.blinded);
    if blind::blinded_public(a_pub, &blind::utc_date(published))? != pub1 {
        return Err(m(
            "blinded key is not this Destination's for the day of 'published'",
        ));
    }
    let sub = blind::subcredential(a_pub, &pub1);
    let plain = outer.open(&sub)?;
    if plain.len() < 1 + 32 {
        return Err(m("outer ciphertext length"));
    }
    let outer_input = outer_input(&sub, published);
    if plain[0] != FLAGS_DH {
        return Err(Error::Unsupported(
            "layer-1 flags other than DH client authorisation",
        ));
    }
    if plain.len() < 1 + 34 {
        return Err(m("client authorisation data"));
    }
    let epk: [u8; 32] = plain[1..33].try_into().map_err(|_| m("epk"))?;
    let n = u16::from_be_bytes([plain[33], plain[34]]) as usize;
    let entries_end = 35 + n * ENTRY_LEN;
    if plain.len() < entries_end + 32 + 1 {
        return Err(m("client entries"));
    }
    let shared = dh(client_private, &epk)?;
    let cpk = x25519_public(client_private);
    let okm = client_okm(&epk, &shared, &cpk, &outer_input);
    let mut cookie = Zeroizing::new([0u8; 32]);
    let mut found = false;
    for e in plain[35..entries_end].chunks(ENTRY_LEN) {
        if e[..8] == okm[44..52] {
            cookie.copy_from_slice(&e[8..]);
            chacha(&okm[..44], &mut cookie[..]);
            found = true;
            break;
        }
    }
    if !found {
        return Err(Error::NotAuthorised);
    }
    let inner_salt = &plain[entries_end..entries_end + 32].to_vec();
    let mut inner_input = Zeroizing::new([0u8; 68]);
    inner_input[..32].copy_from_slice(&cookie[..]);
    inner_input[32..].copy_from_slice(&outer_input);
    let l2k = hkdf::<44>(inner_salt, &inner_input[..], b"ELS2_L2K");
    let mut inner = plain[entries_end + 32..].to_vec();
    chacha(&l2k[..], &mut inner);
    if inner[0] != STORE_TYPE_STANDARD {
        inner.zeroize();
        return Err(m("inner layer is not a standard LeaseSet2"));
    }
    Ok(Opened {
        published,
        expires,
        entries: n,
        inner,
    })
}

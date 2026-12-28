//! INIM's contact objects (ADR-005 "Wire formats (frozen)", spec v0.12
//! §6.5): the ContactCard, the Invitation (one-time and public link), the
//! bodies of `ENROLL_REQ` and `ENROLL_RESP`, the MLS app payloads
//! `inim.transport.rotate.v1`, `inim.transport.offer.v1` and
//! `inim.card.update.v1`, the invitation URI and the SAS.
//!
//! Every object is a CBOR map in the ADR-003 profile with exactly the keys
//! listed in ADR-005; the decoders refuse anything else and never normalise.
//! A signed object carries `sig`: BIP-340 by its npub over
//! `SHA-256(domain ‖ canonical CBOR of the map without sig)` — an INIM
//! extension, not part of Marmot.
//!
//! The crate does no I/O and draws no randomness: the caller passes the
//! BIP-340 auxiliary randomness (fresh in the product, fixed in vectors).

use inim_cbor::{Key, Map, Value};
use k256::schnorr::{Signature, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey as X25519Public, StaticSecret};

use crate::text::{self, TextError, TextKind};

/// Version of every contact object (`v`); another value is
/// `protocol_mismatch`, never a downgrade.
pub const CONTACT_VERSION: u64 = 1;

/// Signature domains (ADR-003 rule, ADR-005).
pub const DOMAIN_CARD: &str = "INIM/card/v1";
pub const DOMAIN_INVITE: &str = "INIM/invite/v1";
pub const DOMAIN_ENROLL_REQ: &str = "INIM/enroll-req/v1";
pub const DOMAIN_ENROLL_RESP: &str = "INIM/enroll-resp/v1";
/// Domain of the SAS hash (not a signature).
pub const DOMAIN_SAS: &str = "INIM/sas/v1";

/// `d` tags of INIM's MLS app payloads (kind 30078, ADR-003).
pub const D_TAG_ROTATE: &str = "inim.transport.rotate.v1";
pub const D_TAG_OFFER: &str = "inim.transport.offer.v1";
pub const D_TAG_CARD_UPDATE: &str = "inim.card.update.v1";

/// ECIES-X25519-AEAD-Ratchet, the encryption type every INIM card lists.
pub const ENC_TYPE_X25519: u16 = 4;
/// At most this many LeaseSet encryption keys in a card or invitation.
pub const MAX_STATICS: usize = 4;
/// At most this many features in a card.
pub const MAX_FEATURES: usize = 16;
/// Longest feature name, bytes.
pub const MAX_FEATURE_LEN: usize = 32;
/// A `created_at` this far ahead of the receiver's clock is refused (s).
pub const FUTURE_SKEW_S: u64 = 600;
/// An expiry is honoured this long after it passed (clock skew, s).
pub const EXPIRY_SKEW_S: u64 = 60;
/// A one-time invitation expires at most this far ahead (s).
pub const MAX_ONCE_LIFETIME_S: u64 = 7 * 86_400;
/// Largest encoded Invitation (bytes), checked before decoding.
pub const MAX_INVITATION_BYTES: usize = 1024;
/// The text form of an Invitation: this prefix and base64url without padding.
pub const INVITE_URI_PREFIX: &str = "inim://i/";
/// Largest KeyPackage in an `ENROLL_REQ` (as `KP_RESP`, ADR-021 item 4).
pub const MAX_KEY_PACKAGE: usize = crate::body::MAX_KEY_PACKAGE;
/// Largest app-payload content (base64url characters).
pub const MAX_PAYLOAD_CONTENT: usize = 4096;

/// An account id: the 32-byte x-only secp256k1 key of the npub.
pub type Npub = [u8; 32];

/// Why a contact object is refused. The `category` strings are shared with
/// the vectors and the independent Python checker. No variant carries input.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContactError {
    #[error("cbor: {0}")]
    Cbor(#[from] inim_cbor::Error),
    #[error("protocol_mismatch: version {0}")]
    ProtocolMismatch(u64),
    #[error("shape: {0}")]
    Shape(&'static str),
    #[error("text: {0}")]
    Text(&'static str),
    #[error("signature")]
    Signature,
    #[error("expired")]
    Expired,
    #[error("future: {0}")]
    Future(&'static str),
    #[error("uri: {0}")]
    Uri(&'static str),
    #[error("too_large")]
    TooLarge,
}

impl ContactError {
    pub fn category(&self) -> &'static str {
        match self {
            ContactError::Cbor(_) => "cbor",
            ContactError::ProtocolMismatch(_) => "protocol_mismatch",
            ContactError::Shape(_) => "shape",
            ContactError::Text(_) => "text",
            ContactError::Signature => "signature",
            ContactError::Expired => "expired",
            ContactError::Future(_) => "future",
            ContactError::Uri(_) => "uri",
            ContactError::TooLarge => "too_large",
        }
    }
}

pub(crate) type Result<T> = std::result::Result<T, ContactError>;

// ------------------------------------------------------------- helpers

pub(crate) fn text_err(field: &'static str, _: TextError) -> ContactError {
    ContactError::Text(field)
}

/// The fields of one decoded map: the version first, then only allowed keys.
pub(crate) struct Fields<'a> {
    m: &'a Map,
}

impl<'a> Fields<'a> {
    /// `versioned`: the map carries `v`, checked before the keys so that a
    /// later version is `protocol_mismatch`, not an unknown key.
    pub(crate) fn new(v: &'a Value, allowed: &[&str], versioned: bool) -> Result<Self> {
        let Value::Map(m) = v else {
            return Err(ContactError::Shape("not a map"));
        };
        if versioned {
            let ver = m
                .get(&Key::from("v"))
                .and_then(Value::as_uint)
                .ok_or(ContactError::Shape("v"))?;
            if ver != CONTACT_VERSION {
                return Err(ContactError::ProtocolMismatch(ver));
            }
        }
        for k in m.keys() {
            if !(allowed.contains(&k.0.as_str()) || (versioned && k.0 == "v")) {
                return Err(ContactError::Shape("unknown key"));
            }
        }
        Ok(Fields { m })
    }

    pub(crate) fn get(&self, k: &str) -> Option<&'a Value> {
        self.m.get(&Key::from(k))
    }

    fn has(&self, k: &str) -> bool {
        self.m.contains_key(&Key::from(k))
    }

    pub(crate) fn fixed<const N: usize>(&self, k: &'static str) -> Result<[u8; N]> {
        self.get(k)
            .and_then(Value::as_bytes)
            .ok_or(ContactError::Shape(k))?
            .try_into()
            .map_err(|_| ContactError::Shape(k))
    }

    /// A fixed-size key that must not be all zero bytes.
    fn key32(&self, k: &'static str) -> Result<[u8; 32]> {
        let b: [u8; 32] = self.fixed(k)?;
        if b == [0u8; 32] {
            return Err(ContactError::Shape(k));
        }
        Ok(b)
    }

    /// An X25519 public key that must be usable ([`is_usable_x25519`]).
    fn x25519(&self, k: &'static str) -> Result<[u8; 32]> {
        let b: [u8; 32] = self.fixed(k)?;
        if !is_usable_x25519(&b) {
            return Err(ContactError::Shape(k));
        }
        Ok(b)
    }

    pub(crate) fn uint(&self, k: &'static str) -> Result<u64> {
        self.get(k)
            .and_then(Value::as_uint)
            .ok_or(ContactError::Shape(k))
    }

    fn opt_uint(&self, k: &'static str) -> Result<Option<u64>> {
        match self.get(k) {
            None => Ok(None),
            Some(v) => v.as_uint().map(Some).ok_or(ContactError::Shape(k)),
        }
    }

    pub(crate) fn opt_text(&self, k: &'static str, kind: TextKind) -> Result<Option<String>> {
        match self.get(k) {
            None => Ok(None),
            Some(v) => {
                let s = v.as_text().ok_or(ContactError::Shape(k))?;
                text::check(s, kind).map_err(|e| text_err(k, e))?;
                Ok(Some(s.to_owned()))
            }
        }
    }

    pub(crate) fn sig(&self) -> Result<[u8; 64]> {
        self.fixed("sig")
    }
}

pub(crate) fn put(m: &mut Map, k: &str, v: Value) {
    m.insert(Key::from(k), v);
}

pub(crate) fn signing_digest(domain: &str, unsigned: &Value) -> Result<[u8; 32]> {
    let body = inim_cbor::encode(unsigned)?;
    let mut h = Sha256::new();
    h.update(domain.as_bytes());
    h.update(&body);
    Ok(h.finalize().into())
}

pub(crate) fn sign_digest(
    secret: &[u8; 32],
    npub: &Npub,
    digest: &[u8; 32],
    aux: &[u8; 32],
) -> Result<[u8; 64]> {
    let sk = SigningKey::from_slice(secret).map_err(|_| ContactError::Shape("secret key"))?;
    let own: [u8; 32] = sk.verifying_key().to_bytes().into();
    if &own != npub {
        return Err(ContactError::Shape("signing key is not the object's npub"));
    }
    let sig = sk
        .sign_raw(digest, aux)
        .map_err(|_| ContactError::Signature)?;
    Ok(sig.to_bytes())
}

pub(crate) fn verify_digest(npub: &Npub, digest: &[u8; 32], sig: &[u8; 64]) -> Result<()> {
    let vk = VerifyingKey::from_slice(npub).map_err(|_| ContactError::Signature)?;
    let sig = Signature::from_slice(sig).map_err(|_| ContactError::Signature)?;
    vk.verify_raw(digest, &sig)
        .map_err(|_| ContactError::Signature)
}

/// The x-only public key (npub bytes) of a Nostr secret key.
pub fn npub_of(secret: &[u8; 32]) -> Result<Npub> {
    let sk = SigningKey::from_slice(secret).map_err(|_| ContactError::Shape("secret key"))?;
    Ok(sk.verifying_key().to_bytes().into())
}

/// Whether `k` is a usable X25519 public key (ADR-005 "Common rules"): the
/// top bit clear and not of small order (X25519 with it gives the all-zero
/// result). i2pd refuses a key with the top bit set, and `inim-els` refuses
/// to build a LeaseSet with such a client key: one bad key from the wire
/// would take a whole lane's LeaseSet down.
pub fn is_usable_x25519(k: &[u8; 32]) -> bool {
    if k[31] & 0x80 != 0 {
        return false;
    }
    // Any scalar does: X25519 clamps it to a multiple of 8, which maps every
    // point of small order to the identity.
    let probe = StaticSecret::from([0x5a; 32]);
    probe
        .diffie_hellman(&X25519Public::from(*k))
        .was_contributory()
}

fn decode_top(buf: &[u8]) -> Result<Value> {
    Ok(inim_cbor::decode(buf)?)
}

fn encode_checked(v: &Value) -> Result<Vec<u8>> {
    Ok(inim_cbor::encode(v)?)
}

// ------------------------------------------------------- Destination ref

/// A Destination of the INIM shape in compact form (ADR-005): the Ed25519
/// signing key, the identity's X25519 key and the 32-byte padding block
/// (repeated 7 + 3 times in the 391-byte Destination, as `inim-i2cp`'s
/// `LocalKeys` builds it). Its hash, b33 and key-ring id follow from these;
/// a b33 alone does not give the hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DestRef {
    pub signing: [u8; 32],
    pub crypto: [u8; 32],
    pub padding: [u8; 32],
}

impl DestRef {
    pub(crate) fn to_value(self) -> Value {
        let mut m = Map::new();
        put(&mut m, "s", Value::Bytes(self.signing.to_vec()));
        put(&mut m, "c", Value::Bytes(self.crypto.to_vec()));
        put(&mut m, "p", Value::Bytes(self.padding.to_vec()));
        Value::Map(m)
    }

    pub(crate) fn from_value(v: &Value) -> Result<Self> {
        let f = Fields::new(v, &["s", "c", "p"], false).map_err(|_| ContactError::Shape("d"))?;
        Ok(DestRef {
            signing: f.key32("s")?,
            crypto: f.key32("c")?,
            padding: f.fixed("p")?,
        })
    }
}

// ----------------------------------------------------------- static keys

/// One LeaseSet encryption key of a Destination: `[type, key]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StaticKey {
    pub enc_type: u16,
    pub key: [u8; 32],
}

pub(crate) fn statics_value(s: &[StaticKey]) -> Value {
    Value::Array(
        s.iter()
            .map(|k| {
                Value::Array(vec![
                    Value::Uint(u64::from(k.enc_type)),
                    Value::Bytes(k.key.to_vec()),
                ])
            })
            .collect(),
    )
}

/// 1 … 4 keys, types strictly ascending, type 4 (X25519) present and a
/// usable X25519 public key, keys of other types 32 bytes and not all zero
/// (carried and ignored).
pub(crate) fn check_statics(s: &[StaticKey]) -> Result<()> {
    if s.is_empty() || s.len() > MAX_STATICS {
        return Err(ContactError::Shape("x count"));
    }
    if s.windows(2).any(|w| w[0].enc_type >= w[1].enc_type) {
        return Err(ContactError::Shape("x order"));
    }
    if !s.iter().any(|k| k.enc_type == ENC_TYPE_X25519) {
        return Err(ContactError::Shape("x without type 4"));
    }
    if s.iter().any(|k| k.key == [0u8; 32]) {
        return Err(ContactError::Shape("x zero key"));
    }
    if s.iter()
        .any(|k| k.enc_type == ENC_TYPE_X25519 && !is_usable_x25519(&k.key))
    {
        return Err(ContactError::Shape("x type 4 key"));
    }
    Ok(())
}

pub(crate) fn statics_from(v: Option<&Value>) -> Result<Vec<StaticKey>> {
    let a = v
        .and_then(Value::as_array)
        .ok_or(ContactError::Shape("x"))?;
    let mut out = Vec::with_capacity(a.len());
    for e in a {
        let [t, k] = e.as_array().ok_or(ContactError::Shape("x entry"))? else {
            return Err(ContactError::Shape("x entry"));
        };
        let t = t.as_uint().ok_or(ContactError::Shape("x type"))?;
        let enc_type = u16::try_from(t).map_err(|_| ContactError::Shape("x type"))?;
        let key: [u8; 32] = k
            .as_bytes()
            .ok_or(ContactError::Shape("x key"))?
            .try_into()
            .map_err(|_| ContactError::Shape("x key"))?;
        out.push(StaticKey { enc_type, key });
    }
    check_statics(&out)?;
    Ok(out)
}

// ------------------------------------------------------------ features

fn check_features(f: &[String]) -> Result<()> {
    if f.len() > MAX_FEATURES {
        return Err(ContactError::Shape("f count"));
    }
    for s in f {
        if s.is_empty()
            || s.len() > MAX_FEATURE_LEN
            || !s
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
        {
            return Err(ContactError::Shape("f name"));
        }
    }
    if f.windows(2).any(|w| w[0].as_bytes() >= w[1].as_bytes()) {
        return Err(ContactError::Shape("f order"));
    }
    Ok(())
}

// --------------------------------------------------------- ContactCard

/// A ContactCard (`INIM/card/v1`): names one lane of the profile (ADR-023),
/// carries no secret, is never published — it is handed to the peer placed
/// in that lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactCard {
    pub npub: Npub,
    /// The lane's Destination.
    pub dest: DestRef,
    /// The lane's LeaseSet encryption keys (`ecies_static_pub[]`, §9.3).
    pub statics: Vec<StaticKey>,
    /// Optional features, strictly ascending; unknown ones are ignored.
    pub features: Vec<String>,
    /// Seconds since the Unix epoch.
    pub created_at: u64,
    pub sig: [u8; 64],
}

impl ContactCard {
    fn check(&self) -> Result<()> {
        check_statics(&self.statics)?;
        check_features(&self.features)
    }

    fn unsigned_value(&self) -> Value {
        let mut m = Map::new();
        put(&mut m, "v", Value::Uint(CONTACT_VERSION));
        put(&mut m, "n", Value::Bytes(self.npub.to_vec()));
        put(&mut m, "d", self.dest.to_value());
        put(&mut m, "x", statics_value(&self.statics));
        if !self.features.is_empty() {
            put(
                &mut m,
                "f",
                Value::Array(
                    self.features
                        .iter()
                        .map(|s| Value::text(s.clone()))
                        .collect(),
                ),
            );
        }
        put(&mut m, "t", Value::Uint(self.created_at));
        Value::Map(m)
    }

    pub fn to_value(&self) -> Result<Value> {
        self.check()?;
        let Value::Map(mut m) = self.unsigned_value() else {
            unreachable!("unsigned_value builds a map")
        };
        put(&mut m, "sig", Value::Bytes(self.sig.to_vec()));
        Ok(Value::Map(m))
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        encode_checked(&self.to_value()?)
    }

    pub fn from_value(v: &Value) -> Result<Self> {
        let f = Fields::new(v, &["n", "d", "x", "f", "t", "sig"], true)?;
        let features = match f.get("f") {
            None => Vec::new(),
            Some(a) => {
                let a = a.as_array().ok_or(ContactError::Shape("f"))?;
                if a.is_empty() {
                    return Err(ContactError::Shape("f empty"));
                }
                a.iter()
                    .map(|s| {
                        s.as_text()
                            .map(str::to_owned)
                            .ok_or(ContactError::Shape("f name"))
                    })
                    .collect::<Result<Vec<_>>>()?
            }
        };
        let card = ContactCard {
            npub: f.fixed("n")?,
            dest: DestRef::from_value(f.get("d").ok_or(ContactError::Shape("d"))?)?,
            statics: statics_from(f.get("x"))?,
            features,
            created_at: f.uint("t")?,
            sig: f.sig()?,
        };
        card.check()?;
        Ok(card)
    }

    pub fn decode(buf: &[u8]) -> Result<Self> {
        Self::from_value(&decode_top(buf)?)
    }

    /// `SHA-256("INIM/card/v1" ‖ CBOR of the card without sig)`.
    pub fn digest(&self) -> Result<[u8; 32]> {
        self.check()?;
        signing_digest(DOMAIN_CARD, &self.unsigned_value())
    }

    /// Signs with the npub's secret key (`aux`: BIP-340 auxiliary randomness).
    pub fn sign(&mut self, secret: &[u8; 32], aux: &[u8; 32]) -> Result<()> {
        let d = self.digest()?;
        self.sig = sign_digest(secret, &self.npub, &d, aux)?;
        Ok(())
    }

    pub fn verify(&self) -> Result<()> {
        verify_digest(&self.npub, &self.digest()?, &self.sig)
    }

    /// `created_at` at most [`FUTURE_SKEW_S`] ahead of `now`.
    pub fn check_time(&self, now: u64) -> Result<()> {
        if self.created_at > now.saturating_add(FUTURE_SKEW_S) {
            return Err(ContactError::Future("t"));
        }
        Ok(())
    }
}

// ----------------------------------------------------------- Invitation

/// Mode of an Invitation (`m`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InviteMode {
    /// One-time invitation (`m` = 0): secret until consumed or expired.
    Once,
    /// Public contact link (`m` = 1): multi-use, its key public by design.
    Link,
}

/// The inviter's policy hint (`h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// `h` = 0: the inviter confirms every request (human default; always
    /// for a link).
    Ask,
    /// `h` = 1: a valid request is accepted without confirmation (one-time
    /// invitations of agents and trusted contexts).
    AutoAccept,
}

/// An Invitation (`INIM/invite/v1`), one-time or a public contact link. It
/// carries no lane card: the invitee learns the inviter's lane only on
/// acceptance.
#[derive(Clone, PartialEq, Eq)]
pub struct Invitation {
    pub mode: InviteMode,
    /// The inviter (link owner).
    pub npub: Npub,
    /// `invite_id` or `link_id`.
    pub id: [u8; 16],
    /// The enrollment Destination (`Once`) or the link Destination (`Link`).
    pub dest: DestRef,
    pub statics: Vec<StaticKey>,
    /// `ik_priv` / `lk_priv`: the X25519 client-auth key for `dest`'s
    /// LeaseSet. Secret for `Once`, public by design for `Link`.
    pub key: [u8; 32],
    /// Required for `Once`; optional (the owner's choice) for `Link`.
    pub expires_at: Option<u64>,
    pub policy: Policy,
    /// Optional unverified name hint (text rule, [`TextKind::Name`]).
    pub name: Option<String>,
    pub sig: [u8; 64],
}

impl std::fmt::Debug for Invitation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invitation")
            .field("mode", &self.mode)
            .field("id", &hex16(&self.id))
            .field("expires_at", &self.expires_at)
            .field("policy", &self.policy)
            .finish_non_exhaustive()
    }
}

pub(crate) fn hex16(b: &[u8; 16]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Invitation {
    fn check(&self) -> Result<()> {
        check_statics(&self.statics)?;
        if self.key == [0u8; 32] {
            return Err(ContactError::Shape("k"));
        }
        match self.mode {
            InviteMode::Once if self.expires_at.is_none() => {
                return Err(ContactError::Shape("once without e"));
            }
            InviteMode::Link if self.policy != Policy::Ask => {
                return Err(ContactError::Shape("link with h"));
            }
            _ => {}
        }
        if let Some(n) = &self.name {
            text::check(n, TextKind::Name).map_err(|e| text_err("nm", e))?;
        }
        Ok(())
    }

    fn unsigned_value(&self) -> Value {
        let mut m = Map::new();
        put(&mut m, "v", Value::Uint(CONTACT_VERSION));
        let mode = match self.mode {
            InviteMode::Once => 0,
            InviteMode::Link => 1,
        };
        put(&mut m, "m", Value::Uint(mode));
        put(&mut m, "n", Value::Bytes(self.npub.to_vec()));
        put(&mut m, "i", Value::Bytes(self.id.to_vec()));
        put(&mut m, "d", self.dest.to_value());
        put(&mut m, "x", statics_value(&self.statics));
        put(&mut m, "k", Value::Bytes(self.key.to_vec()));
        if let Some(e) = self.expires_at {
            put(&mut m, "e", Value::Uint(e));
        }
        let h = match self.policy {
            Policy::Ask => 0,
            Policy::AutoAccept => 1,
        };
        put(&mut m, "h", Value::Uint(h));
        if let Some(n) = &self.name {
            put(&mut m, "nm", Value::text(n.clone()));
        }
        Value::Map(m)
    }

    pub fn to_value(&self) -> Result<Value> {
        self.check()?;
        let Value::Map(mut m) = self.unsigned_value() else {
            unreachable!("unsigned_value builds a map")
        };
        put(&mut m, "sig", Value::Bytes(self.sig.to_vec()));
        Ok(Value::Map(m))
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let b = encode_checked(&self.to_value()?)?;
        if b.len() > MAX_INVITATION_BYTES {
            return Err(ContactError::TooLarge);
        }
        Ok(b)
    }

    pub fn from_value(v: &Value) -> Result<Self> {
        let f = Fields::new(
            v,
            &["m", "n", "i", "d", "x", "k", "e", "h", "nm", "sig"],
            true,
        )?;
        let mode = match f.uint("m")? {
            0 => InviteMode::Once,
            1 => InviteMode::Link,
            _ => return Err(ContactError::Shape("m")),
        };
        let policy = match f.uint("h")? {
            0 => Policy::Ask,
            1 => Policy::AutoAccept,
            _ => return Err(ContactError::Shape("h")),
        };
        let inv = Invitation {
            mode,
            npub: f.fixed("n")?,
            id: f.fixed("i")?,
            dest: DestRef::from_value(f.get("d").ok_or(ContactError::Shape("d"))?)?,
            statics: statics_from(f.get("x"))?,
            key: f.fixed("k")?,
            expires_at: f.opt_uint("e")?,
            policy,
            name: f.opt_text("nm", TextKind::Name)?,
            sig: f.sig()?,
        };
        inv.check()?;
        Ok(inv)
    }

    /// Refuses more than [`MAX_INVITATION_BYTES`] before decoding.
    pub fn decode(buf: &[u8]) -> Result<Self> {
        if buf.len() > MAX_INVITATION_BYTES {
            return Err(ContactError::TooLarge);
        }
        Self::from_value(&decode_top(buf)?)
    }

    pub fn digest(&self) -> Result<[u8; 32]> {
        self.check()?;
        signing_digest(DOMAIN_INVITE, &self.unsigned_value())
    }

    pub fn sign(&mut self, secret: &[u8; 32], aux: &[u8; 32]) -> Result<()> {
        let d = self.digest()?;
        self.sig = sign_digest(secret, &self.npub, &d, aux)?;
        Ok(())
    }

    pub fn verify(&self) -> Result<()> {
        verify_digest(&self.npub, &self.digest()?, &self.sig)
    }

    /// Expired once `now` > `e` + [`EXPIRY_SKEW_S`]; a one-time invitation
    /// expiring more than [`MAX_ONCE_LIFETIME_S`] (+ skew) ahead is refused
    /// (`future`): its invitee's bootstrap credential would live as long.
    pub fn check_time(&self, now: u64) -> Result<()> {
        if let Some(e) = self.expires_at {
            if now > e.saturating_add(EXPIRY_SKEW_S) {
                return Err(ContactError::Expired);
            }
            if self.mode == InviteMode::Once
                && e > now.saturating_add(MAX_ONCE_LIFETIME_S + EXPIRY_SKEW_S)
            {
                return Err(ContactError::Future("e"));
            }
        }
        Ok(())
    }

    /// `inim://i/<base64url without padding>`.
    pub fn to_uri(&self) -> Result<String> {
        Ok(format!(
            "{INVITE_URI_PREFIX}{}",
            b64url_encode(&self.encode()?)
        ))
    }

    /// Strict: exact prefix, base64url alphabet, no padding, no other
    /// character, canonical last character, at most
    /// [`MAX_INVITATION_BYTES`] after decoding.
    pub fn from_uri(s: &str) -> Result<Self> {
        let rest = s
            .strip_prefix(INVITE_URI_PREFIX)
            .ok_or(ContactError::Uri("prefix"))?;
        if rest.len() > b64url_len(MAX_INVITATION_BYTES) {
            return Err(ContactError::TooLarge);
        }
        let bytes = b64url_decode(rest)?;
        Self::decode(&bytes)
    }
}

// ---------------------------------------------------------- base64url

const B64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Characters of `n` bytes in base64url without padding.
pub fn b64url_len(n: usize) -> usize {
    (n * 8).div_ceil(6)
}

/// RFC 4648 §5 alphabet, no padding.
pub fn b64url_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(b64url_len(data.len()));
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in data {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            out.push(B64URL[((acc >> bits) & 63) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(B64URL[((acc << (6 - bits)) & 63) as usize] as char);
    }
    out
}

/// Strict decoding: only the alphabet, no padding, a length that is not
/// 1 mod 4, and zero unused bits in the last character (one text per byte
/// string).
pub fn b64url_decode(s: &str) -> Result<Vec<u8>> {
    if s.is_empty() || s.len() % 4 == 1 {
        return Err(ContactError::Uri("base64url length"));
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return Err(ContactError::Uri("base64url character")),
        };
        acc = ((acc << 6) | u32::from(v)) & 0xFFFF;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    if acc & ((1 << bits) - 1) != 0 {
        return Err(ContactError::Uri("base64url trailing bits"));
    }
    Ok(out)
}

// ------------------------------------------------------------ ENROLL_REQ

/// The body of `ENROLL_REQ` (frame type 8; `INIM/enroll-req/v1`), signed by
/// the invitee's npub (= the npub of its card).
#[derive(Clone, PartialEq, Eq)]
pub struct EnrollReq {
    /// `invite_id` or `link_id`.
    pub id: [u8; 16],
    /// The inviter (link owner).
    pub inviter: Npub,
    /// Hash of the enrollment or link Destination the request is for
    /// (binds the request to that Destination).
    pub dest_hash: [u8; 32],
    /// The invitee's card: the lane in which the inviter is placed.
    pub card: ContactCard,
    /// `kBA_pub`: client key for the inviter's lane (private half stays); a
    /// usable X25519 public key.
    pub kba_pub: [u8; 32],
    /// `kAB_priv`: bootstrap client key for the invitee's lane (sent once,
    /// rotated after establishment).
    pub kab_priv: [u8; 32],
    /// The invitee's KeyPackage, TLS-serialized (as `KP_RESP`).
    pub key_package: Vec<u8>,
    pub nonce: [u8; 16],
    pub created_at: u64,
    /// Optional unverified name ([`TextKind::Name`]).
    pub name: Option<String>,
    /// Optional unverified note ([`TextKind::Note`]).
    pub note: Option<String>,
    pub sig: [u8; 64],
}

impl std::fmt::Debug for EnrollReq {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnrollReq")
            .field("id", &hex16(&self.id))
            .field("created_at", &self.created_at)
            .finish_non_exhaustive()
    }
}

impl EnrollReq {
    fn check(&self) -> Result<()> {
        self.card.check()?;
        if !is_usable_x25519(&self.kba_pub) {
            return Err(ContactError::Shape("kb"));
        }
        if self.kab_priv == [0u8; 32] {
            return Err(ContactError::Shape("ka"));
        }
        if self.key_package.is_empty() || self.key_package.len() > MAX_KEY_PACKAGE {
            return Err(ContactError::Shape("kp"));
        }
        if let Some(n) = &self.name {
            text::check(n, TextKind::Name).map_err(|e| text_err("nm", e))?;
        }
        if let Some(n) = &self.note {
            text::check(n, TextKind::Note).map_err(|e| text_err("nt", e))?;
        }
        Ok(())
    }

    fn unsigned_value(&self) -> Result<Value> {
        let mut m = Map::new();
        put(&mut m, "v", Value::Uint(CONTACT_VERSION));
        put(&mut m, "i", Value::Bytes(self.id.to_vec()));
        put(&mut m, "n", Value::Bytes(self.inviter.to_vec()));
        put(&mut m, "dh", Value::Bytes(self.dest_hash.to_vec()));
        put(&mut m, "c", self.card.to_value()?);
        put(&mut m, "kb", Value::Bytes(self.kba_pub.to_vec()));
        put(&mut m, "ka", Value::Bytes(self.kab_priv.to_vec()));
        put(&mut m, "kp", Value::Bytes(self.key_package.clone()));
        put(&mut m, "r", Value::Bytes(self.nonce.to_vec()));
        put(&mut m, "t", Value::Uint(self.created_at));
        if let Some(n) = &self.name {
            put(&mut m, "nm", Value::text(n.clone()));
        }
        if let Some(n) = &self.note {
            put(&mut m, "nt", Value::text(n.clone()));
        }
        Ok(Value::Map(m))
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.check()?;
        let Value::Map(mut m) = self.unsigned_value()? else {
            unreachable!("unsigned_value builds a map")
        };
        put(&mut m, "sig", Value::Bytes(self.sig.to_vec()));
        encode_checked(&Value::Map(m))
    }

    pub fn decode(buf: &[u8]) -> Result<Self> {
        let v = decode_top(buf)?;
        let f = Fields::new(
            &v,
            &[
                "i", "n", "dh", "c", "kb", "ka", "kp", "r", "t", "nm", "nt", "sig",
            ],
            true,
        )?;
        let kp = f
            .get("kp")
            .and_then(Value::as_bytes)
            .ok_or(ContactError::Shape("kp"))?
            .to_vec();
        let req = EnrollReq {
            id: f.fixed("i")?,
            inviter: f.fixed("n")?,
            dest_hash: f.fixed("dh")?,
            card: ContactCard::from_value(f.get("c").ok_or(ContactError::Shape("c"))?)?,
            kba_pub: f.fixed("kb")?,
            kab_priv: f.fixed("ka")?,
            key_package: kp,
            nonce: f.fixed("r")?,
            created_at: f.uint("t")?,
            name: f.opt_text("nm", TextKind::Name)?,
            note: f.opt_text("nt", TextKind::Note)?,
            sig: f.sig()?,
        };
        req.check()?;
        Ok(req)
    }

    /// The signer: the invitee, named by its card.
    pub fn invitee(&self) -> &Npub {
        &self.card.npub
    }

    pub fn digest(&self) -> Result<[u8; 32]> {
        self.check()?;
        signing_digest(DOMAIN_ENROLL_REQ, &self.unsigned_value()?)
    }

    /// Signs with the invitee's secret key; the card must be signed first.
    pub fn sign(&mut self, secret: &[u8; 32], aux: &[u8; 32]) -> Result<()> {
        let d = self.digest()?;
        self.sig = sign_digest(secret, &self.card.npub, &d, aux)?;
        Ok(())
    }

    /// The card's signature and the request's, both by the card's npub.
    pub fn verify(&self) -> Result<()> {
        self.card.verify()?;
        verify_digest(&self.card.npub, &self.digest()?, &self.sig)
    }

    /// `created_at` (and the card's) at most [`FUTURE_SKEW_S`] ahead.
    pub fn check_time(&self, now: u64) -> Result<()> {
        self.card.check_time(now)?;
        if self.created_at > now.saturating_add(FUTURE_SKEW_S) {
            return Err(ContactError::Future("t"));
        }
        Ok(())
    }
}

/// `q` of an `ENROLL_RESP`: SHA-256 of the exact `ENROLL_REQ` body bytes it
/// answers.
pub fn request_hash(req_body: &[u8]) -> [u8; 32] {
    Sha256::digest(req_body).into()
}

// ----------------------------------------------------------- ENROLL_RESP

/// What an `ENROLL_RESP` answers (`s`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnrollResult {
    /// `s` = 0, with the inviter's card (the lane the invitee is placed in).
    Accepted(Box<ContactCard>),
    /// `s` = 1: the invitation was already consumed by another npub.
    Consumed,
    /// `s` = 2: the invitation expired.
    Expired,
}

/// The body of `ENROLL_RESP` (frame type 9; `INIM/enroll-resp/v1`), signed
/// by the inviter. A rejected link request gets no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnrollResp {
    pub id: [u8; 16],
    pub inviter: Npub,
    /// [`request_hash`] of the request answered.
    pub req_hash: [u8; 32],
    pub result: EnrollResult,
    /// `o`, only with an acceptance: the client key (`kb`) of the inviter's
    /// own open request to the invitee, whose answer it still takes; absent
    /// when it has none (ADR-005 patch D4).
    pub own_request: Option<[u8; 32]>,
    pub sig: [u8; 64],
}

impl EnrollResp {
    fn check(&self) -> Result<()> {
        if let EnrollResult::Accepted(c) = &self.result {
            c.check()?;
            if c.npub != self.inviter {
                return Err(ContactError::Shape("c is not the inviter's"));
            }
            if self.own_request.is_some_and(|k| !is_usable_x25519(&k)) {
                return Err(ContactError::Shape("o"));
            }
        } else if self.own_request.is_some() {
            return Err(ContactError::Shape("o without accepted"));
        }
        Ok(())
    }

    fn unsigned_value(&self) -> Result<Value> {
        let mut m = Map::new();
        put(&mut m, "v", Value::Uint(CONTACT_VERSION));
        put(&mut m, "i", Value::Bytes(self.id.to_vec()));
        put(&mut m, "n", Value::Bytes(self.inviter.to_vec()));
        put(&mut m, "q", Value::Bytes(self.req_hash.to_vec()));
        let s = match &self.result {
            EnrollResult::Accepted(c) => {
                put(&mut m, "c", c.to_value()?);
                0
            }
            EnrollResult::Consumed => 1,
            EnrollResult::Expired => 2,
        };
        put(&mut m, "s", Value::Uint(s));
        if let Some(o) = &self.own_request {
            put(&mut m, "o", Value::Bytes(o.to_vec()));
        }
        Ok(Value::Map(m))
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.check()?;
        let Value::Map(mut m) = self.unsigned_value()? else {
            unreachable!("unsigned_value builds a map")
        };
        put(&mut m, "sig", Value::Bytes(self.sig.to_vec()));
        encode_checked(&Value::Map(m))
    }

    pub fn decode(buf: &[u8]) -> Result<Self> {
        let v = decode_top(buf)?;
        let f = Fields::new(&v, &["i", "n", "q", "s", "c", "o", "sig"], true)?;
        let result = match (f.uint("s")?, f.has("c")) {
            (0, true) => EnrollResult::Accepted(Box::new(ContactCard::from_value(
                f.get("c").ok_or(ContactError::Shape("c"))?,
            )?)),
            (0, false) => return Err(ContactError::Shape("accepted without c")),
            (1 | 2, true) => return Err(ContactError::Shape("c without accepted")),
            (1, false) => EnrollResult::Consumed,
            (2, false) => EnrollResult::Expired,
            _ => return Err(ContactError::Shape("s")),
        };
        let own_request = if f.has("o") {
            Some(f.x25519("o")?)
        } else {
            None
        };
        let resp = EnrollResp {
            id: f.fixed("i")?,
            inviter: f.fixed("n")?,
            req_hash: f.fixed("q")?,
            result,
            own_request,
            sig: f.sig()?,
        };
        resp.check()?;
        Ok(resp)
    }

    pub fn digest(&self) -> Result<[u8; 32]> {
        self.check()?;
        signing_digest(DOMAIN_ENROLL_RESP, &self.unsigned_value()?)
    }

    pub fn sign(&mut self, secret: &[u8; 32], aux: &[u8; 32]) -> Result<()> {
        let d = self.digest()?;
        self.sig = sign_digest(secret, &self.inviter, &d, aux)?;
        Ok(())
    }

    /// The response's signature and, when accepted, its card's.
    pub fn verify(&self) -> Result<()> {
        if let EnrollResult::Accepted(c) = &self.result {
            c.verify()?;
        }
        verify_digest(&self.inviter, &self.digest()?, &self.sig)
    }
}

// --------------------------------------------------- MLS app payloads

pub(crate) fn payload_content(v: &Value) -> Result<String> {
    let s = b64url_encode(&encode_checked(v)?);
    if s.len() > MAX_PAYLOAD_CONTENT {
        return Err(ContactError::TooLarge);
    }
    Ok(s)
}

pub(crate) fn payload_value(content: &str) -> Result<Value> {
    if content.len() > MAX_PAYLOAD_CONTENT {
        return Err(ContactError::TooLarge);
    }
    decode_top(&b64url_decode(content)?)
}

/// A step of a credential rotation (`inim.transport.rotate.v1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotateStep {
    /// `s` = 0: the sender's new client key for the receiver's lane.
    NewKey { key: [u8; 32] },
    /// `s` = 1: the receiver of `NewKey` applied it (its LeaseSet with the
    /// new key is verified).
    Applied,
}

/// `inim.transport.rotate.v1`: `{v, s, q, k?}` — `q` numbers one rotation
/// between two peers (≥ 1), `k` only on `NewKey`. Content of the Marmot app
/// event: base64url (no padding) of the CBOR map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rotate {
    pub seq: u64,
    pub step: RotateStep,
}

impl Rotate {
    fn to_value(self) -> Result<Value> {
        if self.seq == 0 {
            return Err(ContactError::Shape("q"));
        }
        let mut m = Map::new();
        put(&mut m, "v", Value::Uint(CONTACT_VERSION));
        put(&mut m, "q", Value::Uint(self.seq));
        match self.step {
            RotateStep::NewKey { key } => {
                if !is_usable_x25519(&key) {
                    return Err(ContactError::Shape("k"));
                }
                put(&mut m, "s", Value::Uint(0));
                put(&mut m, "k", Value::Bytes(key.to_vec()));
            }
            RotateStep::Applied => put(&mut m, "s", Value::Uint(1)),
        }
        Ok(Value::Map(m))
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        encode_checked(&self.to_value()?)
    }

    pub fn to_content(&self) -> Result<String> {
        payload_content(&self.to_value()?)
    }

    fn from_value(v: &Value) -> Result<Self> {
        let f = Fields::new(v, &["s", "q", "k"], true)?;
        let seq = f.uint("q")?;
        if seq == 0 {
            return Err(ContactError::Shape("q"));
        }
        let step = match (f.uint("s")?, f.has("k")) {
            (0, true) => RotateStep::NewKey {
                key: f.x25519("k")?,
            },
            (1, false) => RotateStep::Applied,
            (0 | 1, _) => return Err(ContactError::Shape("k does not match s")),
            _ => return Err(ContactError::Shape("s")),
        };
        Ok(Rotate { seq, step })
    }

    pub fn decode(buf: &[u8]) -> Result<Self> {
        Self::from_value(&decode_top(buf)?)
    }

    pub fn from_content(content: &str) -> Result<Self> {
        Self::from_value(&payload_value(content)?)
    }
}

/// `inim.transport.offer.v1` (Tier A, §6.6): `{v, to, k, c}` — the target's
/// npub, the client key the sender made for the target's lane, and the
/// sender's card for the lane in which it places the target. Public keys
/// only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub to: Npub,
    pub key: [u8; 32],
    pub card: ContactCard,
}

impl Offer {
    fn to_value(&self) -> Result<Value> {
        if !is_usable_x25519(&self.key) {
            return Err(ContactError::Shape("k"));
        }
        let mut m = Map::new();
        put(&mut m, "v", Value::Uint(CONTACT_VERSION));
        put(&mut m, "to", Value::Bytes(self.to.to_vec()));
        put(&mut m, "k", Value::Bytes(self.key.to_vec()));
        put(&mut m, "c", self.card.to_value()?);
        Ok(Value::Map(m))
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        encode_checked(&self.to_value()?)
    }

    pub fn to_content(&self) -> Result<String> {
        payload_content(&self.to_value()?)
    }

    fn from_value(v: &Value) -> Result<Self> {
        let f = Fields::new(v, &["to", "k", "c"], true)?;
        Ok(Offer {
            to: f.fixed("to")?,
            key: f.x25519("k")?,
            card: ContactCard::from_value(f.get("c").ok_or(ContactError::Shape("c"))?)?,
        })
    }

    pub fn decode(buf: &[u8]) -> Result<Self> {
        Self::from_value(&decode_top(buf)?)
    }

    pub fn from_content(content: &str) -> Result<Self> {
        Self::from_value(&payload_value(content)?)
    }

    /// The card's signature (the MLS sender must be the card's npub; the
    /// node checks that).
    pub fn verify(&self) -> Result<()> {
        self.card.verify()
    }
}

/// `inim.card.update.v1`: `{v, c}` — a new card of the sender's lane (key
/// change, migration).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardUpdate {
    pub card: ContactCard,
}

impl CardUpdate {
    fn to_value(&self) -> Result<Value> {
        let mut m = Map::new();
        put(&mut m, "v", Value::Uint(CONTACT_VERSION));
        put(&mut m, "c", self.card.to_value()?);
        Ok(Value::Map(m))
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        encode_checked(&self.to_value()?)
    }

    pub fn to_content(&self) -> Result<String> {
        payload_content(&self.to_value()?)
    }

    fn from_value(v: &Value) -> Result<Self> {
        let f = Fields::new(v, &["c"], true)?;
        Ok(CardUpdate {
            card: ContactCard::from_value(f.get("c").ok_or(ContactError::Shape("c"))?)?,
        })
    }

    pub fn decode(buf: &[u8]) -> Result<Self> {
        Self::from_value(&decode_top(buf)?)
    }

    pub fn from_content(content: &str) -> Result<Self> {
        Self::from_value(&payload_value(content)?)
    }

    pub fn verify(&self) -> Result<()> {
        self.card.verify()
    }
}

// ------------------------------------------------------------------- SAS

/// The 6-digit SAS of an enrollment (ADR-005 step 9): the first 8 bytes of
/// `SHA-256("INIM/sas/v1" ‖ CBOR [id, inviter, invitee, inviter lane hash,
/// invitee lane hash, kBA_pub])` as a big-endian integer, modulo 10⁶. Shown
/// with leading zeros.
pub fn sas_code(
    id: &[u8; 16],
    inviter: &Npub,
    invitee: &Npub,
    inviter_lane: &[u8; 32],
    invitee_lane: &[u8; 32],
    kba_pub: &[u8; 32],
) -> u32 {
    let parts = Value::Array(
        [
            &id[..],
            &inviter[..],
            &invitee[..],
            &inviter_lane[..],
            &invitee_lane[..],
            &kba_pub[..],
        ]
        .iter()
        .map(|b| Value::Bytes(b.to_vec()))
        .collect(),
    );
    let mut h = Sha256::new();
    h.update(DOMAIN_SAS.as_bytes());
    // Six byte strings of fixed length always encode.
    h.update(inim_cbor::encode(&parts).unwrap_or_default());
    let d = h.finalize();
    let mut first = [0u8; 8];
    first.copy_from_slice(&d[..8]);
    (u64::from_be_bytes(first) % 1_000_000) as u32
}

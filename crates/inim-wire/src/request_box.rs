//! The request box (ADR-024, patch D10): how a person is found by npub
//! alone. Whoever looks for somebody leaves a request in that person's box;
//! the person reads the own box and decides. Nothing about the person looked
//! for is published.
//!
//! - **Slots.** A box is eight slots per UTC day. The keys of slot `i`
//!   follow from the npub ([`slot_seed`]), so everyone who knows the npub
//!   can write and read the records; that is why a request is sealed and
//!   signed.
//! - **Record** ([`BoxRecord`], [`RECORD_LEN`] bytes): what the transport
//!   puts under the standard outer layer of a type-5 LeaseSet: three
//!   [`Cell`]s of [`CELL_LEN`] bytes and two reserved bytes, written as zero
//!   and not read.
//! - **Cell**: a type byte and 1 282 bytes. Type 0 is an empty cell (all
//!   zero), type 1 a sealed request. A type this version does not know is
//!   skipped by a reader and kept by a writer.
//! - **Sealed request** ([`seal`], [`open`]): a one-time secp256k1 key, then
//!   NIP-44 v2 to the owner's npub, as raw bytes. The plaintext is always
//!   [`PLAIN_LEN`] bytes, so its length says nothing about the note. The
//!   rest of the cell is written as zero and not read.
//! - **Request** ([`BoxRequest`], `INIM/box-request/v1`): the fields of a
//!   one-time invitation, its term, name and note, and an optional map of
//!   extensions whose unknown keys are skipped. The seeker signs all of it
//!   together with the owner's npub, which is not transmitted: a request
//!   cannot be readdressed, nor its texts changed.
//!
//! No I/O, no randomness of its own.

use inim_cbor::{Map, Value};
use nostr::key::{PublicKey, SecretKey};
use nostr::nips::nip44::v2::{ConversationKey, decrypt_to_bytes, encrypt_to_bytes_with_nonce};
use sha2::{Digest, Sha256};

use crate::contact::{
    CONTACT_VERSION, ContactError, DestRef, EXPIRY_SKEW_S, FUTURE_SKEW_S, Fields, Invitation,
    InviteMode, Npub, Policy, Result, StaticKey, check_statics, hex16, npub_of, put, sign_digest,
    signing_digest, statics_from, statics_value, text_err, verify_digest,
};
use crate::text::{self, TextKind};

/// Signature domain of a request.
pub const DOMAIN_BOX_REQUEST: &str = "INIM/box-request/v1";
/// Domain of the slot keys (not a signature).
pub const DOMAIN_BOX_SLOT: &str = "INIM/box-slot/v1";

/// Slots of a box per UTC day.
pub const BOX_SLOTS: u8 = 8;
/// Cells of one record.
pub const BOX_CELLS: usize = 3;
/// Bytes of a cell, its type byte included.
pub const CELL_LEN: usize = 1_283;
/// Bytes of a record: what fits under the outer layer of a type-5 LeaseSet
/// as long as every INIM LeaseSet (`inim-els`).
pub const RECORD_LEN: usize = 3_851;
/// Bytes of the padded plaintext of a request, its length prefix included.
pub const PLAIN_LEN: usize = 1_024;
/// Largest encoded request.
pub const MAX_REQUEST_BYTES: usize = PLAIN_LEN - 2;
/// Bytes of a sealed request: the one-time key (32) and the NIP-44 v2
/// payload (version, nonce 32, length 2, plaintext, MAC 32).
pub const SEALED_LEN: usize = 32 + 1 + 32 + 2 + PLAIN_LEN + 32;
/// Name and note of a request together, bytes of UTF-8.
pub const MAX_TEXT_BYTES: usize = 488;
/// Kept free in every request for the extensions of a later version (the
/// address, client key and queue id of a hub mailbox, ADR-012): what
/// [`MAX_TEXT_BYTES`] leaves room for.
pub const EXT_RESERVE: usize = 168;
/// The longest term of a request (s): 365 days.
pub const MAX_BOX_LIFETIME_S: u64 = 365 * 86_400;
/// The term unless the seeker chooses another (s): 30 days.
pub const DEFAULT_BOX_LIFETIME_S: u64 = 30 * 86_400;

/// Type byte of an empty cell.
const CELL_EMPTY: u8 = 0;
/// Type byte of a sealed request.
const CELL_REQUEST: u8 = 1;

/// The Ed25519 seed of slot `slot` of the box of `npub`:
/// `SHA-256("INIM/box-slot/v1" ‖ npub ‖ slot)`. The day enters by the daily
/// blinding of the type-5 LeaseSet, not here.
pub fn slot_seed(npub: &Npub, slot: u8) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(DOMAIN_BOX_SLOT.as_bytes());
    h.update(npub);
    h.update([slot]);
    h.finalize().into()
}

/// The seeds of all [`BOX_SLOTS`] slots.
pub fn slot_seeds(npub: &Npub) -> [[u8; 32]; BOX_SLOTS as usize] {
    std::array::from_fn(|i| slot_seed(npub, i as u8))
}

// ------------------------------------------------------------- request

/// A request in somebody's box: the one-time invitation of the seeker, which
/// only the owner of the box may use, with the seeker's words.
#[derive(Clone, PartialEq, Eq)]
pub struct BoxRequest {
    /// The seeker.
    pub npub: Npub,
    /// The id of its invitation and of the request.
    pub id: [u8; 16],
    /// The seeker's enrollment Destination.
    pub dest: DestRef,
    pub statics: Vec<StaticKey>,
    /// `ik_priv`: the X25519 client-auth key for `dest`'s LeaseSet. Secret.
    pub key: [u8; 32],
    /// When it was written (s): of two requests of one npub the later
    /// counts.
    pub created_at: u64,
    /// Its term and the expiry of its invitation (s).
    pub expires_at: u64,
    /// Unverified ([`TextKind::Name`]).
    pub name: Option<String>,
    /// Unverified ([`TextKind::Note`]).
    pub note: Option<String>,
    /// Extensions of later versions, kept as they came: the signature covers
    /// them, an unknown key changes nothing here.
    pub ext: Map,
    /// By the seeker over everything above and the owner's npub.
    pub sig: [u8; 64],
}

impl std::fmt::Debug for BoxRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoxRequest")
            .field("id", &hex16(&self.id))
            .field("created_at", &self.created_at)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

impl BoxRequest {
    fn check(&self) -> Result<()> {
        check_statics(&self.statics)?;
        if self.key == [0u8; 32] {
            return Err(ContactError::Shape("k"));
        }
        if self.expires_at <= self.created_at {
            return Err(ContactError::Shape("e not after t"));
        }
        if self.expires_at - self.created_at > MAX_BOX_LIFETIME_S {
            return Err(ContactError::Future("e"));
        }
        if let Some(n) = &self.name {
            text::check(n, TextKind::Name).map_err(|e| text_err("nm", e))?;
        }
        if let Some(n) = &self.note {
            text::check(n, TextKind::Note).map_err(|e| text_err("nt", e))?;
        }
        Ok(())
    }

    fn unsigned(&self) -> Map {
        let mut m = Map::new();
        put(&mut m, "v", Value::Uint(CONTACT_VERSION));
        put(&mut m, "n", Value::Bytes(self.npub.to_vec()));
        put(&mut m, "i", Value::Bytes(self.id.to_vec()));
        put(&mut m, "d", self.dest.to_value());
        put(&mut m, "x", statics_value(&self.statics));
        put(&mut m, "k", Value::Bytes(self.key.to_vec()));
        put(&mut m, "t", Value::Uint(self.created_at));
        put(&mut m, "e", Value::Uint(self.expires_at));
        if let Some(n) = &self.name {
            put(&mut m, "nm", Value::text(n.clone()));
        }
        if let Some(n) = &self.note {
            put(&mut m, "nt", Value::text(n.clone()));
        }
        if !self.ext.is_empty() {
            put(&mut m, "z", Value::Map(self.ext.clone()));
        }
        m
    }

    /// At most [`MAX_REQUEST_BYTES`].
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.check()?;
        let mut m = self.unsigned();
        put(&mut m, "sig", Value::Bytes(self.sig.to_vec()));
        let b = inim_cbor::encode(&Value::Map(m))?;
        if b.len() > MAX_REQUEST_BYTES {
            return Err(ContactError::TooLarge);
        }
        Ok(b)
    }

    /// Strict, but for the keys inside `z`: any key and any value of the
    /// CBOR profile is taken there.
    pub fn decode(buf: &[u8]) -> Result<Self> {
        if buf.len() > MAX_REQUEST_BYTES {
            return Err(ContactError::TooLarge);
        }
        let v = inim_cbor::decode(buf)?;
        let f = Fields::new(
            &v,
            &["n", "i", "d", "x", "k", "t", "e", "nm", "nt", "z", "sig"],
            true,
        )?;
        let ext = match f.get("z") {
            None => Map::new(),
            Some(Value::Map(m)) if !m.is_empty() => m.clone(),
            Some(_) => return Err(ContactError::Shape("z")),
        };
        let r = BoxRequest {
            npub: f.fixed("n")?,
            id: f.fixed("i")?,
            dest: DestRef::from_value(f.get("d").ok_or(ContactError::Shape("d"))?)?,
            statics: statics_from(f.get("x"))?,
            key: f.fixed("k")?,
            created_at: f.uint("t")?,
            expires_at: f.uint("e")?,
            name: f.opt_text("nm", TextKind::Name)?,
            note: f.opt_text("nt", TextKind::Note)?,
            ext,
            sig: f.sig()?,
        };
        r.check()?;
        Ok(r)
    }

    /// `SHA-256("INIM/box-request/v1" ‖ CBOR of the request without sig and
    /// with "o" = the npub of the box's owner)`.
    pub fn digest(&self, owner: &Npub) -> Result<[u8; 32]> {
        self.check()?;
        let mut m = self.unsigned();
        put(&mut m, "o", Value::Bytes(owner.to_vec()));
        signing_digest(DOMAIN_BOX_REQUEST, &Value::Map(m))
    }

    /// Signs for the box of `owner` with the seeker's secret key.
    pub fn sign(&mut self, secret: &[u8; 32], owner: &Npub, aux: &[u8; 32]) -> Result<()> {
        let d = self.digest(owner)?;
        self.sig = sign_digest(secret, &self.npub, &d, aux)?;
        Ok(())
    }

    /// Whether the seeker signed exactly this for the box of `owner`.
    pub fn verify(&self, owner: &Npub) -> Result<()> {
        verify_digest(&self.npub, &self.digest(owner)?, &self.sig)
    }

    /// Expired once `now` > `e` + [`EXPIRY_SKEW_S`]; written more than
    /// [`FUTURE_SKEW_S`] ahead of `now`: refused (`future`).
    pub fn check_time(&self, now: u64) -> Result<()> {
        if self.created_at > now.saturating_add(FUTURE_SKEW_S) {
            return Err(ContactError::Future("t"));
        }
        if now > self.expires_at.saturating_add(EXPIRY_SKEW_S) {
            return Err(ContactError::Expired);
        }
        Ok(())
    }

    /// The invitation it carries, as the enrollment takes it. It has no
    /// signature of its own (64 zero bytes): the request's covered it.
    pub fn invitation(&self) -> Invitation {
        Invitation {
            mode: InviteMode::Once,
            npub: self.npub,
            id: self.id,
            dest: self.dest,
            statics: self.statics.clone(),
            key: self.key,
            expires_at: Some(self.expires_at),
            policy: Policy::AutoAccept,
            name: self.name.clone(),
            sig: [0; 64],
        }
    }

    /// The padded plaintext: the length of the encoding (2 bytes, big
    /// endian), the encoding, zero bytes up to [`PLAIN_LEN`].
    pub fn pack(&self) -> Result<[u8; PLAIN_LEN]> {
        let b = self.encode()?;
        let mut out = [0u8; PLAIN_LEN];
        out[..2].copy_from_slice(&(b.len() as u16).to_be_bytes());
        out[2..2 + b.len()].copy_from_slice(&b);
        Ok(out)
    }

    /// The inverse of [`Self::pack`]; a nonzero byte in the padding is
    /// refused.
    pub fn unpack(plain: &[u8]) -> Result<Self> {
        if plain.len() != PLAIN_LEN {
            return Err(ContactError::Shape("plaintext length"));
        }
        let n = usize::from(u16::from_be_bytes([plain[0], plain[1]]));
        if n > MAX_REQUEST_BYTES {
            return Err(ContactError::Shape("request length"));
        }
        if plain[2 + n..].iter().any(|b| *b != 0) {
            return Err(ContactError::Shape("padding"));
        }
        Self::decode(&plain[2..2 + n])
    }
}

// ---------------------------------------------------------------- seal

/// Seals a packed request to `owner`: `one_time` is a fresh secp256k1 secret
/// key, `nonce` 32 fresh random bytes. `Shape` for an `owner` that is no
/// point of the curve or a `one_time` that is no scalar.
pub fn seal(
    plain: &[u8; PLAIN_LEN],
    owner: &Npub,
    one_time: &[u8; 32],
    nonce: &[u8; 32],
) -> Result<Vec<u8>> {
    let public = npub_of(one_time)?;
    let sk = SecretKey::from_slice(one_time).map_err(|_| ContactError::Shape("one-time key"))?;
    let ck = ConversationKey::derive(&sk, &PublicKey::from_byte_array(*owner))
        .map_err(|_| ContactError::Shape("owner"))?;
    let payload = encrypt_to_bytes_with_nonce(&ck, plain, *nonce)
        .map_err(|_| ContactError::Shape("plaintext length"))?;
    let mut out = Vec::with_capacity(SEALED_LEN);
    out.extend_from_slice(&public);
    out.extend_from_slice(&payload);
    debug_assert_eq!(out.len(), SEALED_LEN);
    Ok(out)
}

/// Opens a sealed request with the box owner's secret key: `Signature` if it
/// was not sealed to that key (or was changed).
pub fn open(sealed: &[u8], secret: &[u8; 32]) -> Result<Vec<u8>> {
    if sealed.len() != SEALED_LEN || sealed[32] != 2 {
        return Err(ContactError::Shape("sealed request"));
    }
    let mut from = [0u8; 32];
    from.copy_from_slice(&sealed[..32]);
    let sk = SecretKey::from_slice(secret).map_err(|_| ContactError::Shape("secret key"))?;
    let ck = ConversationKey::derive(&sk, &PublicKey::from_byte_array(from))
        .map_err(|_| ContactError::Signature)?;
    decrypt_to_bytes(&ck, &sealed[32..]).map_err(|_| ContactError::Signature)
}

/// Whether `npub` is a point of the curve, so that something can be sealed
/// to it.
pub fn is_usable_npub(npub: &Npub) -> bool {
    k256::schnorr::VerifyingKey::from_slice(npub).is_ok()
}

// ------------------------------------------------------- cells, record

/// What a cell holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    Empty,
    Request,
    /// A type of a later version: skipped by a reader, kept by a writer.
    Unknown(u8),
}

/// One cell of a record.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cell(Box<[u8; CELL_LEN]>);

impl std::fmt::Debug for Cell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cell({:?})", self.kind())
    }
}

impl Cell {
    pub fn empty() -> Cell {
        Cell(Box::new([0; CELL_LEN]))
    }

    /// A cell with a sealed request.
    pub fn request(sealed: &[u8]) -> Result<Cell> {
        if sealed.len() != SEALED_LEN {
            return Err(ContactError::Shape("sealed request"));
        }
        let mut c = Cell::empty();
        c.0[0] = CELL_REQUEST;
        c.0[1..1 + SEALED_LEN].copy_from_slice(sealed);
        Ok(c)
    }

    pub fn from_bytes(b: &[u8]) -> Result<Cell> {
        let a: [u8; CELL_LEN] = b.try_into().map_err(|_| ContactError::Shape("cell"))?;
        Ok(Cell(Box::new(a)))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0[..]
    }

    pub fn kind(&self) -> CellKind {
        match self.0[0] {
            CELL_EMPTY => CellKind::Empty,
            CELL_REQUEST => CellKind::Request,
            t => CellKind::Unknown(t),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.kind() == CellKind::Empty
    }

    /// The sealed request of a request cell.
    pub fn sealed(&self) -> Option<&[u8]> {
        (self.kind() == CellKind::Request).then(|| &self.0[1..1 + SEALED_LEN])
    }
}

/// The contents of one slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxRecord {
    pub cells: [Cell; BOX_CELLS],
}

impl Default for BoxRecord {
    fn default() -> Self {
        BoxRecord {
            cells: std::array::from_fn(|_| Cell::empty()),
        }
    }
}

impl BoxRecord {
    /// Always [`RECORD_LEN`] bytes.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(RECORD_LEN);
        for c in &self.cells {
            out.extend_from_slice(c.as_bytes());
        }
        out.resize(RECORD_LEN, 0);
        out
    }

    /// Any [`RECORD_LEN`] bytes are a record: everyone who knows the npub
    /// can write one, and each cell is judged on its own.
    pub fn decode(b: &[u8]) -> Result<BoxRecord> {
        if b.len() != RECORD_LEN {
            return Err(ContactError::Shape("record length"));
        }
        let mut r = BoxRecord::default();
        for (c, part) in r.cells.iter_mut().zip(b.chunks_exact(CELL_LEN)) {
            *c = Cell::from_bytes(part)?;
        }
        Ok(r)
    }

    pub fn contains(&self, cell: &Cell) -> bool {
        self.cells.contains(cell)
    }

    /// The occupied cells: requests and those of an unknown type.
    pub fn occupied(&self) -> impl Iterator<Item = &Cell> {
        self.cells.iter().filter(|c| !c.is_empty())
    }
}

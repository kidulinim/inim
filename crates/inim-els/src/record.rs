//! A record of a request box (ADR-024 "The format"): a type-5 LeaseSet that
//! is one only by its outer layer. What a client would find under it is the
//! payload, which this crate neither reads nor judges.
//!
//! Its key is a slot's: the Ed25519 key of the slot's seed, blinded for a UTC
//! day as a Destination's is. Everybody who knows the npub has the seed, so
//! a good signature says nothing about the writer, and `published` is
//! whatever that writer wrote: a record opens with the key of the day it was
//! asked for, not of the day it names.

use curve25519_dalek::scalar::Scalar;
use ed25519_dalek::SigningKey;
use zeroize::Zeroizing;

use crate::layers::{Outer, close};
use crate::{Error, Random, blind};

/// The last UTC day (since 1970-01-01) whose seconds fit `published`.
pub const LAST_DAY: u32 = u32::MAX / 86_400;

/// The keys of a slot for one UTC day, as far as a reader needs them.
#[derive(Clone)]
pub struct SlotDay {
    blinded: [u8; 32],
    sub: [u8; 32],
}

impl std::fmt::Debug for SlotDay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // whoever has a table of slots reads an npub off any of them
        f.debug_struct("SlotDay").finish_non_exhaustive()
    }
}

/// A record with its outer layer taken off.
#[derive(Clone, PartialEq, Eq)]
pub struct Record {
    pub published: u32,
    pub expires: u16,
    pub payload: Vec<u8>,
}

impl std::fmt::Debug for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Record({} bytes)", self.payload.len())
    }
}

/// The clamped scalar of an Ed25519 seed and its public key (as
/// [`inim_i2cp::LocalKeys::signing_scalar_bytes`]).
fn expand(seed: &[u8; 32]) -> (Zeroizing<[u8; 32]>, [u8; 32]) {
    let k = SigningKey::from_bytes(seed);
    let mut a = Zeroizing::new(k.to_scalar_bytes());
    a[0] &= 0xf8;
    a[31] &= 0x3f;
    a[31] |= 0x40;
    (a, k.verifying_key().to_bytes())
}

fn day_keys(seed: &[u8; 32], day: u32) -> Result<(Scalar, SlotDay), Error> {
    if day > LAST_DAY {
        return Err(Error::Unsupported("a day beyond 'published'"));
    }
    let (a, a_pub) = expand(seed);
    let (a1, blinded) = blind::blinded_private(&a, &a_pub, &blind::utc_date(day * 86_400));
    let sub = blind::subcredential(&a_pub, &blinded);
    Ok((a1, SlotDay { blinded, sub }))
}

impl SlotDay {
    /// Of the slot with this seed, on the UTC day `day` (days since
    /// 1970-01-01, at most [`LAST_DAY`]).
    pub fn new(seed: &[u8; 32], day: u32) -> Result<SlotDay, Error> {
        day_keys(seed, day).map(|(_, k)| k)
    }

    /// What the record is stored under in the network database.
    pub fn store_hash(&self) -> [u8; 32] {
        blind::store_hash(&self.blinded)
    }

    /// Takes the outer layer off a record (without the store type) after a
    /// look at its key and signature. The payload is given as it is, whatever
    /// its length.
    pub fn open(&self, record: &[u8]) -> Result<Record, Error> {
        let mut ls = Vec::with_capacity(1 + record.len());
        ls.push(crate::layers::STORE_TYPE_ENCRYPTED);
        ls.extend_from_slice(record);
        let outer = Outer::parse(&ls)?;
        if outer.blinded != self.blinded {
            return Err(Error::Malformed("not this slot's key on this day"));
        }
        let mut plain = outer.open(&self.sub)?;
        Ok(Record {
            published: outer.published,
            expires: outer.expires,
            payload: std::mem::take(&mut *plain),
        })
    }
}

/// Puts `payload` under the outer layer of a record for the slot of `seed`,
/// on the UTC day of `published`: the record without its store type, and what
/// it is stored under. Draws 32 random bytes for the salt, then 80 for the
/// signature.
pub fn seal(
    seed: &[u8; 32],
    published: u32,
    expires: u16,
    payload: &[u8],
    rng: &mut dyn Random,
) -> Result<(Vec<u8>, [u8; 32]), Error> {
    let (a1, k) = day_keys(seed, published / 86_400)?;
    let mut salt = [0u8; 32];
    rng.fill(&mut salt)?;
    let mut ls = close(
        &a1,
        &k.blinded,
        &k.sub,
        published,
        expires,
        &salt,
        payload.to_vec(),
        rng,
    )?;
    ls.remove(0);
    Ok((ls, k.store_hash()))
}

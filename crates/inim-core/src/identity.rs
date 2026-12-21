//! User identity (spec §5.1): a Nostr-compatible secp256k1 key, NIP-19
//! `nsec` / `npub`.
//!
//! - A profile has at most one identity, and its npub never changes (§5.2):
//!   generate / import on a profile that has one is refused.
//! - Import is a deliberate feature (§1); the importer is told that the npub
//!   is linkable (it appears in every MLS credential).
//! - The nsec leaves the core only through an explicit, confirmed export
//!   (§5.1), which is audited. It is never logged.
//! - MLS signing keys are separate (§5.2) and belong to Phase 3 (MDK).

use nostr::key::{Keys, PublicKey, SecretKey};
use nostr::nips::nip19::{FromBech32, ToBech32};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::secret::{Key32, SecretString};
use crate::{CoreError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Generated,
    Imported,
}

impl Origin {
    fn as_str(self) -> &'static str {
        match self {
            Origin::Generated => "generated",
            Origin::Imported => "imported",
        }
    }
    fn parse(s: &str) -> Result<Self> {
        match s {
            "generated" => Ok(Origin::Generated),
            "imported" => Ok(Origin::Imported),
            _ => Err(CoreError::Integrity(format!("identity origin {s:?}"))),
        }
    }
}

/// Public view of the identity (no secret material).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IdentityInfo {
    pub npub: String,
    pub pubkey_hex: String,
    pub origin: Origin,
    pub created_at: u64,
}

/// Warning attached to every import result (§5.1).
pub const IMPORT_LINKABILITY_WARNING: &str = "the npub of an imported Nostr key appears in every MLS credential: \
     every contact and group member can link this messenger identity to that Nostr identity. \
     I2P hides your network location, not your npub.";

fn info_from(pk: &PublicKey, origin: Origin, created_at: u64) -> Result<IdentityInfo> {
    Ok(IdentityInfo {
        npub: pk
            .to_bech32()
            .map_err(|e| CoreError::Internal(format!("npub: {e}")))?,
        pubkey_hex: pk.to_hex(),
        origin,
        created_at,
    })
}

/// `npub1…` (NIP-19) of a 32-byte x-only public key, as the owner daemon
/// shows contacts.
pub fn npub_bech32(pk: &[u8; 32]) -> Result<String> {
    PublicKey::from_slice(pk)
        .map_err(|_| CoreError::InvalidArgument("not a public key".into()))?
        .to_bech32()
        .map_err(|e| CoreError::Internal(format!("npub: {e}")))
}

/// Parses an `npub1…` string (NIP-19) into the 32-byte public key; hex and
/// other encodings are refused, as for an nsec.
pub fn parse_npub(s: &str) -> Result<[u8; 32]> {
    let s = s.trim();
    if !s.starts_with("npub1") {
        return Err(CoreError::InvalidArgument(
            "expected an npub1… key (NIP-19)".into(),
        ));
    }
    let pk =
        PublicKey::from_bech32(s).map_err(|_| CoreError::InvalidArgument("invalid npub".into()))?;
    Ok(pk.to_bytes())
}

/// Parses an `nsec1…` string. Hex and other encodings are refused on purpose:
/// the import path is for NIP-19 keys, and a strict parser avoids importing
/// the wrong string.
pub fn parse_nsec(nsec: &SecretString) -> Result<Key32> {
    let s = nsec.expose().trim();
    if !s.starts_with("nsec1") {
        return Err(CoreError::InvalidArgument(
            "expected an nsec1… key (NIP-19)".into(),
        ));
    }
    let sk =
        SecretKey::from_bech32(s).map_err(|_| CoreError::InvalidArgument("invalid nsec".into()))?;
    Ok(Key32::from_bytes(sk.to_secret_bytes()))
}

pub fn load(conn: &Connection) -> Result<Option<IdentityInfo>> {
    let row: Option<(Vec<u8>, String, i64)> = conn
        .query_row(
            "SELECT public_key, origin, created_at FROM identity WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((pk, origin, created_at)) = row else {
        return Ok(None);
    };
    let pk = PublicKey::from_slice(&pk)
        .map_err(|_| CoreError::Integrity("stored public key is invalid".into()))?;
    info_from(&pk, Origin::parse(&origin)?, created_at.max(0) as u64).map(Some)
}

fn store(conn: &Connection, sk: &Key32, origin: Origin, now: u64) -> Result<IdentityInfo> {
    let secret = SecretKey::from_slice(sk.expose())
        .map_err(|_| CoreError::InvalidArgument("secret key out of range".into()))?;
    let keys = Keys::new(secret);
    let pk = keys.public_key();
    let tx = conn.unchecked_transaction()?;
    let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM identity)", [], |r| r.get(0))?;
    if exists {
        return Err(CoreError::IdentityExists);
    }
    tx.execute(
        "INSERT INTO identity (id, secret_key, public_key, origin, created_at) VALUES (1, ?1, ?2, ?3, ?4)",
        params![&sk.expose()[..], &pk.to_bytes()[..], origin.as_str(), now as i64],
    )?;
    tx.commit()?;
    info_from(&pk, origin, now)
}

pub fn generate(conn: &Connection, now: u64) -> Result<IdentityInfo> {
    // OS randomness (the same source as every other key in the core); a
    // value outside the secp256k1 scalar range (p ~ 2^-128) is drawn again.
    let sk = loop {
        let candidate = Key32::random()?;
        if SecretKey::from_slice(candidate.expose()).is_ok() {
            break candidate;
        }
    };
    store(conn, &sk, Origin::Generated, now)
}

pub fn import(conn: &Connection, nsec: &SecretString, now: u64) -> Result<IdentityInfo> {
    let sk = parse_nsec(nsec)?;
    store(conn, &sk, Origin::Imported, now)
}

/// Returns the nsec. The caller (core) has already checked confirmation and
/// writes the audit record.
pub fn export_nsec(conn: &Connection) -> Result<SecretString> {
    let raw: Option<Vec<u8>> = conn
        .query_row("SELECT secret_key FROM identity WHERE id = 1", [], |r| {
            r.get(0)
        })
        .optional()?;
    let raw = zeroize::Zeroizing::new(raw.ok_or(CoreError::NoIdentity)?);
    let sk = SecretKey::from_slice(&raw)
        .map_err(|_| CoreError::Integrity("stored secret key is invalid".into()))?;
    let s = sk
        .to_bech32()
        .map_err(|e| CoreError::Internal(format!("nsec: {e}")))?;
    Ok(SecretString::new(s))
}

/// The stored secret key, for the owner daemon's node (it signs as this
/// identity). `None` before an identity exists.
pub fn secret_key(conn: &Connection) -> Result<Option<Key32>> {
    let raw: Option<Vec<u8>> = conn
        .query_row("SELECT secret_key FROM identity WHERE id = 1", [], |r| {
            r.get(0)
        })
        .optional()?;
    let Some(raw) = raw.map(zeroize::Zeroizing::new) else {
        return Ok(None);
    };
    let bytes: [u8; 32] = raw
        .as_slice()
        .try_into()
        .map_err(|_| CoreError::Integrity("stored secret key is invalid".into()))?;
    Ok(Some(Key32::from_bytes(bytes)))
}

/// Checks that the stored secret key still derives the stored public key
/// (verify on load, §9.2).
pub fn verify(conn: &Connection) -> Result<()> {
    let row: Option<(Vec<u8>, Vec<u8>)> = conn
        .query_row(
            "SELECT secret_key, public_key FROM identity WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((sk, pk)) = row else { return Ok(()) };
    let sk = zeroize::Zeroizing::new(sk);
    let secret = SecretKey::from_slice(&sk)
        .map_err(|_| CoreError::Integrity("stored secret key is invalid".into()))?;
    if Keys::new(secret).public_key().as_bytes()[..] != pk[..] {
        return Err(CoreError::Integrity(
            "stored public key does not match the secret key".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // NIP-19 test vector (nostr-protocol/nips, 19.md).
    const NSEC: &str = "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5";
    const HEX_SK: &str = "67dea2ed018072d675f5415ecfaed7d2597555e202d85b3d65ea4e58d2d92ffa";

    fn db() -> Connection {
        let c = Connection::open_in_memory().expect("mem");
        c.execute_batch(include_str!("../migrations/0001_initial.sql"))
            .expect("schema");
        c
    }

    #[test]
    fn nip19_vector_round_trip() {
        let k = parse_nsec(&SecretString::new(NSEC.into())).expect("parse");
        assert_eq!(hex::encode(k.expose()), HEX_SK);
        let c = db();
        let info = import(&c, &SecretString::new(format!("  {NSEC}\n")), 7).expect("import");
        assert_eq!(info.origin, Origin::Imported);
        assert!(info.npub.starts_with("npub1"));
        assert_eq!(export_nsec(&c).expect("export").expose(), NSEC);
        assert_eq!(load(&c).expect("load"), Some(info));
        verify(&c).expect("verify");
    }

    #[test]
    fn npub_never_changes() {
        let c = db();
        let a = generate(&c, 1).expect("gen");
        assert!(matches!(generate(&c, 2), Err(CoreError::IdentityExists)));
        assert!(matches!(
            import(&c, &SecretString::new(NSEC.into()), 3),
            Err(CoreError::IdentityExists)
        ));
        assert_eq!(load(&c).expect("load"), Some(a));
    }

    #[test]
    fn strict_parser() {
        for bad in [
            HEX_SK,
            "npub1sg6plzptd64u62a878hep2kev88swjh3tw00gjsfl8f237lmu63q0uf63m",
            "nsec1xyz",
            "",
        ] {
            assert!(parse_nsec(&SecretString::new(bad.into())).is_err(), "{bad}");
        }
    }

    #[test]
    fn export_without_identity() {
        assert!(matches!(export_nsec(&db()), Err(CoreError::NoIdentity)));
        assert_eq!(load(&db()).expect("load"), None);
    }

    #[test]
    fn tampered_public_key_detected() {
        let c = db();
        generate(&c, 1).expect("gen");
        let other = Keys::new(SecretKey::from_slice(&[7u8; 32]).expect("sk")).public_key();
        c.execute(
            "UPDATE identity SET public_key = ?1",
            [&other.to_bytes()[..]],
        )
        .expect("tamper");
        assert!(matches!(verify(&c), Err(CoreError::Integrity(_))));
    }
}

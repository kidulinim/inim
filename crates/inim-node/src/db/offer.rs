//! Migration 0007 (Phase 4 WP4 patch C2): transport offers between members
//! of a group (spec §6.6 Tier A), the cards a lane migration owes its peers
//! (spec §6.5 "Destination migration"), and the lane migration itself.

use inim_transport_api::{DestKeys, LocalId, Role};
use rusqlite::{Connection, OptionalExtension, params};
use zeroize::Zeroizing;

use super::{Db, arr32};
use crate::{Dest, Npub, Result};

/// The offer policy (spec §6.6 Tier A step 3, `group_transport_policy`):
/// whether a member's offer is taken at once, held for the user, or
/// dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferPolicy {
    Auto,
    Ask,
    Never,
}

impl OfferPolicy {
    fn as_json(self) -> &'static str {
        match self {
            OfferPolicy::Auto => "\"auto\"",
            OfferPolicy::Ask => "\"ask\"",
            OfferPolicy::Never => "\"never\"",
        }
    }

    fn from_json(s: &str) -> Option<Self> {
        match s {
            "\"auto\"" => Some(OfferPolicy::Auto),
            "\"ask\"" => Some(OfferPolicy::Ask),
            "\"never\"" => Some(OfferPolicy::Never),
            _ => None,
        }
    }
}

const POLICY_KEY: &str = "offers.policy";

/// My offer to a member I cannot reach (`group_offer_out`).
#[derive(Clone, PartialEq, Eq)]
pub struct OfferOutRow {
    pub npub: Npub,
    pub group_id: Vec<u8>,
    /// My lane I place the member in.
    pub local_id: LocalId,
    /// My private credential for the member's lane (the offer's `k` is its
    /// public half).
    pub key: Zeroizing<[u8; 32]>,
    /// `created_at` of the last offer sent.
    pub sent_at: u64,
    pub attempts: u32,
    /// When it is sent again (seconds).
    pub next_at: u64,
    /// When the first offer was made (seconds): it expires
    /// `OFFER_LIFETIME_S` later if unanswered.
    pub created_at: u64,
}

impl std::fmt::Debug for OfferOutRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "OfferOutRow {{ local_id: {}, attempts: {}, next_at: {} }}",
            self.local_id, self.attempts, self.next_at
        )
    }
}

/// A member's offer to me (`group_offer_in`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferInRow {
    pub npub: Npub,
    pub group_id: Vec<u8>,
    /// The client key for my lane (public).
    pub key: [u8; 32],
    /// The member's card (signed): its lane in which it places me.
    pub card: Vec<u8>,
    /// `pending`, `accepted` or `refused`.
    pub state: String,
}

impl Db {
    // ---- policy ----

    /// The offer policy; `ask` when never set (spec §6.6: the default for
    /// humans).
    pub fn offer_policy(&self) -> Result<OfferPolicy> {
        let v: Option<String> = self
            .c()
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![POLICY_KEY],
                |r| r.get(0),
            )
            .optional()?;
        Ok(v.as_deref()
            .and_then(OfferPolicy::from_json)
            .unwrap_or(OfferPolicy::Ask))
    }

    pub fn set_offer_policy(&self, p: OfferPolicy, now_secs: u64) -> Result<()> {
        self.c().execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value,
                 updated_at = excluded.updated_at",
            params![POLICY_KEY, p.as_json(), now_secs as i64],
        )?;
        Ok(())
    }

    // ---- group_offer_out ----

    pub fn offers_out(&self) -> Result<Vec<OfferOutRow>> {
        let mut st = self.c().prepare(
            "SELECT npub, group_id, local_id, key, sent_at, attempts, next_at, created_at
             FROM group_offer_out ORDER BY npub",
        )?;
        let rows = st.query_map([], |r| {
            Ok(OfferOutRow {
                npub: arr32(r.get(0)?)?,
                group_id: r.get(1)?,
                local_id: r.get(2)?,
                key: Zeroizing::new(arr32(r.get(3)?)?),
                sent_at: r.get::<_, i64>(4)? as u64,
                attempts: r.get::<_, i64>(5)? as u32,
                next_at: r.get::<_, i64>(6)? as u64,
                created_at: r.get::<_, i64>(7)? as u64,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn offer_out(&self, npub: &Npub) -> Result<Option<OfferOutRow>> {
        Ok(self.offers_out()?.into_iter().find(|o| o.npub == *npub))
    }

    /// Inserts or replaces the offer to `r.npub` (`created_at` kept from
    /// the first).
    pub(crate) fn put_offer_out(c: &Connection, r: &OfferOutRow) -> Result<()> {
        c.execute(
            "INSERT INTO group_offer_out (npub, group_id, local_id, key, sent_at, attempts,
                 next_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (npub) DO UPDATE SET group_id = excluded.group_id,
                 local_id = excluded.local_id, key = excluded.key, sent_at = excluded.sent_at,
                 attempts = excluded.attempts, next_at = excluded.next_at",
            params![
                &r.npub[..],
                &r.group_id,
                r.local_id,
                &r.key[..],
                r.sent_at as i64,
                i64::from(r.attempts),
                r.next_at as i64,
                r.created_at as i64
            ],
        )?;
        Ok(())
    }

    pub(crate) fn delete_offer_out(c: &Connection, npub: &Npub) -> Result<()> {
        c.execute(
            "DELETE FROM group_offer_out WHERE npub = ?1",
            params![&npub[..]],
        )?;
        Ok(())
    }

    // ---- group_offer_expired ----

    /// Whether my offer to `npub` expired unanswered and no fresh one was
    /// made since.
    pub fn offer_expired(&self, npub: &Npub) -> Result<bool> {
        Ok(self
            .c()
            .query_row(
                "SELECT 1 FROM group_offer_expired WHERE npub = ?1",
                params![&npub[..]],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub(crate) fn put_offer_expired(c: &Connection, npub: &Npub, now_secs: u64) -> Result<()> {
        c.execute(
            "INSERT INTO group_offer_expired (npub, expired_at) VALUES (?1, ?2)
             ON CONFLICT (npub) DO UPDATE SET expired_at = excluded.expired_at",
            params![&npub[..], now_secs as i64],
        )?;
        Ok(())
    }

    pub(crate) fn delete_offer_expired(c: &Connection, npub: &Npub) -> Result<()> {
        c.execute(
            "DELETE FROM group_offer_expired WHERE npub = ?1",
            params![&npub[..]],
        )?;
        Ok(())
    }

    /// A peer's new client key on my lane (a peer met by offers that made
    /// a fresh offer).
    pub(crate) fn set_peer_client_key(c: &Connection, npub: &Npub, key: &[u8; 32]) -> Result<()> {
        c.execute(
            "UPDATE peer_lane SET client_key = ?2 WHERE npub = ?1",
            params![&npub[..], &key[..]],
        )?;
        Ok(())
    }

    // ---- group_offer_in ----

    pub fn offers_in(&self) -> Result<Vec<OfferInRow>> {
        let mut st = self.c().prepare(
            "SELECT npub, group_id, key, card, state FROM group_offer_in
             ORDER BY received_at, npub",
        )?;
        let rows = st.query_map([], |r| {
            Ok(OfferInRow {
                npub: arr32(r.get(0)?)?,
                group_id: r.get(1)?,
                key: arr32(r.get(2)?)?,
                card: r.get(3)?,
                state: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn offer_in(&self, npub: &Npub) -> Result<Option<OfferInRow>> {
        Ok(self.offers_in()?.into_iter().find(|o| o.npub == *npub))
    }

    pub(crate) fn put_offer_in(c: &Connection, r: &OfferInRow, now_secs: u64) -> Result<()> {
        c.execute(
            "INSERT INTO group_offer_in (npub, group_id, key, card, state, received_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (npub) DO UPDATE SET group_id = excluded.group_id,
                 key = excluded.key, card = excluded.card, state = excluded.state",
            params![
                &r.npub[..],
                &r.group_id,
                &r.key[..],
                &r.card,
                &r.state,
                now_secs as i64
            ],
        )?;
        Ok(())
    }

    pub(crate) fn delete_offer_in(c: &Connection, npub: &Npub) -> Result<()> {
        c.execute(
            "DELETE FROM group_offer_in WHERE npub = ?1",
            params![&npub[..]],
        )?;
        Ok(())
    }

    /// Whether `key` is a client key on one of my lists already: a peer's,
    /// a pending request's, or another member's offer (`except` excluded).
    pub fn lane_key_in_use(&self, key: &[u8; 32], except: &Npub) -> Result<bool> {
        let c = self.c();
        let hit = |sql: &str| -> Result<bool> {
            Ok(c.query_row(sql, params![&key[..], &except[..]], |_| Ok(()))
                .optional()?
                .is_some())
        };
        Ok(
            hit("SELECT 1 FROM peer_lane WHERE client_key = ?1 AND npub != ?2")?
                || hit("SELECT 1 FROM invite_in WHERE kab_pub = ?1 AND inviter != ?2")?
                || hit("SELECT 1 FROM group_offer_in WHERE key = ?1 AND npub != ?2
                         AND state != 'refused'")?,
        )
    }

    /// The npub `dest` is bound to in `peer_auth`, if any.
    pub fn npub_of_dest(&self, dest: &Dest) -> Result<Option<Npub>> {
        let v: Option<Vec<u8>> = self
            .c()
            .query_row(
                "SELECT npub FROM peer_auth WHERE dest_hash = ?1",
                params![&dest[..]],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match v {
            Some(v) => Some(arr32(v)?),
            None => None,
        })
    }

    // ---- card updates (spec §6.5 "Destination migration") ----

    /// A contact's new card and Destination.
    pub(crate) fn set_peer_card(
        c: &Connection,
        npub: &Npub,
        card: &[u8],
        dest: &Dest,
    ) -> Result<()> {
        c.execute(
            "UPDATE peer_auth SET dest_hash = ?2 WHERE npub = ?1",
            params![&npub[..], &dest[..]],
        )?;
        c.execute(
            "UPDATE peer_lane SET card = ?2 WHERE npub = ?1",
            params![&npub[..], card],
        )?;
        Ok(())
    }

    pub fn card_updates_out(&self) -> Result<Vec<(Npub, u64)>> {
        let mut st = self
            .c()
            .prepare("SELECT npub, created_at FROM card_update_out ORDER BY npub")?;
        let rows = st.query_map([], |r| Ok((arr32(r.get(0)?)?, r.get::<_, i64>(1)? as u64)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub(crate) fn put_card_update_out(c: &Connection, npub: &Npub, created_at: u64) -> Result<()> {
        c.execute(
            "INSERT INTO card_update_out (npub, created_at) VALUES (?1, ?2)
             ON CONFLICT (npub) DO UPDATE SET created_at = excluded.created_at",
            params![&npub[..], created_at as i64],
        )?;
        Ok(())
    }

    pub fn card_update_sent(&self, npub: &Npub) -> Result<()> {
        self.c().execute(
            "DELETE FROM card_update_out WHERE npub = ?1",
            params![&npub[..]],
        )?;
        Ok(())
    }

    /// Lane `old` gets a new Destination with `keys` (the same LeaseSet
    /// key): a new row with a new id for the same lane number (an id is
    /// never reused, ADR-025), every reference to the old row moved to it,
    /// the old row and its keys deleted. Returns the new id.
    pub(crate) fn migrate_lane(
        c: &Connection,
        old: LocalId,
        n: u8,
        keys: &DestKeys,
        hash: &Dest,
        now_secs: u64,
    ) -> Result<(LocalId, u64)> {
        // The new Destination's cards must be newer than every card of the
        // old one (issued up to now) and than those of a previous migration
        // in the same second: its time is past both.
        let old_t: i64 = c.query_row(
            "SELECT created_at FROM local_dest WHERE id = ?1",
            params![old],
            |r| r.get(0),
        )?;
        let t = now_secs
            .saturating_add(1)
            .max(u64::try_from(old_t).unwrap_or(0).saturating_add(1));
        // The new row needs the lane number the old one holds, and the old
        // one is referenced: the checks wait for the commit. `ON DELETE SET
        // NULL` still acts at once, so those references are noted first.
        c.execute_batch("PRAGMA defer_foreign_keys = ON")?;
        let noted = |sql: &str| -> Result<Vec<i64>> {
            let mut st = c.prepare(sql)?;
            let rows = st.query_map(params![old], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<Vec<i64>>>()?)
        };
        let claims = noted("SELECT rowid FROM invite_claim WHERE lane_id = ?1")?;
        let requests = noted("SELECT rowid FROM link_request WHERE lane_id = ?1")?;
        Db::delete_local_dest(c, old)?;
        let new = Db::insert_local_dest(c, Role::Lane { n }, keys, hash, t)?;
        for sql in [
            "UPDATE peer_lane SET local_id = ?2 WHERE local_id = ?1",
            "UPDATE invite_in SET local_id = ?2 WHERE local_id = ?1",
            "UPDATE group_offer_out SET local_id = ?2 WHERE local_id = ?1",
        ] {
            c.execute(sql, params![old, new])?;
        }
        for r in claims {
            c.execute(
                "UPDATE invite_claim SET lane_id = ?2 WHERE rowid = ?1",
                params![r, new],
            )?;
        }
        for r in requests {
            c.execute(
                "UPDATE link_request SET lane_id = ?2 WHERE rowid = ?1",
                params![r, new],
            )?;
        }
        Ok((new, t))
    }
}

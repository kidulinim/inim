//! Migration 0005 (Phase 4 WP4 patch B2): public contact links, their
//! hourly arrivals, the blocklist and revocations (ADR-005 "Protocol —
//! public contact link", spec §7.9 B).

use inim_transport_api::{LocalId, Version};
use rusqlite::{Connection, OptionalExtension, params};

use super::{Db, arr32};
use crate::{Dest, Npub, Result};

fn arr16(v: Vec<u8>) -> rusqlite::Result<[u8; 16]> {
    v.try_into().map_err(|_| {
        rusqlite::Error::InvalidColumnType(0, "16 bytes".into(), rusqlite::types::Type::Blob)
    })
}

/// One of my public links (`link_out`).
#[derive(Debug, Clone)]
pub struct LinkOutRow {
    pub link_id: [u8; 16],
    pub local_id: Option<LocalId>,
    pub lk_pub: [u8; 32],
    pub invitation: Vec<u8>,
    pub expires_at: Option<u64>,
    /// `active`, `revoked`, `expired`.
    pub state: String,
}

/// One revocation of a contact's access (`revocations`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevocationRow {
    pub id: i64,
    pub npub: Npub,
    pub local_id: LocalId,
    pub remote_hash: Dest,
    pub allowlist_version: Version,
    pub clients_version: Version,
    pub allowlist_applied: bool,
    pub cleared: bool,
    pub republished: bool,
    pub sessions_closed: u64,
    /// `pending`, `applied`, `router_confirmed`, `failed`.
    pub state: String,
}

const LINK_COLS: &str = "link_id, local_id, lk_pub, invitation, expires_at, state";

fn link_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<LinkOutRow> {
    Ok(LinkOutRow {
        link_id: arr16(r.get(0)?)?,
        local_id: r.get::<_, Option<i64>>(1)?.map(|v| v as LocalId),
        lk_pub: arr32(r.get(2)?)?,
        invitation: r.get(3)?,
        expires_at: r.get::<_, Option<i64>>(4)?.map(|v| v as u64),
        state: r.get(5)?,
    })
}

const REV_COLS: &str = "id, npub, local_id, remote_hash, allowlist_version, clients_version, \
     allowlist_applied, cleared, republished, sessions_closed, state";

fn rev_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RevocationRow> {
    Ok(RevocationRow {
        id: r.get(0)?,
        npub: arr32(r.get(1)?)?,
        local_id: r.get::<_, i64>(2)? as LocalId,
        remote_hash: arr32(r.get(3)?)?,
        allowlist_version: r.get::<_, i64>(4)? as u64,
        clients_version: r.get::<_, i64>(5)? as u64,
        allowlist_applied: r.get::<_, i64>(6)? != 0,
        cleared: r.get::<_, i64>(7)? != 0,
        republished: r.get::<_, i64>(8)? != 0,
        sessions_closed: r.get::<_, i64>(9)? as u64,
        state: r.get(10)?,
    })
}

impl Db {
    // ---- link_out ----

    pub(crate) fn insert_link(c: &Connection, row: &LinkOutRow, now_secs: u64) -> Result<()> {
        c.execute(
            "INSERT INTO link_out (link_id, local_id, lk_pub, invitation, expires_at, state,
                 created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'active', ?6)",
            params![
                &row.link_id[..],
                row.local_id,
                &row.lk_pub[..],
                &row.invitation,
                row.expires_at.map(|v| v as i64),
                now_secs as i64
            ],
        )?;
        Ok(())
    }

    pub fn links(&self) -> Result<Vec<LinkOutRow>> {
        let mut st = self.c().prepare(&format!(
            "SELECT {LINK_COLS} FROM link_out ORDER BY created_at, link_id"
        ))?;
        let rows = st.query_map([], link_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn link(&self, link_id: &[u8; 16]) -> Result<Option<LinkOutRow>> {
        Ok(self
            .c()
            .query_row(
                &format!("SELECT {LINK_COLS} FROM link_out WHERE link_id = ?1"),
                params![&link_id[..]],
                link_row,
            )
            .optional()?)
    }

    /// Ends a link (`revoked` or `expired`); its keys stay for its queue.
    pub(crate) fn end_link(
        c: &Connection,
        link_id: &[u8; 16],
        state: &str,
        now_secs: u64,
    ) -> Result<()> {
        c.execute(
            "UPDATE link_out SET state = ?2, ended_at = ?3 WHERE link_id = ?1 AND state = 'active'",
            params![&link_id[..], state, now_secs as i64],
        )?;
        Ok(())
    }

    // ---- link_arrival ----

    pub(crate) fn add_arrival(c: &Connection, link_id: &[u8; 16], at: u64) -> Result<()> {
        c.execute(
            "INSERT INTO link_arrival (link_id, at) VALUES (?1, ?2)",
            params![&link_id[..], at as i64],
        )?;
        Ok(())
    }

    /// Arrivals into a link's queue at or after `since` (seconds).
    pub fn arrivals_since(&self, link_id: &[u8; 16], since: u64) -> Result<u64> {
        Ok(self.c().query_row(
            "SELECT count(*) FROM link_arrival WHERE link_id = ?1 AND at >= ?2",
            params![&link_id[..], since as i64],
            |r| r.get::<_, i64>(0),
        )? as u64)
    }

    pub(crate) fn prune_arrivals(c: &Connection, before: u64) -> Result<()> {
        c.execute(
            "DELETE FROM link_arrival WHERE at < ?1",
            params![before as i64],
        )?;
        Ok(())
    }

    // ---- blocklist ----

    pub fn is_blocked(&self, npub: &Npub) -> Result<bool> {
        Ok(self
            .c()
            .query_row(
                "SELECT 1 FROM blocklist WHERE npub = ?1",
                params![&npub[..]],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn blocklist(&self) -> Result<Vec<Npub>> {
        let mut st = self
            .c()
            .prepare("SELECT npub FROM blocklist ORDER BY blocked_at, npub")?;
        let rows = st.query_map([], |r| arr32(r.get(0)?))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub(crate) fn block(c: &Connection, npub: &Npub, now_secs: u64) -> Result<()> {
        c.execute(
            "INSERT OR IGNORE INTO blocklist (npub, blocked_at) VALUES (?1, ?2)",
            params![&npub[..], now_secs as i64],
        )?;
        Ok(())
    }

    pub(crate) fn unblock(c: &Connection, npub: &Npub) -> Result<()> {
        c.execute("DELETE FROM blocklist WHERE npub = ?1", params![&npub[..]])?;
        Ok(())
    }

    // ---- peer_auth state ----

    /// The contact keeps its `peer_auth` row with the state `blocked`
    /// (access revoked) and loses its lane and keys.
    pub(crate) fn mark_revoked(c: &Connection, npub: &Npub) -> Result<()> {
        c.execute("DELETE FROM peer_lane WHERE npub = ?1", params![&npub[..]])?;
        Db::forget_stream_key(c, npub)?;
        c.execute(
            "UPDATE peer_auth SET state = 'blocked' WHERE npub = ?1",
            params![&npub[..]],
        )?;
        Ok(())
    }

    // ---- revocations ----

    pub(crate) fn insert_revocation(
        c: &Connection,
        r: &RevocationRow,
        now_secs: u64,
    ) -> Result<i64> {
        c.execute(
            "INSERT INTO revocations (npub, local_id, remote_hash, allowlist_version,
                 clients_version, allowlist_applied, cleared, republished, sessions_closed,
                 state, at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, 0, 0, 0, 'pending', ?6, ?6)",
            params![
                &r.npub[..],
                r.local_id,
                &r.remote_hash[..],
                r.allowlist_version as i64,
                r.clients_version as i64,
                now_secs as i64
            ],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub(crate) fn update_revocation(
        c: &Connection,
        r: &RevocationRow,
        now_secs: u64,
    ) -> Result<()> {
        c.execute(
            "UPDATE revocations SET allowlist_applied = ?2, cleared = ?3, republished = ?4,
                 sessions_closed = ?5, state = ?6, updated_at = ?7
             WHERE id = ?1",
            params![
                r.id,
                i64::from(r.allowlist_applied),
                i64::from(r.cleared),
                i64::from(r.republished),
                r.sessions_closed as i64,
                &r.state,
                now_secs as i64
            ],
        )?;
        Ok(())
    }

    /// Whether `hash` is the Destination a contact had when I revoked it
    /// (patch D4).
    pub fn is_revoked_dest(&self, hash: &[u8; 32]) -> Result<bool> {
        Ok(self
            .c()
            .query_row(
                "SELECT 1 FROM revocations WHERE remote_hash = ?1 LIMIT 1",
                params![&hash[..]],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// The npubs whose access I revoked and did not give back (patch D4).
    pub fn revoked_npubs(&self) -> Result<Vec<Npub>> {
        let mut st = self
            .c()
            .prepare("SELECT npub FROM peer_auth WHERE state = 'blocked' ORDER BY npub")?;
        let rows = st.query_map([], |r| arr32(r.get(0)?))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn revocations(&self) -> Result<Vec<RevocationRow>> {
        let mut st = self
            .c()
            .prepare(&format!("SELECT {REV_COLS} FROM revocations ORDER BY id"))?;
        let rows = st.query_map([], rev_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

//! Migration 0006 (Phase 4 WP4 patch C1): credential rotation (ADR-005
//! step 10 as amended by ADR-025 "Capacity of a lane").

use inim_transport_api::Version;
use rusqlite::{Connection, OptionalExtension, params};
use zeroize::Zeroizing;

use super::{Db, arr32};
use crate::{Npub, Result};

/// One rotation of one contact in one direction (`rotation`).
#[derive(Clone, PartialEq, Eq)]
pub struct RotationRow {
    pub npub: Npub,
    /// `out` (I replace my credential) or `in` (the peer replaces its key
    /// on my lane).
    pub dir: String,
    pub seq: u64,
    /// out: the new private half until confirmed; in: the new public half.
    pub key: Option<Zeroizing<[u8; 32]>>,
    pub group_id: Option<Vec<u8>>,
    pub wait_version: Option<Version>,
    pub sent_at: Option<u64>,
    /// `sent`, `done`, `waiting`, `confirmed`, `expired`.
    pub state: String,
    pub overdue: bool,
}

impl std::fmt::Debug for RotationRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "RotationRow {{ dir: {}, seq: {}, state: {} }}",
            self.dir, self.seq, self.state
        )
    }
}

const COLS: &str = "npub, dir, seq, key, group_id, wait_version, sent_at, state, overdue";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RotationRow> {
    Ok(RotationRow {
        npub: arr32(r.get(0)?)?,
        dir: r.get(1)?,
        seq: r.get::<_, i64>(2)? as u64,
        key: match r.get::<_, Option<Vec<u8>>>(3)? {
            Some(k) => Some(Zeroizing::new(arr32(k)?)),
            None => None,
        },
        group_id: r.get(4)?,
        wait_version: r.get::<_, Option<i64>>(5)?.map(|v| v as u64),
        sent_at: r.get::<_, Option<i64>>(6)?.map(|v| v as u64),
        state: r.get(7)?,
        overdue: r.get::<_, i64>(8)? != 0,
    })
}

impl Db {
    pub fn rotations(&self) -> Result<Vec<RotationRow>> {
        let mut st = self
            .c()
            .prepare(&format!("SELECT {COLS} FROM rotation ORDER BY npub, dir"))?;
        let rows = st.query_map([], row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn rotation(&self, npub: &Npub, dir: &str) -> Result<Option<RotationRow>> {
        Ok(self
            .c()
            .query_row(
                &format!("SELECT {COLS} FROM rotation WHERE npub = ?1 AND dir = ?2"),
                params![&npub[..], dir],
                row,
            )
            .optional()?)
    }

    /// Inserts or replaces the row of `(npub, dir)`.
    pub(crate) fn put_rotation(c: &Connection, r: &RotationRow, now_secs: u64) -> Result<()> {
        c.execute(
            "INSERT INTO rotation (npub, dir, seq, key, group_id, wait_version, sent_at, state,
                 overdue, started_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)
             ON CONFLICT (npub, dir) DO UPDATE SET seq = excluded.seq, key = excluded.key,
                 group_id = excluded.group_id, wait_version = excluded.wait_version,
                 sent_at = excluded.sent_at, state = excluded.state,
                 overdue = excluded.overdue, updated_at = excluded.updated_at",
            params![
                &r.npub[..],
                &r.dir,
                r.seq as i64,
                r.key.as_ref().map(|k| k.to_vec()),
                r.group_id.as_deref(),
                r.wait_version.map(|v| v as i64),
                r.sent_at.map(|v| v as i64),
                &r.state,
                i64::from(r.overdue),
                now_secs as i64
            ],
        )?;
        Ok(())
    }

    // ---- peer_lane fields a rotation changes ----

    /// The peer's new client key on my lane; its bootstrap window ends.
    pub(crate) fn set_client_key(c: &Connection, npub: &Npub, key: &[u8; 32]) -> Result<()> {
        c.execute(
            "UPDATE peer_lane SET client_key = ?2, bootstrap_until = NULL WHERE npub = ?1",
            params![&npub[..], &key[..]],
        )?;
        Ok(())
    }

    /// My new credential for the peer's lane; the bootstrap one is gone.
    pub(crate) fn set_credential(c: &Connection, npub: &Npub, key: &[u8; 32]) -> Result<()> {
        c.execute(
            "UPDATE peer_lane SET credential = ?2, bootstrap_until = NULL WHERE npub = ?1",
            params![&npub[..], &key[..]],
        )?;
        Ok(())
    }

    /// The bootstrap window ended (its key left my list unrotated).
    pub(crate) fn end_bootstrap(c: &Connection, npub: &Npub) -> Result<()> {
        c.execute(
            "UPDATE peer_lane SET bootstrap_until = NULL WHERE npub = ?1",
            params![&npub[..]],
        )?;
        Ok(())
    }

    /// Whether another contact already has `key` on one of my lists.
    pub fn client_key_in_use(&self, key: &[u8; 32], except: &Npub) -> Result<bool> {
        Ok(self
            .c()
            .query_row(
                "SELECT 1 FROM peer_lane WHERE client_key = ?1 AND npub != ?2",
                params![&key[..], &except[..]],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// The payload of an own message, if it is of this kind.
    pub fn own_payload(
        &self,
        group: &[u8],
        app_event_id: &str,
        kind: u64,
    ) -> Result<Option<Vec<u8>>> {
        Ok(self
            .c()
            .query_row(
                "SELECT payload FROM messages WHERE group_id = ?1 AND app_event_id = ?2
                     AND direction = 'out' AND kind = ?3",
                params![group, app_event_id, kind as i64],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Whether an own message with this app event id is stored in `group`.
    pub fn has_own_message(&self, group: &[u8], app_event_id: &str) -> Result<bool> {
        Ok(self
            .c()
            .query_row(
                "SELECT 1 FROM messages WHERE group_id = ?1 AND app_event_id = ?2
                     AND direction = 'out'",
                params![group, app_event_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }
}

/// A payload waiting in `app_inbox`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxRow {
    pub group_id: Vec<u8>,
    pub app_event_id: String,
    pub author: Npub,
    pub d_tag: String,
    pub content: String,
}

impl Db {
    pub fn inbox_put(&self, r: &InboxRow, now_secs: u64) -> Result<()> {
        self.c().execute(
            "INSERT OR IGNORE INTO app_inbox (group_id, app_event_id, author, d_tag, content,
                 received_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                &r.group_id,
                &r.app_event_id,
                &r.author[..],
                &r.d_tag,
                &r.content,
                now_secs as i64
            ],
        )?;
        Ok(())
    }

    pub fn inbox(&self) -> Result<Vec<InboxRow>> {
        let mut st = self.c().prepare(
            "SELECT group_id, app_event_id, author, d_tag, content FROM app_inbox
             ORDER BY received_at, group_id, app_event_id",
        )?;
        let rows = st.query_map([], |r| {
            Ok(InboxRow {
                group_id: r.get(0)?,
                app_event_id: r.get(1)?,
                author: arr32(r.get(2)?)?,
                d_tag: r.get(3)?,
                content: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn inbox_done(&self, group_id: &[u8], app_event_id: &str) -> Result<()> {
        self.c().execute(
            "DELETE FROM app_inbox WHERE group_id = ?1 AND app_event_id = ?2",
            params![group_id, app_event_id],
        )?;
        Ok(())
    }
}

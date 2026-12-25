//! Migration 0014 (Phase 5 patch 2b): a contact's conversation, and those
//! that were before it was added again.

use rusqlite::{Connection, OptionalExtension, params};

use super::{Db, arr32};
use crate::{Npub, Result};

impl Db {
    /// The enrollment with `npub` made `group`.
    pub(crate) fn set_conversation(
        c: &Connection,
        npub: &Npub,
        group: &[u8],
        now_secs: u64,
    ) -> Result<()> {
        c.execute(
            "UPDATE conversation SET former = 1
             WHERE npub = ?1 AND former = 0 AND group_id <> ?2",
            params![&npub[..], group],
        )?;
        c.execute(
            "INSERT OR IGNORE INTO conversation (group_id, npub, since) VALUES (?1, ?2, ?3)",
            params![group, &npub[..], now_secs as i64],
        )?;
        Ok(())
    }

    /// A new enrollment with `npub` begins: `group`, our conversation so far,
    /// is only read from now on. `None`: there is none, or others are in it
    /// by now, and it is a group like any other.
    pub(crate) fn close_conversation(
        c: &Connection,
        npub: &Npub,
        group: Option<&[u8]>,
        now_secs: u64,
    ) -> Result<()> {
        if let Some(g) = group {
            c.execute(
                "INSERT INTO conversation (group_id, npub, former, since)
                 VALUES (?1, ?2, 1, ?3)
                 ON CONFLICT (group_id) DO UPDATE SET former = 1",
                params![g, &npub[..], now_secs as i64],
            )?;
        }
        c.execute(
            "DELETE FROM conversation WHERE npub = ?1 AND former = 0",
            params![&npub[..]],
        )?;
        Ok(())
    }

    pub fn conversation(&self, npub: &Npub) -> Result<Option<Vec<u8>>> {
        Ok(self
            .c()
            .query_row(
                "SELECT group_id FROM conversation WHERE npub = ?1 AND former = 0",
                params![&npub[..]],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The conversations that are only read, with whom they were.
    pub fn former_conversations(&self) -> Result<Vec<(Vec<u8>, Npub)>> {
        let mut st = self
            .c()
            .prepare("SELECT group_id, npub FROM conversation WHERE former = 1 ORDER BY since")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, arr32(r.get(1)?)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

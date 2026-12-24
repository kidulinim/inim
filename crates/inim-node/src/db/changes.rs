//! Migration 0012 (Phase 5 patch 2): own changes of groups, in the order in
//! which they take their turn among the messages; members without a copy.

use rusqlite::{OptionalExtension, Row, params};

use super::{Db, arr32};
use crate::{Npub, Result};

/// What a change does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChangeKind {
    /// Founds a group.
    Found,
    Invite,
    Remove,
    Rename,
    /// New keys for this device's leaf (the node's own business).
    Refresh,
}

impl ChangeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ChangeKind::Found => "found",
            ChangeKind::Invite => "invite",
            ChangeKind::Remove => "remove",
            ChangeKind::Rename => "rename",
            ChangeKind::Refresh => "refresh",
        }
    }

    fn of(s: &str) -> ChangeKind {
        match s {
            "found" => ChangeKind::Found,
            "invite" => ChangeKind::Invite,
            "remove" => ChangeKind::Remove,
            "refresh" => ChangeKind::Refresh,
            _ => ChangeKind::Rename,
        }
    }
}

/// How far a change got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Gathering,
    Queued,
    Engine,
    Sent,
    Applied,
    Failed,
}

impl Stage {
    fn of(s: &str) -> Stage {
        match s {
            "gathering" => Stage::Gathering,
            "engine" => Stage::Engine,
            "sent" => Stage::Sent,
            "applied" => Stage::Applied,
            "failed" => Stage::Failed,
            _ => Stage::Queued,
        }
    }
}

/// One row of `changes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRow {
    pub id: u64,
    /// `None`: a group to be founded.
    pub group_id: Option<Vec<u8>>,
    pub kind: ChangeKind,
    pub name: Option<String>,
    pub auto: bool,
    pub after_seq: Option<i64>,
    pub stage: Stage,
    pub reason: Option<String>,
    pub intent: Option<Vec<u8>>,
    pub wire_id: Option<[u8; 32]>,
    pub known: Option<Vec<u8>>,
    /// Seconds.
    pub made_at: u64,
    pub updated_at: u64,
}

/// One member a change is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeMember {
    pub npub: Npub,
    pub admin: bool,
    pub kp: Option<Vec<u8>>,
}

const COLUMNS: &str = "id, group_id, kind, name, auto, after_seq, state, reason, intent, wire_id,
    known, made_at, updated_at";

fn row(r: &Row<'_>) -> rusqlite::Result<ChangeRow> {
    Ok(ChangeRow {
        id: r.get::<_, i64>(0)? as u64,
        group_id: r.get(1)?,
        kind: ChangeKind::of(&r.get::<_, String>(2)?),
        name: r.get(3)?,
        auto: r.get(4)?,
        after_seq: r.get(5)?,
        stage: Stage::of(&r.get::<_, String>(6)?),
        reason: r.get(7)?,
        intent: r.get(8)?,
        wire_id: r.get::<_, Option<Vec<u8>>>(9)?.map(arr32).transpose()?,
        known: r.get(10)?,
        made_at: r.get::<_, i64>(11)? as u64,
        updated_at: r.get::<_, i64>(12)? as u64,
    })
}

impl Db {
    /// Stores a change that still has KeyPackages to gather.
    pub fn new_change(
        &self,
        kind: ChangeKind,
        group: Option<&[u8]>,
        name: Option<&str>,
        auto: bool,
        members: &[ChangeMember],
        now_secs: u64,
    ) -> Result<u64> {
        let tx = self.c().unchecked_transaction()?;
        tx.execute(
            "INSERT INTO changes (group_id, kind, name, auto, state, made_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'gathering', ?5, ?5)",
            params![group, kind.as_str(), name, auto, now_secs as i64],
        )?;
        let id = tx.last_insert_rowid();
        for m in members {
            tx.execute(
                "INSERT OR REPLACE INTO change_members (change_id, npub, admin, kp)
                 VALUES (?1, ?2, ?3, ?4)",
                params![id, &m.npub[..], m.admin, m.kp],
            )?;
        }
        tx.commit()?;
        Ok(id as u64)
    }

    /// The change takes its place in the queue of its group: behind every
    /// message written so far, or, `first`, ahead of those that wait.
    pub fn queue_change(&self, id: u64, first: bool, now_secs: u64) -> Result<()> {
        self.c().execute(
            "UPDATE changes SET state = 'queued', reason = NULL, intent = NULL, updated_at = ?3,
                 after_seq = CASE WHEN ?2 THEN 0 ELSE
                     (SELECT coalesce(max(seq), 0) FROM messages) END,
                 place = (SELECT coalesce(max(place), 0) + 1 FROM changes)
             WHERE id = ?1",
            params![id as i64, first, now_secs as i64],
        )?;
        Ok(())
    }

    /// Back into the queue at the place it had.
    pub fn requeue_change(&self, id: u64) -> Result<()> {
        self.c().execute(
            "UPDATE changes SET state = 'queued', intent = NULL WHERE id = ?1",
            params![id as i64],
        )?;
        Ok(())
    }

    pub fn change(&self, id: u64) -> Result<Option<ChangeRow>> {
        Ok(self
            .c()
            .query_row(
                &format!("SELECT {COLUMNS} FROM changes WHERE id = ?1"),
                params![id as i64],
                row,
            )
            .optional()?)
    }

    /// The change on its way as the commit `wire_id`, or that was applied
    /// with it.
    pub fn change_by_wire(&self, wire_id: &[u8]) -> Result<Option<ChangeRow>> {
        Ok(self
            .c()
            .query_row(
                &format!("SELECT {COLUMNS} FROM changes WHERE wire_id = ?1"),
                params![wire_id],
                row,
            )
            .optional()?)
    }

    /// The change the engine keeps as `intent`.
    pub fn change_by_intent(&self, group: &[u8], intent: &[u8]) -> Result<Option<ChangeRow>> {
        Ok(self
            .c()
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM changes INDEXED BY changes_open
                     WHERE group_id = ?1 AND intent = ?2
                       AND state IN ('gathering', 'queued', 'engine', 'sent')"
                ),
                params![group, intent],
                row,
            )
            .optional()?)
    }

    /// Every change, the oldest first; `all`: also those that ended.
    pub fn changes(&self, all: bool) -> Result<Vec<ChangeRow>> {
        let mut st = self.c().prepare(&format!(
            "SELECT {COLUMNS} FROM changes
             WHERE ?1 OR state NOT IN ('applied', 'failed') ORDER BY id"
        ))?;
        let rows = st.query_map(params![all], row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The next change of `group` that waits for its turn.
    pub fn next_change(&self, group: &[u8]) -> Result<Option<ChangeRow>> {
        Ok(self
            .c()
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM changes
                     WHERE group_id = ?1 AND state = 'queued' ORDER BY place LIMIT 1"
                ),
                params![group],
                row,
            )
            .optional()?)
    }

    /// Whether a change of `group` is under way.
    pub fn open_change(&self, group: &[u8]) -> Result<bool> {
        Ok(self
            .c()
            .query_row(
                "SELECT 1 FROM changes
                 WHERE group_id = ?1 AND state IN ('gathering', 'queued', 'engine', 'sent')
                 LIMIT 1",
                params![group],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// The groups with changes that wait for their turn.
    pub fn change_groups(&self) -> Result<Vec<Vec<u8>>> {
        let mut st = self.c().prepare(
            "SELECT DISTINCT group_id FROM changes
             WHERE state = 'queued' AND group_id IS NOT NULL",
        )?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The entries of the engine's queue my changes of `group` wait as.
    pub fn change_intents(&self, group: &[u8]) -> Result<Vec<Vec<u8>>> {
        let mut st = self.c().prepare_cached(
            "SELECT intent FROM changes
             WHERE group_id = ?1 AND state = 'engine' AND intent IS NOT NULL",
        )?;
        let rows = st.query_map(params![group], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn change_members(&self, id: u64) -> Result<Vec<ChangeMember>> {
        let mut st = self
            .c()
            .prepare("SELECT npub, admin, kp FROM change_members WHERE change_id = ?1")?;
        let rows = st.query_map(params![id as i64], |r| {
            Ok(ChangeMember {
                npub: arr32(r.get(0)?)?,
                admin: r.get(1)?,
                kp: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn set_member_kp(&self, id: u64, npub: &Npub, kp: &[u8]) -> Result<bool> {
        Ok(self.c().execute(
            "UPDATE change_members SET kp = ?3 WHERE change_id = ?1 AND npub = ?2",
            params![id as i64, &npub[..], kp],
        )? == 1)
    }

    /// Whether another change of mine has this KeyPackage.
    pub fn kp_taken(&self, id: u64, npub: &Npub, kp: &[u8]) -> Result<bool> {
        Ok(self
            .c()
            .query_row(
                "SELECT 1 FROM change_members WHERE change_id <> ?1 AND npub = ?2 AND kp = ?3",
                params![id as i64, &npub[..], kp],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn drop_change_member(&self, id: u64, npub: &Npub) -> Result<()> {
        self.c().execute(
            "DELETE FROM change_members WHERE change_id = ?1 AND npub = ?2",
            params![id as i64, &npub[..]],
        )?;
        Ok(())
    }

    /// The members of `id` whose KeyPackage is not here become an invitation
    /// of their own, to `group` (the group a founding made; `None`: the
    /// change's own). `None`: there are none.
    pub fn split_change(
        &self,
        id: u64,
        group: Option<&[u8]>,
        now_secs: u64,
    ) -> Result<Option<u64>> {
        let tx = self.c().unchecked_transaction()?;
        let n: i64 = tx.query_row(
            "SELECT count(*) FROM change_members WHERE change_id = ?1 AND kp IS NULL",
            params![id as i64],
            |r| r.get(0),
        )?;
        if n == 0 {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO changes (group_id, kind, auto, state, made_at, updated_at)
             SELECT coalesce(?2, group_id), 'invite', auto, 'gathering', made_at, ?3
             FROM changes WHERE id = ?1",
            params![id as i64, group, now_secs as i64],
        )?;
        let new = tx.last_insert_rowid();
        tx.execute(
            "UPDATE change_members SET change_id = ?2 WHERE change_id = ?1 AND kp IS NULL",
            params![id as i64, new],
        )?;
        tx.commit()?;
        Ok(Some(new as u64))
    }

    /// The engine keeps the change (`None`: under a name not known yet).
    pub fn set_change_engine(&self, id: u64, intent: Option<&[u8]>, now_secs: u64) -> Result<()> {
        self.c().execute(
            "UPDATE changes SET state = 'engine', reason = NULL, intent = ?2, updated_at = ?3
             WHERE id = ?1",
            params![id as i64, intent, now_secs as i64],
        )?;
        Ok(())
    }

    /// Its commit is made. `false`: that was known.
    pub fn set_change_sent(&self, id: u64, wire_id: &[u8; 32], now_secs: u64) -> Result<bool> {
        Ok(self.c().execute(
            "UPDATE changes SET state = 'sent', reason = NULL, intent = NULL, wire_id = ?2,
                 updated_at = ?3
             WHERE id = ?1 AND (state NOT IN ('sent', 'applied') OR wire_id IS NOT ?2)",
            params![id as i64, &wire_id[..], now_secs as i64],
        )? == 1)
    }

    /// The change ended: applied, or failed for `reason`. `false`: it had.
    pub fn end_change(&self, id: u64, reason: Option<&str>, now_secs: u64) -> Result<bool> {
        Ok(self.c().execute(
            "UPDATE changes SET state = CASE WHEN ?2 IS NULL THEN 'applied' ELSE 'failed' END,
                 reason = ?2, intent = NULL, known = NULL, updated_at = ?3
             WHERE id = ?1 AND NOT (state = 'failed' OR (state = 'applied' AND ?2 IS NULL))",
            params![id as i64, reason, now_secs as i64],
        )? == 1)
    }

    /// The founding `id` begins: `known` are the groups there are.
    pub fn set_change_known(&self, id: u64, known: &[u8], now_secs: u64) -> Result<()> {
        self.c().execute(
            "UPDATE changes SET known = ?2, updated_at = ?3 WHERE id = ?1",
            params![id as i64, known, now_secs as i64],
        )?;
        Ok(())
    }

    /// The group the founding `id` made.
    pub fn set_change_group(&self, id: u64, group: &[u8], now_secs: u64) -> Result<()> {
        self.c().execute(
            "UPDATE changes SET group_id = ?2, updated_at = ?3 WHERE id = ?1",
            params![id as i64, group, now_secs as i64],
        )?;
        Ok(())
    }

    pub fn delete_change(&self, id: u64) -> Result<()> {
        let tx = self.c().unchecked_transaction()?;
        tx.execute(
            "DELETE FROM change_members WHERE change_id = ?1",
            params![id as i64],
        )?;
        tx.execute("DELETE FROM changes WHERE id = ?1", params![id as i64])?;
        tx.commit()?;
        Ok(())
    }

    /// Forgets the changes that ended before `before` (seconds).
    pub fn prune_changes(&self, before: u64) -> Result<usize> {
        Ok(self.c().execute(
            "DELETE FROM changes WHERE state IN ('applied', 'failed') AND updated_at < ?1",
            params![before as i64],
        )?)
    }

    /// Whether the node itself invited `npub` to `group` anew already, and
    /// remembers it.
    pub fn invited_anew(&self, group: &[u8], npub: &Npub) -> Result<bool> {
        Ok(self
            .c()
            .query_row(
                "SELECT 1 FROM changes c JOIN change_members m ON m.change_id = c.id
                 WHERE c.group_id = ?1 AND c.kind = 'invite' AND c.auto = 1 AND m.npub = ?2",
                params![group, &npub[..]],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Whether an invitation of `npub` to `group` is under way.
    pub fn being_invited(&self, group: &[u8], npub: &Npub) -> Result<bool> {
        Ok(self
            .c()
            .query_row(
                "SELECT 1 FROM changes c JOIN change_members m ON m.change_id = c.id
                 WHERE c.group_id = ?1 AND c.kind = 'invite' AND m.npub = ?2
                   AND c.state IN ('gathering', 'queued', 'engine', 'sent')",
                params![group, &npub[..]],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Whom I am inviting to `group` with a change that is made already, or
    /// with the engine.
    pub fn members_under_way(&self, group: &[u8]) -> Result<Vec<Npub>> {
        let mut st = self.c().prepare_cached(
            "SELECT m.npub FROM changes c JOIN change_members m ON m.change_id = c.id
             WHERE c.group_id = ?1 AND c.kind = 'invite' AND c.state IN ('engine', 'sent')",
        )?;
        let rows = st.query_map(params![group], |r| arr32(r.get(0)?))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Whom I asked to remove from `group` before the row `seq` of
    /// `messages`, written at `written` (seconds), and have not invited since:
    /// with changes under way, or (`true`) that failed after it was written.
    pub fn removed_before(
        &self,
        group: &[u8],
        seq: i64,
        written: u64,
    ) -> Result<Vec<(Npub, bool)>> {
        let mut st = self.c().prepare_cached(
            "SELECT m.npub, c.state = 'failed' FROM changes c
                 JOIN change_members m ON m.change_id = c.id
             WHERE c.group_id = ?1 AND c.kind = 'remove' AND c.after_seq < ?2
               AND (c.state IN ('queued', 'engine', 'sent')
                    OR (c.state = 'failed' AND c.updated_at >= ?3))
               AND NOT EXISTS (SELECT 1 FROM changes i
                    JOIN change_members n ON n.change_id = i.id
                    WHERE i.group_id = c.group_id AND i.kind = 'invite'
                      AND n.npub = m.npub AND i.place > c.place)",
        )?;
        let rows = st.query_map(params![group, seq, written as i64], |r| {
            Ok((arr32(r.get(0)?)?, r.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    // ---- members without a copy ----

    pub fn set_without_copy(&self, group: &[u8], npub: &Npub, now_secs: u64) -> Result<()> {
        self.c().execute(
            "INSERT OR IGNORE INTO without_copy (group_id, npub, since) VALUES (?1, ?2, ?3)",
            params![group, &npub[..], now_secs as i64],
        )?;
        Ok(())
    }

    /// `npub` has a copy of `group`, or is to get one.
    pub fn clear_without_copy(&self, group: &[u8], npub: &Npub) -> Result<bool> {
        Ok(self.c().execute(
            "DELETE FROM without_copy WHERE group_id = ?1 AND npub = ?2",
            params![group, &npub[..]],
        )? == 1)
    }

    pub fn all_without_copy(&self) -> Result<Vec<(Vec<u8>, Npub)>> {
        let mut st = self
            .c()
            .prepare("SELECT group_id, npub FROM without_copy")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, arr32(r.get(1)?)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

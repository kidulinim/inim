//! Migration 0017 (Phase 5 patch P5.4): what went through a group, who is no
//! longer in it, and the members whose copy of it and mine do not come
//! together.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{OptionalExtension, params};

use super::Db;
use crate::node::RiftKind;
use crate::{Npub, Result};

/// What a frame of the log is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Logged {
    /// Not opened (yet).
    Unopened,
    /// Made in this epoch and state of the group. `app`: a message, else a
    /// change of the group or the proposal of one. `content`: the engine's
    /// name for it, if it is not mine.
    Opened {
        app: bool,
        epoch: u64,
        state: [u8; 8],
        content: Option<[u8; 32]>,
    },
}

/// A frame of one epoch, as it takes part in a comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogEntry {
    pub id: [u8; 16],
    pub epoch: u64,
    pub app: bool,
    /// Its bytes are kept.
    pub kept: bool,
    /// Its place in the log.
    pub no: u64,
}

/// A frame that can be passed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFrame {
    pub wire: [u8; 32],
    pub epoch: u64,
    pub body: Vec<u8>,
}

/// A change of a group: the epoch and state it was made in, and the name the
/// engine has for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogChange {
    pub epoch: u64,
    pub state: [u8; 8],
    pub name: Vec<u8>,
}

/// How much of the group log is kept.
#[derive(Debug, Clone, Copy)]
pub struct Keep {
    /// Messages that came before this (s) go, …
    pub messages_since: u64,
    /// … changes that came before this, …
    pub changes_since: u64,
    /// … and of each group the oldest beyond so many messages, …
    pub messages: u32,
    /// … so many changes, …
    pub changes: u32,
    /// … and so many bytes.
    pub bytes: u64,
    /// So many epochs are known of longer than the rest.
    pub way: u64,
}

/// A member whose copy of a group and mine will not come together by
/// themselves (`group_rift`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RiftRow {
    pub npub: Npub,
    pub kind: RiftKind,
    pub common: Option<u64>,
    pub leads: bool,
}

fn id16(v: Vec<u8>) -> rusqlite::Result<[u8; 16]> {
    v.try_into().map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Blob,
            "not 16 bytes".into(),
        )
    })
}

impl Db {
    /// Keeps a group message as it came or went. `false`: it is there.
    pub(crate) fn log_put(
        &self,
        group: &[u8],
        wire: &[u8; 32],
        what: &Logged,
        body: Option<&[u8]>,
        out: bool,
        now_s: u64,
    ) -> Result<bool> {
        let (code, epoch, state, content) = fields(what);
        Ok(self
            .c()
            .prepare_cached(
                "INSERT OR IGNORE INTO group_log
                     (group_id, id, wire_id, what, epoch, state, content, body, out, at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?
            .execute(params![
                group,
                &wire[..16],
                &wire[..],
                code,
                epoch,
                state,
                content,
                body,
                out,
                now_s as i64
            ])?
            == 1)
    }

    /// One that was not opened is now, or never will be (`None`): then its
    /// bytes are of no use to anybody.
    pub(crate) fn log_opened(&self, wire: &[u8; 32], what: Option<&Logged>) -> Result<bool> {
        let n = match what.map(fields) {
            Some((code, epoch, state, content)) => self
                .c()
                .prepare_cached(
                    "UPDATE group_log SET what = ?2, epoch = ?3, state = ?4, content = ?5
                     WHERE id = ?1 AND wire_id = ?6 AND what = 0",
                )?
                .execute(params![&wire[..16], code, epoch, state, content, &wire[..]])?,
            None => self
                .c()
                .prepare_cached(
                    "UPDATE group_log SET body = NULL
                     WHERE id = ?1 AND wire_id = ?2 AND what = 0",
                )?
                .execute(params![&wire[..16], &wire[..]])?,
        };
        Ok(n > 0)
    }

    pub fn log_has(&self, group: &[u8], id: &[u8; 16]) -> Result<bool> {
        Ok(self
            .c()
            .prepare_cached("SELECT 1 FROM group_log WHERE group_id = ?1 AND id = ?2")?
            .exists(params![group, &id[..]])?)
    }

    /// The frames of `group` made in `from` and later, by epoch and id. One
    /// of mine that never left is not among them.
    pub fn log_from(&self, group: &[u8], from: u64) -> Result<Vec<LogEntry>> {
        let mut st = self.c().prepare_cached(
            "SELECT id, epoch, what, body IS NOT NULL, no FROM group_log
             WHERE group_id = ?1 AND epoch >= ?2 AND out = 1 ORDER BY epoch, id",
        )?;
        let rows = st.query_map(params![group, from as i64], |r| {
            Ok(LogEntry {
                id: id16(r.get(0)?)?,
                epoch: r.get::<_, i64>(1)? as u64,
                app: r.get::<_, i64>(2)? == 1,
                kept: r.get(3)?,
                no: r.get::<_, i64>(4)? as u64,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The newest `n` frames of `group` that were not opened.
    pub(crate) fn log_unopened(&self, group: &[u8], n: usize) -> Result<Vec<[u8; 16]>> {
        let mut st = self.c().prepare_cached(
            "SELECT id FROM group_log WHERE group_id = ?1 AND what = 0
             ORDER BY no DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![group, n as i64], |r| id16(r.get(0)?))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Every frame that may still be opened, with its group.
    pub(crate) fn log_waiting(&self) -> Result<Vec<([u8; 32], Vec<u8>)>> {
        let mut st = self.c().prepare(
            "SELECT wire_id, group_id FROM group_log WHERE what = 0 AND body IS NOT NULL",
        )?;
        let rows = st.query_map([], |r| Ok((super::arr32(r.get(0)?)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Those of the frames `wires` of `group` that were not opened and are
    /// kept, in the order in which they came.
    pub(crate) fn log_kept(
        &self,
        group: &[u8],
        wires: &BTreeSet<Vec<u8>>,
    ) -> Result<Vec<([u8; 32], Vec<u8>)>> {
        let mut st = self.c().prepare_cached(
            "SELECT no, wire_id, body FROM group_log
             WHERE group_id = ?1 AND id = ?2 AND wire_id = ?3 AND what = 0
                 AND body IS NOT NULL",
        )?;
        let mut out = BTreeMap::new();
        for w in wires.iter().filter(|w| w.len() == 32) {
            let row = st
                .query_row(params![group, &w[..16], w], |r| {
                    Ok((r.get::<_, i64>(0)?, (super::arr32(r.get(1)?)?, r.get(2)?)))
                })
                .optional()?;
            out.extend(row);
        }
        Ok(out.into_values().collect())
    }

    /// Mine that have not left for anybody.
    pub(crate) fn log_inside(&self) -> Result<Vec<[u8; 32]>> {
        let mut st = self
            .c()
            .prepare("SELECT wire_id FROM group_log WHERE out = 0")?;
        let rows = st.query_map([], |r| super::arr32(r.get(0)?))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// It leaves.
    pub(crate) fn log_goes(&self, wire: &[u8; 32]) -> Result<()> {
        self.c()
            .prepare_cached("UPDATE group_log SET out = 1 WHERE wire_id = ?1 AND out = 0")?
            .execute(params![&wire[..]])?;
        Ok(())
    }

    /// A frame of `group` that was opened, if it is kept.
    pub(crate) fn log_body(&self, group: &[u8], id: &[u8; 16]) -> Result<Option<LogFrame>> {
        Ok(self
            .c()
            .prepare_cached(
                "SELECT wire_id, epoch, body FROM group_log
                 WHERE group_id = ?1 AND id = ?2 AND what > 0 AND out = 1 AND body IS NOT NULL",
            )?
            .query_row(params![group, &id[..]], |r| {
                Ok(LogFrame {
                    wire: super::arr32(r.get(0)?)?,
                    epoch: r.get::<_, i64>(1)? as u64,
                    body: r.get(2)?,
                })
            })
            .optional()?)
    }

    /// The changes of `group` made in `from` and later.
    pub(crate) fn log_changes(&self, group: &[u8], from: u64) -> Result<Vec<LogChange>> {
        let mut st = self.c().prepare_cached(
            "SELECT epoch, state, coalesce(content, wire_id) FROM group_log
             WHERE group_id = ?1 AND epoch >= ?2 AND what = 2 ORDER BY epoch",
        )?;
        let rows = st.query_map(params![group, from as i64], |r| {
            let state: Vec<u8> = r.get(1)?;
            Ok(LogChange {
                epoch: r.get::<_, i64>(0)? as u64,
                state: state.try_into().unwrap_or_default(),
                name: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The bytes of `wire` are given to nobody any more; nothing is left of
    /// one that never went out.
    pub(crate) fn log_withdraw(&self, wire: &[u8; 32]) -> Result<()> {
        self.c().execute(
            "DELETE FROM group_log WHERE wire_id = ?1 AND out = 0",
            params![&wire[..]],
        )?;
        self.c().execute(
            "UPDATE group_log SET body = NULL WHERE wire_id = ?1",
            params![&wire[..]],
        )?;
        Ok(())
    }

    /// `author` withdrew the message with the transport id `wire`: if it is
    /// its own, nobody gets it from here.
    pub(crate) fn withdrawn_by(&self, author: &Npub, wire: &[u8]) -> Result<bool> {
        Ok(self.c().execute(
            "UPDATE group_log SET body = NULL WHERE wire_id = ?1 AND EXISTS (
                 SELECT 1 FROM messages m WHERE m.wire_id = ?1
                     AND m.direction = 'in' AND m.author = ?2)",
            params![wire, &author[..]],
        )? > 0)
    }

    /// The groups that have a log.
    pub(crate) fn logged_groups(&self) -> Result<Vec<Vec<u8>>> {
        let mut st = self
            .c()
            .prepare("SELECT DISTINCT group_id FROM group_log")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Lets the bytes of what is too old or too much go, and forgets what is
    /// of no use to a comparison any more: made before the epoch `from`
    /// (`None`: whatever it was made in), or never opened. An id goes only
    /// when its bytes have: whoever forgets an id sooner than others asks
    /// for the frame again, and nothing would ever end. That there was a
    /// change is known `keep.way` epochs longer: by the changes a copy of
    /// the group knows the way it came.
    pub(crate) fn log_prune(&self, group: &[u8], from: Option<u64>, keep: &Keep) -> Result<usize> {
        let tx = self.c().unchecked_transaction()?;
        let mut n = tx.execute(
            "UPDATE group_log SET body = NULL WHERE no IN (
                 SELECT no FROM (
                     SELECT no, what, at,
                         count(*) OVER (PARTITION BY what = 2 ORDER BY no DESC) AS nth,
                         sum(length(body)) OVER (ORDER BY what = 2 DESC, no DESC) AS total
                     FROM group_log WHERE group_id = ?1 AND body IS NOT NULL AND out = 1
                 ) WHERE total > ?6
                     OR (what = 2 AND (at < ?3 OR nth > ?5))
                     OR (what < 2 AND (at < ?2 OR nth > ?4)))",
            params![
                group,
                keep.messages_since as i64,
                keep.changes_since as i64,
                keep.messages,
                keep.changes,
                keep.bytes as i64
            ],
        )?;
        n += tx.execute(
            "DELETE FROM group_log WHERE group_id = ?1 AND at < ?2
                 AND ((body IS NULL AND (epoch IS NULL
                         OR epoch < CASE what WHEN 2 THEN ?4 ELSE ?3 END)) OR out = 0)",
            params![
                group,
                keep.messages_since as i64,
                from.map_or(i64::MAX, |f| f as i64),
                from.map_or(i64::MAX, |f| f.saturating_sub(keep.way) as i64)
            ],
        )?;
        tx.commit()?;
        Ok(n)
    }

    // ---- who left ----

    pub(crate) fn put_left(&self, group: &[u8], npub: &Npub, epoch: u64) -> Result<()> {
        self.c().execute(
            "INSERT INTO group_left (group_id, npub, epoch) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET epoch = ?3",
            params![group, &npub[..], epoch as i64],
        )?;
        Ok(())
    }

    /// The first epoch of `group` without `npub`, who was in it.
    pub fn left_at(&self, group: &[u8], npub: &Npub) -> Result<Option<u64>> {
        Ok(self
            .c()
            .query_row(
                "SELECT epoch FROM group_left WHERE group_id = ?1 AND npub = ?2",
                params![group, &npub[..]],
                |r| Ok(r.get::<_, i64>(0)? as u64),
            )
            .optional()?)
    }

    // ---- rifts ----

    /// `false`: the same was stored.
    pub(crate) fn put_rift(&self, group: &[u8], r: &RiftRow, now_s: u64) -> Result<bool> {
        Ok(self.c().execute(
            "INSERT INTO group_rift (group_id, npub, kind, common, leads, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT DO UPDATE SET kind = ?3, common = ?4, leads = ?5, at = ?6
                 WHERE kind <> ?3 OR leads <> ?5 OR common IS NOT ?4",
            params![
                group,
                &r.npub[..],
                r.kind.as_str(),
                r.common.map(|c| c as i64),
                r.leads,
                now_s as i64
            ],
        )? > 0)
    }

    /// The rifts of `group`.
    pub fn rifts(&self, group: &[u8]) -> Result<Vec<RiftRow>> {
        let mut st = self.c().prepare_cached(
            "SELECT npub, kind, common, leads FROM group_rift WHERE group_id = ?1 ORDER BY npub",
        )?;
        let rows = st.query_map(params![group], |r| {
            let kind: String = r.get(1)?;
            Ok(RiftRow {
                npub: super::arr32(r.get(0)?)?,
                kind: RiftKind::of(&kind),
                common: r.get::<_, Option<i64>>(2)?.map(|c| c as u64),
                leads: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Since when, in seconds, the last one of them is listed.
    pub(crate) fn rift_since(&self, group: &[u8]) -> Result<Option<u64>> {
        Ok(self.c().query_row(
            "SELECT max(at) FROM group_rift WHERE group_id = ?1",
            params![group],
            |r| Ok(r.get::<_, Option<i64>>(0)?.map(|t| t as u64)),
        )?)
    }

    /// The rift of `group` with `npub` (all of them: `None`) is no more.
    pub(crate) fn drop_rift(&self, group: &[u8], npub: Option<&Npub>) -> Result<usize> {
        Ok(self.c().execute(
            "DELETE FROM group_rift WHERE group_id = ?1 AND (?2 IS NULL OR npub = ?2)",
            params![group, npub.map(|n| &n[..])],
        )?)
    }
}

type Fields<'a> = (i64, Option<i64>, Option<&'a [u8]>, Option<&'a [u8]>);

fn fields(what: &Logged) -> Fields<'_> {
    match what {
        Logged::Unopened => (0, None, None, None),
        Logged::Opened {
            app,
            epoch,
            state,
            content,
        } => (
            if *app { 1 } else { 2 },
            Some(*epoch as i64),
            Some(&state[..]),
            content.as_ref().map(|c| &c[..]),
        ),
    }
}

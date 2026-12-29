//! Migration 0020 (Phase 5 patch P5.5): how far the user has read each group,
//! and which authors are still to be told.

use rusqlite::{OptionalExtension, params};

use super::{Db, MessageRow, Told, arr32};
use crate::node::{DeliveryState, NodeEvent};
use crate::profile::INIM_APP_KIND;
use crate::{Npub, Result};

/// `settings`: whether contacts are told what was read.
const SETTING: &str = "read_receipts";

/// Messages of one author in one group that it is to be told of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Untold {
    pub group_id: Vec<u8>,
    /// Their app event ids, the oldest first.
    pub ids: Vec<String>,
    /// The place of the last of them; `None`: there are no more.
    pub goes_on: Option<i64>,
}

impl Db {
    // ---- whom it is told ----

    /// Whether contacts are told what was read, and those for whom it is
    /// otherwise.
    pub fn read_policy(&self) -> Result<(bool, Vec<(Npub, bool)>)> {
        let all: Option<String> = self
            .c()
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![SETTING],
                |r| r.get(0),
            )
            .optional()?;
        let mut st = self
            .c()
            .prepare("SELECT npub, told FROM read_policy ORDER BY npub")?;
        let rows = st.query_map([], |r| Ok((arr32(r.get(0)?)?, r.get(1)?)))?;
        Ok((
            all.as_deref() == Some("true"),
            rows.collect::<rusqlite::Result<Vec<_>>>()?,
        ))
    }

    /// Whether `npub` is told what was read of its messages.
    pub fn told_what_is_read(&self, npub: &Npub) -> Result<bool> {
        let own: Option<bool> = self
            .c()
            .query_row(
                "SELECT told FROM read_policy WHERE npub = ?1",
                params![&npub[..]],
                |r| r.get(0),
            )
            .optional()?;
        match own {
            Some(t) => Ok(t),
            None => Ok(self.read_policy()?.0),
        }
    }

    /// For all (`None`) or one contact; for one, `None` is as for all. Who is
    /// not told any more is not told either what was read before.
    pub(crate) fn set_read_policy(
        &self,
        npub: Option<&Npub>,
        told: Option<bool>,
        now_secs: u64,
    ) -> Result<()> {
        let tx = self.c().unchecked_transaction()?;
        match (npub, told) {
            (None, t) => {
                tx.execute(
                    "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT (key) DO UPDATE SET value = excluded.value,
                         updated_at = excluded.updated_at",
                    params![
                        SETTING,
                        if t == Some(true) { "true" } else { "false" },
                        now_secs as i64
                    ],
                )?;
            }
            (Some(n), Some(t)) => {
                tx.execute(
                    "INSERT INTO read_policy (npub, told) VALUES (?1, ?2)
                     ON CONFLICT (npub) DO UPDATE SET told = excluded.told",
                    params![&n[..], t],
                )?;
            }
            (Some(n), None) => {
                tx.execute("DELETE FROM read_policy WHERE npub = ?1", params![&n[..]])?;
            }
        }
        for n in self.untold_authors()? {
            if !self.told_what_is_read(&n)? {
                tx.execute("DELETE FROM read_untold WHERE author = ?1", params![&n[..]])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // ---- what was read ----

    /// The place of a message in its group.
    pub(crate) fn place_of(&self, group: &[u8], app_event_id: &str) -> Result<Option<i64>> {
        Ok(self
            .c()
            .query_row(
                "SELECT seq FROM messages WHERE group_id = ?1 AND app_event_id = ?2",
                params![group, app_event_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The place up to which `group` was read: what came after it is unread
    /// (0: nothing was).
    pub fn read_to(&self, group: &[u8]) -> Result<i64> {
        Ok(self
            .c()
            .query_row(
                "SELECT seq FROM read_to WHERE group_id = ?1",
                params![group],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0))
    }

    /// The messages that came to `group` and were not read, the oldest first
    /// (not INIM's own payloads).
    pub fn unread(&self, group: &[u8]) -> Result<Vec<String>> {
        let mut st = self.c().prepare_cached(
            "SELECT app_event_id FROM messages
             WHERE group_id = ?1 AND seq > ?2 AND direction = 'in' AND kind <> ?3
             ORDER BY seq",
        )?;
        let rows = st.query_map(
            params![group, self.read_to(group)?, INIM_APP_KIND as i64],
            |r| r.get(0),
        )?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Everything that came to `group` up to the place `seq` was read; of
    /// that, what is new is noted for the authors `tell` says yes to. How many
    /// messages were read now.
    pub(crate) fn mark_read(
        &self,
        group: &[u8],
        seq: i64,
        tell: &dyn Fn(&Npub) -> Result<bool>,
    ) -> Result<u64> {
        let before = self.read_to(group)?;
        if seq <= before {
            return Ok(0);
        }
        let new: Vec<(Npub, u64)> = {
            let mut st = self.c().prepare(
                "SELECT author, count(*) FROM messages
                 WHERE group_id = ?1 AND seq > ?2 AND seq <= ?3 AND direction = 'in'
                   AND kind <> ?4
                 GROUP BY author",
            )?;
            let rows = st.query_map(params![group, before, seq, INIM_APP_KIND as i64], |r| {
                Ok((arr32(r.get(0)?)?, r.get::<_, i64>(1)? as u64))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let tx = self.c().unchecked_transaction()?;
        tx.execute(
            "INSERT INTO read_to (group_id, seq) VALUES (?1, ?2)
             ON CONFLICT (group_id) DO UPDATE SET seq = excluded.seq",
            params![group, seq],
        )?;
        for (author, _) in &new {
            if tell(author)? {
                tx.execute(
                    "INSERT INTO read_untold (author, group_id, after, upto)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (author, group_id) DO UPDATE SET upto = excluded.upto",
                    params![&author[..], group, before, seq],
                )?;
            } else {
                tx.execute(
                    "DELETE FROM read_untold WHERE author = ?1 AND group_id = ?2",
                    params![&author[..], group],
                )?;
            }
        }
        tx.commit()?;
        Ok(new.iter().map(|(_, n)| n).sum())
    }

    // ---- what is to be told ----

    pub(crate) fn untold_authors(&self) -> Result<Vec<Npub>> {
        let mut st = self
            .c()
            .prepare("SELECT DISTINCT author FROM read_untold ORDER BY author")?;
        let rows = st.query_map([], |r| arr32(r.get(0)?))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// `author` cannot be told, or does not want to be any more.
    pub(crate) fn forget_untold(&self, author: &Npub) -> Result<()> {
        self.c().execute(
            "DELETE FROM read_untold WHERE author = ?1",
            params![&author[..]],
        )?;
        Ok(())
    }

    /// The first of what `author` is to be told, `max` messages of one group
    /// at most.
    pub(crate) fn next_untold(&self, author: &Npub, max: usize) -> Result<Option<Untold>> {
        loop {
            let row: Option<(Vec<u8>, i64, i64)> = self
                .c()
                .query_row(
                    "SELECT group_id, after, upto FROM read_untold WHERE author = ?1
                     ORDER BY group_id LIMIT 1",
                    params![&author[..]],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((group_id, after, upto)) = row else {
                return Ok(None);
            };
            let found: Vec<(i64, String)> = {
                let mut st = self.c().prepare(
                    "SELECT seq, app_event_id FROM messages
                     WHERE group_id = ?1 AND author = ?2 AND seq > ?3 AND seq <= ?4
                       AND direction = 'in' AND kind <> ?5
                     ORDER BY seq LIMIT ?6",
                )?;
                let rows = st.query_map(
                    params![
                        &group_id,
                        &author[..],
                        after,
                        upto,
                        INIM_APP_KIND as i64,
                        max as i64
                    ],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            let Some(last) = found.last().map(|(s, _)| *s) else {
                self.c().execute(
                    "DELETE FROM read_untold WHERE author = ?1 AND group_id = ?2",
                    params![&author[..], &group_id],
                )?;
                continue;
            };
            return Ok(Some(Untold {
                group_id,
                goes_on: (found.len() == max).then_some(last),
                ids: found.into_iter().map(|(_, a)| a).collect(),
            }));
        }
    }

    /// The receipt `own` for what `of` names is written, a message for
    /// `author` that waits to be sent; what it names is not to be told again.
    pub(crate) fn put_receipt(
        &self,
        author: &Npub,
        own: &MessageRow,
        of: &Untold,
        now_secs: u64,
    ) -> Result<()> {
        let tx = self.c().unchecked_transaction()?;
        self.insert_own(own, now_secs)?;
        tx.execute(
            "INSERT INTO read_receipt (npub, group_id, app_event_id) VALUES (?1, ?2, ?3)
             ON CONFLICT (npub) DO UPDATE SET group_id = excluded.group_id,
                 app_event_id = excluded.app_event_id",
            params![&author[..], &own.group_id, &own.app_event_id],
        )?;
        match of.goes_on {
            Some(after) => tx.execute(
                "UPDATE read_untold SET after = ?3 WHERE author = ?1 AND group_id = ?2",
                params![&author[..], &of.group_id, after],
            )?,
            None => tx.execute(
                "DELETE FROM read_untold WHERE author = ?1 AND group_id = ?2",
                params![&author[..], &of.group_id],
            )?,
        };
        tx.commit()?;
        Ok(())
    }

    /// The contacts a receipt is said to be on its way to.
    pub(crate) fn receipts(&self) -> Result<Vec<Npub>> {
        let mut st = self
            .c()
            .prepare("SELECT npub FROM read_receipt ORDER BY npub")?;
        let rows = st.query_map([], |r| arr32(r.get(0)?))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Whether a receipt is on its way to `npub`. One that arrived, or never
    /// will, is forgotten.
    pub(crate) fn receipt_on_way(&self, npub: &Npub) -> Result<bool> {
        let open: Option<bool> = self
            .c()
            .query_row(
                "SELECT m.seq IS NOT NULL AND coalesce(d.state, 'waiting')
                            NOT IN ('delivered', 'failed')
                 FROM read_receipt r
                     LEFT JOIN messages m ON m.group_id = r.group_id
                         AND m.app_event_id = r.app_event_id
                     LEFT JOIN delivery d ON d.group_id = r.group_id
                         AND d.app_event_id = r.app_event_id AND d.npub = r.npub
                 WHERE r.npub = ?1",
                params![&npub[..]],
                |r| r.get(0),
            )
            .optional()?;
        if open == Some(false) {
            self.c().execute(
                "DELETE FROM read_receipt WHERE npub = ?1",
                params![&npub[..]],
            )?;
        }
        Ok(open == Some(true))
    }

    /// Forgets INIM's own payloads with the tag `d`, mine and those of others,
    /// stored before `before` (seconds) and on their way to nobody.
    pub(crate) fn prune_payloads(&self, d: &str, before: u64) -> Result<usize> {
        let tag = format!("\"{d}\"");
        let old = "SELECT m.seq FROM messages m
                   WHERE m.kind = 30078 AND m.stored_at < ?1 AND m.pending = 0
                     AND m.queued_intent IS NULL
                     AND instr(m.payload, CAST(?2 AS BLOB)) > 0
                     AND NOT EXISTS (SELECT 1 FROM delivery d
                         WHERE d.group_id = m.group_id AND d.app_event_id = m.app_event_id
                           AND d.state IN ('waiting', 'received', 'again'))";
        let tx = self.c().unchecked_transaction()?;
        tx.execute(
            &format!(
                "DELETE FROM delivery WHERE (group_id, app_event_id) IN
                     (SELECT group_id, app_event_id FROM messages WHERE seq IN ({old}))"
            ),
            params![before as i64, &tag],
        )?;
        let n = tx.execute(
            &format!("DELETE FROM messages WHERE seq IN ({old})"),
            params![before as i64, &tag],
        )?;
        tx.commit()?;
        Ok(n)
    }

    // ---- what others have read ----

    /// The own messages of `group` whose app event id begins with `id`.
    pub(crate) fn own_named(&self, group: &[u8], id: &[u8]) -> Result<Vec<String>> {
        let from = hex::encode(id);
        // the character after the last hexadecimal digit
        let to = format!("{from}g");
        let mut st = self.c().prepare_cached(
            "SELECT app_event_id FROM messages
             WHERE group_id = ?1 AND app_event_id >= ?2 AND app_event_id < ?3
               AND direction = 'out' AND kind <> ?4",
        )?;
        let rows = st.query_map(params![group, from, to, INIM_APP_KIND as i64], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// `npub`, which has the message, has read it, and the event; `None`: that
    /// is known, or it has it not.
    pub(crate) fn set_read(
        &self,
        group: &[u8],
        app_event_id: &str,
        npub: &Npub,
        now_secs: u64,
    ) -> Result<Option<Told>> {
        let tx = self.c().unchecked_transaction()?;
        let n = tx.execute(
            "UPDATE delivery SET read_at = ?4
             WHERE group_id = ?1 AND app_event_id = ?2 AND npub = ?3
               AND state = 'delivered' AND read_at IS NULL",
            params![group, app_event_id, &npub[..], now_secs as i64],
        )?;
        if n != 1 {
            return Ok(None);
        }
        let event = NodeEvent::Delivery {
            group: group.to_vec(),
            app_event_id: app_event_id.to_owned(),
            npub: *npub,
            state: DeliveryState::Read,
            reason: None,
        };
        let seq = self.note(&event)?;
        tx.commit()?;
        Ok(Some(Told { seq, event }))
    }
}

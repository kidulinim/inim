//! Migration 0011 (Phase 5 patch 1): own messages the engine has yet to get,
//! the order in which this device made what it sent to a group, and what
//! became of each message at each recipient.

use rusqlite::{OptionalExtension, params};

use super::{Db, MessageRow, arr32};
use crate::{Npub, Result};

/// A message, commit or proposal this device made for a group
/// (`own_events`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnEvent {
    pub wire_id: [u8; 32],
    pub group_id: Vec<u8>,
    /// Its place among the group's: 1, 2, 3 …
    pub no: u64,
    /// The epoch it was made in.
    pub epoch: u64,
    /// `None`: a commit or a proposal.
    pub app_event_id: Option<String>,
}

/// What became of an own message at one recipient, as stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Waiting,
    Received,
    Again,
    Delivered,
    Failed,
}

impl Fate {
    fn as_str(self) -> &'static str {
        match self {
            Fate::Waiting => "waiting",
            Fate::Received => "received",
            Fate::Again => "again",
            Fate::Delivered => "delivered",
            Fate::Failed => "failed",
        }
    }

    fn of(s: &str) -> Fate {
        match s {
            "received" => Fate::Received,
            "again" => Fate::Again,
            "delivered" => Fate::Delivered,
            "failed" => Fate::Failed,
            _ => Fate::Waiting,
        }
    }
}

/// One row of `delivery`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryRow {
    pub npub: Npub,
    pub fate: Fate,
    /// Why, for [`Fate::Failed`].
    pub reason: Option<String>,
    /// How often it was encrypted anew for this recipient.
    pub again: u32,
    /// Seconds.
    pub updated_at: u64,
}

/// An own row the engine has yet to get.
#[derive(Debug, Clone)]
pub struct PendingRow {
    pub app_event_id: String,
    pub payload: Vec<u8>,
    pub kind: u64,
}

/// What [`Db::store_received`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stored {
    New,
    /// The row was there, marked invalidated: its message is back.
    Revived,
    /// The message was there already.
    Known,
}

impl Db {
    // ---- own messages before they reach the engine ----

    /// An own message, before the engine has it. `false`: it is stored
    /// already.
    pub fn insert_own_pending(&self, m: &MessageRow, now_secs: u64) -> Result<bool> {
        let n = self.c().execute(
            "INSERT OR IGNORE INTO messages (group_id, app_event_id, author, direction, kind,
                created_at, payload, state, stored_at, pending)
             VALUES (?1, ?2, ?3, 'out', ?4, ?5, ?6, 'sent', ?7, 1)",
            params![
                &m.group_id,
                &m.app_event_id,
                &m.author[..],
                m.kind as i64,
                m.created_at as i64,
                &m.payload,
                now_secs as i64
            ],
        )?;
        Ok(n == 1)
    }

    /// Forgets an own message the engine refused at once: nothing of it was
    /// ever made.
    pub fn drop_own_pending(&self, group: &[u8], app_event_id: &str) -> Result<()> {
        self.c().execute(
            "DELETE FROM messages WHERE group_id = ?1 AND app_event_id = ?2
               AND direction = 'out' AND pending = 1 AND wire_id IS NULL",
            params![group, app_event_id],
        )?;
        Ok(())
    }

    /// The oldest own message of `group` the engine has yet to get.
    pub fn next_pending(&self, group: &[u8]) -> Result<Option<PendingRow>> {
        Ok(self
            .c()
            .query_row(
                "SELECT app_event_id, payload, kind FROM messages
                 WHERE group_id = ?1 AND pending = 1 ORDER BY seq LIMIT 1",
                params![group],
                |r| {
                    Ok(PendingRow {
                        app_event_id: r.get(0)?,
                        payload: r.get(1)?,
                        kind: r.get::<_, i64>(2)? as u64,
                    })
                },
            )
            .optional()?)
    }

    /// Every own message of `group` the engine has yet to get, oldest first.
    pub fn all_pending(&self, group: &[u8]) -> Result<Vec<String>> {
        let mut st = self.c().prepare(
            "SELECT app_event_id FROM messages WHERE group_id = ?1 AND pending = 1 ORDER BY seq",
        )?;
        let rows = st.query_map(params![group], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn pending_groups(&self) -> Result<Vec<Vec<u8>>> {
        let mut st = self
            .c()
            .prepare("SELECT DISTINCT group_id FROM messages WHERE pending = 1")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn set_pending(&self, group: &[u8], app_event_id: &str, pending: bool) -> Result<()> {
        self.c().execute(
            "UPDATE messages SET pending = ?3
             WHERE group_id = ?1 AND app_event_id = ?2 AND direction = 'out'",
            params![group, app_event_id, pending],
        )?;
        Ok(())
    }

    /// The engine took an own message and holds it back (`intent`): it
    /// freezes it later by itself.
    pub fn set_own_queued(&self, group: &[u8], app_event_id: &str, intent: &[u8]) -> Result<()> {
        self.c().execute(
            "UPDATE messages SET queued_intent = ?3, pending = 0
             WHERE group_id = ?1 AND app_event_id = ?2 AND direction = 'out'",
            params![group, app_event_id, intent],
        )?;
        Ok(())
    }

    /// The own messages of `group` the engine is said to hold back: their
    /// intents.
    pub fn own_queued(&self, group: &[u8]) -> Result<Vec<Vec<u8>>> {
        let mut st = self.c().prepare_cached(
            "SELECT queued_intent FROM messages
             WHERE group_id = ?1 AND queued_intent IS NOT NULL ORDER BY seq",
        )?;
        let rows = st.query_map(params![group], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn queued_groups(&self) -> Result<Vec<Vec<u8>>> {
        let mut st = self
            .c()
            .prepare("SELECT DISTINCT group_id FROM messages WHERE queued_intent IS NOT NULL")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The engine does not hold `intent` any more and made nothing of it: its
    /// message has to be handed over again. `false`: it is no message's.
    pub fn give_back(&self, group: &[u8], intent: &[u8]) -> Result<bool> {
        Ok(self.c().execute(
            "UPDATE messages SET queued_intent = NULL, pending = 1
             WHERE group_id = ?1 AND queued_intent = ?2 AND direction = 'out'",
            params![group, intent],
        )? > 0)
    }

    /// Whether an own message is marked invalidated, if there is one.
    pub fn own_invalidated(&self, group: &[u8], app_event_id: &str) -> Result<Option<bool>> {
        Ok(self
            .c()
            .query_row(
                "SELECT state = 'invalidated' FROM messages
                 WHERE group_id = ?1 AND app_event_id = ?2 AND direction = 'out'",
                params![group, app_event_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The kind of an own message, if there is one.
    pub fn own_kind(&self, group: &[u8], app_event_id: &str) -> Result<Option<u64>> {
        Ok(self
            .c()
            .query_row(
                "SELECT kind FROM messages
                 WHERE group_id = ?1 AND app_event_id = ?2 AND direction = 'out'",
                params![group, app_event_id],
                |r| Ok(r.get::<_, i64>(0)? as u64),
            )
            .optional()?)
    }

    // ---- what this device made for a group ----

    /// Records what the host froze: its place, and for an application
    /// message the id its row went out under and its recipients (`true`: the
    /// recipient has it). One transaction.
    pub fn record_own_event(
        &self,
        wire_id: &[u8; 32],
        group: &[u8],
        epoch: u64,
        app_event_id: Option<&str>,
        recipients: &[(Npub, bool)],
        now_secs: u64,
    ) -> Result<()> {
        let tx = self.c().unchecked_transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO own_events (wire_id, group_id, no, epoch, app_event_id, made_at)
             VALUES (?1, ?2,
                 (SELECT coalesce(max(no), 0) + 1 FROM own_events WHERE group_id = ?2),
                 ?3, ?4, ?5)",
            params![
                &wire_id[..],
                group,
                epoch as i64,
                app_event_id,
                now_secs as i64
            ],
        )?;
        if let Some(app) = app_event_id {
            tx.execute(
                "UPDATE messages SET wire_id = ?3, epoch = ?4, queued_intent = NULL, pending = 0,
                     state = CASE WHEN wire_id IS ?3 THEN state ELSE 'sent' END
                 WHERE group_id = ?1 AND app_event_id = ?2 AND direction = 'out'",
                params![group, app, &wire_id[..], epoch as i64],
            )?;
            for (npub, has) in recipients {
                tx.execute(
                    "INSERT INTO delivery (group_id, app_event_id, npub, state, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT DO UPDATE SET state = 'waiting', updated_at = ?5
                         WHERE delivery.state = 'again'",
                    params![
                        group,
                        app,
                        &npub[..],
                        if *has { "delivered" } else { "waiting" },
                        now_secs as i64
                    ],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn own_event(&self, wire_id: &[u8]) -> Result<Option<OwnEvent>> {
        Ok(self
            .c()
            .query_row(
                "SELECT wire_id, group_id, no, epoch, app_event_id FROM own_events
                 WHERE wire_id = ?1",
                params![wire_id],
                |r| {
                    Ok(OwnEvent {
                        wire_id: arr32(r.get(0)?)?,
                        group_id: r.get(1)?,
                        no: r.get::<_, i64>(2)? as u64,
                        epoch: r.get::<_, i64>(3)? as u64,
                        app_event_id: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    /// For a test: an own message as if made in another epoch.
    #[cfg(feature = "sim")]
    pub fn set_own_epoch_for_test(&self, wire_id: &[u8], epoch: u64) -> Result<()> {
        self.c().execute(
            "UPDATE own_events SET epoch = ?2 WHERE wire_id = ?1",
            params![wire_id, epoch as i64],
        )?;
        Ok(())
    }

    /// The own message whose frame id is `frame` (the first half of the id
    /// it goes out under).
    pub fn own_event_of_frame(&self, frame: &[u8; 16]) -> Result<Option<OwnEvent>> {
        let (mut lo, mut hi) = (frame.to_vec(), frame.to_vec());
        lo.resize(32, 0);
        hi.resize(32, 0xff);
        let id: Option<Vec<u8>> = self
            .c()
            .query_row(
                "SELECT wire_id FROM own_events WHERE wire_id BETWEEN ?1 AND ?2 LIMIT 1",
                params![lo, hi],
                |r| r.get(0),
            )
            .optional()?;
        match id {
            Some(id) => self.own_event(&id),
            None => Ok(None),
        }
    }

    /// The ids an own message went out under, the newest first.
    pub fn own_wires(&self, group: &[u8], app_event_id: &str) -> Result<Vec<[u8; 32]>> {
        let mut st = self.c().prepare(
            "SELECT wire_id FROM own_events WHERE group_id = ?1 AND app_event_id = ?2
             ORDER BY no DESC",
        )?;
        let rows = st.query_map(params![group, app_event_id], |r| arr32(r.get(0)?))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Forgets the places of what was made before `before` (seconds) and is
    /// owed to nobody; the last place of each group stays, so that the count
    /// goes on.
    pub fn prune_own_events(&self, before: u64) -> Result<usize> {
        Ok(self.c().execute(
            "DELETE FROM own_events WHERE made_at < ?1
               AND no < (SELECT max(no) FROM own_events o WHERE o.group_id = own_events.group_id)
               AND NOT EXISTS (SELECT 1 FROM delivery d
                   WHERE d.group_id = own_events.group_id
                     AND d.app_event_id = own_events.app_event_id
                     AND d.state IN ('waiting', 'received', 'again'))",
            params![before as i64],
        )?)
    }

    // ---- deliveries ----

    pub fn deliveries(&self, group: &[u8], app_event_id: &str) -> Result<Vec<DeliveryRow>> {
        let mut st = self.c().prepare(
            "SELECT npub, state, reason, again, updated_at FROM delivery
             WHERE group_id = ?1 AND app_event_id = ?2 ORDER BY npub",
        )?;
        let rows = st.query_map(params![group, app_event_id], |r| {
            Ok(DeliveryRow {
                npub: arr32(r.get(0)?)?,
                fate: Fate::of(&r.get::<_, String>(1)?),
                reason: r.get(2)?,
                again: r.get::<_, i64>(3)? as u32,
                updated_at: r.get::<_, i64>(4)? as u64,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn delivery(
        &self,
        group: &[u8],
        app_event_id: &str,
        npub: &Npub,
    ) -> Result<Option<DeliveryRow>> {
        Ok(self
            .deliveries(group, app_event_id)?
            .into_iter()
            .find(|d| d.npub == *npub))
    }

    /// Notes what became of a message at `npub`; `true` when that is new.
    /// `delivered` is final; what failed may still turn out delivered (a
    /// late word of it).
    pub fn set_fate(
        &self,
        group: &[u8],
        app_event_id: &str,
        npub: &Npub,
        fate: Fate,
        reason: Option<&str>,
        now_secs: u64,
    ) -> Result<bool> {
        let n = self.c().execute(
            "UPDATE delivery SET state = ?4, reason = ?5, updated_at = ?6,
                 again = again + (?4 = 'again')
             WHERE group_id = ?1 AND app_event_id = ?2 AND npub = ?3
               AND state <> 'delivered' AND state <> ?4
               AND (state <> 'failed' OR ?4 = 'delivered')",
            params![
                group,
                app_event_id,
                &npub[..],
                fate.as_str(),
                reason,
                now_secs as i64
            ],
        )?;
        Ok(n == 1)
    }

    /// Deliveries still to be encrypted again, untouched since `before`
    /// (seconds).
    pub fn stale_again(&self, before: u64) -> Result<Vec<(Vec<u8>, String, Npub)>> {
        let mut st = self.c().prepare(
            "SELECT group_id, app_event_id, npub FROM delivery
             WHERE state = 'again' AND updated_at < ?1",
        )?;
        let rows = st.query_map(params![before as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, arr32(r.get(2)?)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// A recipient of a message that was never encrypted for it.
    pub fn add_recipient(
        &self,
        group: &[u8],
        app_event_id: &str,
        npub: &Npub,
        now_secs: u64,
    ) -> Result<()> {
        self.c().execute(
            "INSERT OR IGNORE INTO delivery (group_id, app_event_id, npub, state, updated_at)
             VALUES (?1, ?2, ?3, 'waiting', ?4)",
            params![group, app_event_id, &npub[..], now_secs as i64],
        )?;
        Ok(())
    }

    /// The recipients a message failed at, or with `all` every one of its
    /// recipients, are to get it again, and it waits for the engine; how
    /// many they are.
    pub fn send_again(
        &self,
        group: &[u8],
        app_event_id: &str,
        all: bool,
        now_secs: u64,
    ) -> Result<usize> {
        let tx = self.c().unchecked_transaction()?;
        let n = tx.execute(
            "UPDATE delivery SET state = 'again', reason = NULL, again = 0, updated_at = ?3
             WHERE group_id = ?1 AND app_event_id = ?2 AND (state = 'failed' OR ?4)",
            params![group, app_event_id, now_secs as i64, all],
        )?;
        if n > 0 {
            tx.execute(
                "UPDATE messages SET pending = 1
                 WHERE group_id = ?1 AND app_event_id = ?2 AND direction = 'out'",
                params![group, app_event_id],
            )?;
        }
        tx.commit()?;
        Ok(n)
    }

    /// The branch the own message `wire_id` was sent on is selected again:
    /// where it failed because that branch had lost, it goes again.
    pub fn superseded_again(&self, e: &OwnEvent, now_secs: u64) -> Result<bool> {
        let Some(app) = &e.app_event_id else {
            return Ok(false);
        };
        let tx = self.c().unchecked_transaction()?;
        let n = tx.execute(
            "UPDATE delivery SET state = 'again', reason = NULL, again = 0, updated_at = ?3
             WHERE group_id = ?1 AND app_event_id = ?2 AND state = 'failed'
               AND reason = 'superseded'",
            params![&e.group_id, app, now_secs as i64],
        )?;
        if n > 0 {
            tx.execute(
                "UPDATE messages SET pending = 1
                 WHERE group_id = ?1 AND app_event_id = ?2 AND direction = 'out'",
                params![&e.group_id, app],
            )?;
        }
        tx.commit()?;
        Ok(n > 0)
    }

    // ---- received messages ----

    /// Stores a received message under the transport id it came by. The
    /// same message (its app event id) may come again under another id: the
    /// row then takes the newer id, and a row marked invalidated is a
    /// message again.
    pub fn store_received(
        &self,
        m: &MessageRow,
        wire_id: Option<&[u8]>,
        now_secs: u64,
    ) -> Result<Stored> {
        let tx = self.c().unchecked_transaction()?;
        let new = self.insert_message(m, now_secs)?;
        let mut stored = if new { Stored::New } else { Stored::Known };
        if !new {
            let back = tx.execute(
                "UPDATE messages SET state = 'delivered', message_id = ?3, epoch = ?4
                 WHERE group_id = ?1 AND app_event_id = ?2 AND direction = 'in'
                   AND state = 'invalidated' AND message_id IS NOT ?3",
                params![
                    &m.group_id,
                    &m.app_event_id,
                    m.message_id.as_ref().map(|x| &x[..]),
                    m.epoch.map(|e| e as i64),
                ],
            )?;
            if back == 1 {
                stored = Stored::Revived;
            }
        }
        if let Some(w) = wire_id {
            tx.execute(
                "UPDATE messages SET wire_id = ?3
                 WHERE group_id = ?1 AND app_event_id = ?2 AND direction = 'in'",
                params![&m.group_id, &m.app_event_id, w],
            )?;
        }
        tx.commit()?;
        Ok(stored)
    }

    /// Whether a received message is stored that came under this transport
    /// id.
    pub fn received_under(&self, wire_id: &[u8]) -> Result<bool> {
        Ok(self
            .c()
            .query_row(
                "SELECT 1 FROM messages WHERE wire_id = ?1 AND direction = 'in'",
                params![wire_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Whether a received message with this MLS message id is stored.
    pub fn received_content(&self, message_id: &[u8]) -> Result<bool> {
        Ok(self
            .c()
            .query_row(
                "SELECT 1 FROM messages WHERE message_id = ?1 AND direction = 'in'",
                params![message_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }
}

//! The INIM database's Phase 3 tables (migration 0002; p3-binding §7):
//! peer_auth, issued KeyPackages, delivered and sent app payloads, profiles,
//! petnames; the state of rejoin offers (migration 0003, ADR-021 item 9);
//! local Destinations, contacts' lanes and keys, one-time invitations
//! (migration 0004, Phase 4 WP4, module `enroll`); public links, the
//! blocklist and revocations (migration 0005, module `links`); credential
//! rotation and the inbox of INIM app payloads (migration 0006, module
//! `rotate`); transport offers, owed card updates and lane migration
//! (migration 0007, module `offer`); the request box (migration 0010, module
//! `request_box`); what became of every own message (migration 0011, module
//! `delivery`); own changes of groups (migration 0012, module `changes`);
//! contacts' conversations and the events (migration 0014, modules
//! `conversation` and `events`); what went through a group (migration 0017,
//! module `sync`). Opened through `inim-core` (SQLCipher, key
//! derived from the profile root key with `INIM/db/core/v1`, migrations).

use std::path::Path;

use inim_core::CoreError;
use inim_core::Key32;
use inim_core::keystore::{DB_LABEL_CORE, derive_db_key};
use inim_core::storage::Storage;
use rusqlite::{OptionalExtension, params};

use crate::node::NodeEvent;
use crate::profile::INIM_APP_KIND;
use crate::{Dest, NodeError, Npub, Result};

mod changes;
mod conversation;
mod delivery;
mod enroll;
mod events;
mod links;
mod offer;
mod protocol;
mod read;
mod request_box;
mod rotate;
mod standing;
mod streams;
mod sync;

pub use changes::{ChangeKind, ChangeMember, ChangeRow, Stage};
pub use delivery::{DeliveryRow, Fate, OwnEvent, PendingRow, Stored};
pub use enroll::{ClaimRow, InviteInRow, InviteOutRow, LocalDestRow, PeerLaneRow};
pub use events::{EventRow, MakeRow, Told};
pub use links::{LinkOutRow, RevocationRow};
pub use offer::{OfferInRow, OfferOutRow, OfferPolicy};
pub use request_box::{BoxReading, BoxRequestRow, SearchRow};
pub use rotate::{InboxRow, RotationRow};
pub use standing::{AskedAgain, AskedAgainRow};
pub(crate) use streams::{Arrival, StreamKeyRow, public_of};
pub(crate) use sync::{Keep, Logged};
pub use sync::{LogEntry, RiftRow};

impl From<rusqlite::Error> for NodeError {
    fn from(e: rusqlite::Error) -> Self {
        NodeError::Db(e.to_string())
    }
}

impl From<CoreError> for NodeError {
    fn from(e: CoreError) -> Self {
        NodeError::Db(e.to_string())
    }
}

/// One row of `messages`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageRow {
    pub message_id: Option<[u8; 32]>,
    pub group_id: Vec<u8>,
    pub app_event_id: String,
    pub author: Npub,
    pub direction: Direction,
    pub kind: u64,
    pub created_at: u64,
    pub epoch: Option<u64>,
    pub payload: Vec<u8>,
    pub state: MessageState,
}

/// Where a page of messages begins, by the place of a message in its group: a
/// number that grows and is never given again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageFrom {
    /// The last ones.
    End,
    /// The last ones before this place.
    Before(i64),
    /// The first ones after this place.
    After(i64),
}

/// Messages of a group with their places, the oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessagePage {
    pub rows: Vec<(i64, MessageRow)>,
    /// There are more in the direction it was asked for.
    pub more: bool,
}

/// What [`message_row`] reads, in its order.
const MESSAGE: &str = "message_id, group_id, app_event_id, author, direction, kind, created_at,
                       epoch, payload, state";

fn message_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MessageRow> {
    let mid: Option<Vec<u8>> = r.get(0)?;
    Ok(MessageRow {
        message_id: mid.map(arr32).transpose()?,
        group_id: r.get(1)?,
        app_event_id: r.get(2)?,
        author: arr32(r.get(3)?)?,
        direction: if r.get::<_, String>(4)? == "in" {
            Direction::In
        } else {
            Direction::Out
        },
        kind: r.get::<_, i64>(5)? as u64,
        created_at: r.get::<_, i64>(6)? as u64,
        epoch: r.get::<_, Option<i64>>(7)?.map(|e| e as u64),
        payload: r.get(8)?,
        state: match r.get::<_, String>(9)?.as_str() {
            "delivered" => MessageState::Delivered,
            "sent" => MessageState::Sent,
            _ => MessageState::Invalidated,
        },
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageState {
    Delivered,
    Sent,
    Invalidated,
}

impl Direction {
    fn as_str(self) -> &'static str {
        match self {
            Direction::In => "in",
            Direction::Out => "out",
        }
    }
}

impl MessageState {
    fn as_str(self) -> &'static str {
        match self {
            MessageState::Delivered => "delivered",
            MessageState::Sent => "sent",
            MessageState::Invalidated => "invalidated",
        }
    }
}

/// A Welcome this device sent, as a possible rejoin offer (`offer_issued`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedOffer {
    pub welcome_id: [u8; 32],
    pub group_id: Vec<u8>,
    pub invitee: Npub,
    pub commit_id: [u8; 32],
    pub seq: u64,
    pub withdrawn: bool,
}

/// An author's newest word on a Welcome it sent us (`offer_seen`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeenOffer {
    pub author: Npub,
    pub seq: u64,
    pub withdrawn: bool,
}

fn offer_state_str(withdrawn: bool) -> &'static str {
    if withdrawn { "withdrawn" } else { "current" }
}

fn blob32(v: Vec<u8>) -> rusqlite::Result<[u8; 32]> {
    v.try_into().map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Blob,
            "not 32 bytes".into(),
        )
    })
}

/// An issued KeyPackage (`kp_issued`).
#[derive(Debug, Clone)]
pub struct IssuedKp {
    pub kp_ref: [u8; 32],
    pub kp: Vec<u8>,
    pub not_after: u64,
}

fn arr32(v: Vec<u8>) -> rusqlite::Result<[u8; 32]> {
    v.try_into().map_err(|_| {
        rusqlite::Error::InvalidColumnType(0, "32 bytes".into(), rusqlite::types::Type::Blob)
    })
}

/// A message that left the selected branch of its group, or is back on it.
#[derive(Debug)]
pub struct Moved {
    pub group: Vec<u8>,
    /// Not of INIM's own payloads.
    pub told: Option<Told>,
}

#[derive(Debug)]
pub struct Db {
    s: Storage,
    log: events::Log,
}

impl Db {
    /// Opens (or creates) the INIM database of a profile and migrates it.
    pub fn open(path: &Path, root: &Key32, now_secs: u64) -> Result<Db> {
        let key = derive_db_key(root, DB_LABEL_CORE);
        let create = !path.exists();
        let (s, _) = Storage::open(path, &key, create, now_secs).map_err(|e| {
            let detail = match e {
                CoreError::Integrity(d) => d,
                // the key is the profile's: it is the first page
                CoreError::BadSecret => inim_core::storage::FIRST_PAGE.into(),
                e => return e.into(),
            };
            NodeError::Damaged {
                what: crate::node::CORE_DB,
                detail,
            }
        })?;
        Ok(Db {
            s,
            log: events::Log::default(),
        })
    }

    pub fn storage(&self) -> &Storage {
        &self.s
    }

    fn c(&self) -> &rusqlite::Connection {
        self.s.conn()
    }

    // ---- peers ----

    pub fn add_peer(&self, npub: &Npub, dest: &Dest, now_secs: u64) -> Result<()> {
        self.c().execute(
            "INSERT INTO peer_auth (npub, dest_hash, state, added_at) VALUES (?1, ?2, 'active', ?3)
             ON CONFLICT (npub) DO UPDATE SET dest_hash = excluded.dest_hash, state = 'active'",
            params![&npub[..], &dest[..], now_secs as i64],
        )?;
        Ok(())
    }

    pub fn peers(&self) -> Result<Vec<(Npub, Dest)>> {
        let mut st = self
            .c()
            .prepare("SELECT npub, dest_hash FROM peer_auth WHERE state = 'active'")?;
        let rows = st.query_map([], |r| {
            Ok((
                arr32(r.get::<_, Vec<u8>>(0)?)?,
                arr32(r.get::<_, Vec<u8>>(1)?)?,
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    // ---- kp_issued ----

    pub fn kp_for_request(&self, peer: &Npub, request: &[u8; 16]) -> Result<Option<Vec<u8>>> {
        Ok(self
            .c()
            .query_row(
                "SELECT kp FROM kp_issued WHERE peer = ?1 AND request_id = ?2",
                params![&peer[..], &request[..]],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Distinct KeyPackages issued to `peer` that no Welcome has come for, the
    /// one given out longest ago first.
    pub fn kp_unconsumed(&self, peer: &Npub) -> Result<Vec<IssuedKp>> {
        let mut st = self.c().prepare(
            "SELECT kp_ref, kp, not_after, max(rowid) AS t FROM kp_issued
             WHERE peer = ?1 AND consumed_at IS NULL AND offered_at IS NULL
             GROUP BY kp_ref ORDER BY t",
        )?;
        let rows = st.query_map(params![&peer[..]], |r| {
            Ok(IssuedKp {
                kp_ref: arr32(r.get(0)?)?,
                kp: r.get(1)?,
                not_after: r.get::<_, i64>(2)? as u64,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Every distinct unconsumed KeyPackage, for consumption and expiry.
    pub fn kp_unconsumed_all(&self) -> Result<Vec<IssuedKp>> {
        let mut st = self.c().prepare(
            "SELECT kp_ref, kp, not_after FROM kp_issued WHERE consumed_at IS NULL GROUP BY kp_ref",
        )?;
        let rows = st.query_map([], |r| {
            Ok(IssuedKp {
                kp_ref: arr32(r.get(0)?)?,
                kp: r.get(1)?,
                not_after: r.get::<_, i64>(2)? as u64,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn insert_kp(
        &self,
        peer: &Npub,
        request: &[u8; 16],
        kp: &IssuedKp,
        now_secs: u64,
    ) -> Result<()> {
        self.c().execute(
            "INSERT OR IGNORE INTO kp_issued (peer, request_id, kp_ref, kp, not_after, issued_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                &peer[..],
                &request[..],
                &kp.kp_ref[..],
                &kp.kp,
                kp.not_after as i64,
                now_secs as i64
            ],
        )?;
        Ok(())
    }

    pub fn kp_mark_consumed(&self, kp_ref: &[u8; 32], now_secs: u64) -> Result<()> {
        self.c().execute(
            "UPDATE kp_issued SET consumed_at = ?2 WHERE kp_ref = ?1 AND consumed_at IS NULL",
            params![&kp_ref[..], now_secs as i64],
        )?;
        Ok(())
    }

    /// A Welcome came for it that this device did not join by: it is given
    /// out no more.
    pub fn kp_mark_offered(&self, kp_ref: &[u8; 32], now_secs: u64) -> Result<bool> {
        Ok(self.c().execute(
            "UPDATE kp_issued SET offered_at = ?2
             WHERE kp_ref = ?1 AND consumed_at IS NULL AND offered_at IS NULL",
            params![&kp_ref[..], now_secs as i64],
        )? > 0)
    }

    pub fn kp_delete(&self, kp_ref: &[u8; 32]) -> Result<()> {
        self.c().execute(
            "DELETE FROM kp_issued WHERE kp_ref = ?1",
            params![&kp_ref[..]],
        )?;
        Ok(())
    }

    /// (consumed, total) rows of a KeyPackage.
    pub fn kp_state(&self, kp_ref: &[u8; 32]) -> Result<(u64, u64)> {
        Ok(self.c().query_row(
            "SELECT count(consumed_at), count(*) FROM kp_issued WHERE kp_ref = ?1",
            params![&kp_ref[..]],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64)),
        )?)
    }

    // ---- messages ----

    /// Inserts a row; `false` when the message id or the (group, app event
    /// id) is already stored (idempotent projection, re-sent logical
    /// messages).
    pub fn insert_message(&self, m: &MessageRow, now_secs: u64) -> Result<bool> {
        let n = self.c().execute(
            "INSERT OR IGNORE INTO messages (message_id, group_id, app_event_id, author, direction,
                kind, created_at, epoch, payload, state, stored_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                m.message_id.as_ref().map(|x| &x[..]),
                &m.group_id,
                &m.app_event_id,
                &m.author[..],
                m.direction.as_str(),
                m.kind as i64,
                m.created_at as i64,
                m.epoch.map(|e| e as i64),
                &m.payload,
                m.state.as_str(),
                now_secs as i64
            ],
        )?;
        Ok(n == 1)
    }

    /// Marks the row the engine names `invalidated`: a received row by its
    /// MLS message id, an own row by the transport id it went out under.
    /// `None`: there is none, or it is marked already.
    pub fn mark_invalidated(&self, message_id: &[u8]) -> Result<Option<Moved>> {
        self.move_message(message_id, false)
    }

    /// An own row whose branch was selected again: back to `sent`.
    pub fn restore_own(&self, wire_id: &[u8]) -> Result<Option<Moved>> {
        self.move_message(wire_id, true)
    }

    /// Off the selected branch, or `back` on it, with the event.
    fn move_message(&self, id: &[u8], back: bool) -> Result<Option<Moved>> {
        let tx = self.c().unchecked_transaction()?;
        let sql = if back {
            "UPDATE messages SET state = 'sent'
             WHERE wire_id = ?1 AND direction = 'out' AND state = 'invalidated'
             RETURNING group_id, app_event_id, kind"
        } else {
            "UPDATE messages SET state = 'invalidated'
             WHERE (message_id = ?1 OR wire_id = ?1) AND state IN ('delivered', 'sent')
             RETURNING group_id, app_event_id, kind"
        };
        let row = tx
            .query_row(sql, params![id], |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .optional()?;
        let Some((group, app_event_id, kind)) = row else {
            return Ok(None);
        };
        let message_id = id.to_vec();
        let told = if kind as u64 == INIM_APP_KIND {
            None
        } else {
            let event = if back {
                NodeEvent::MessageRestored {
                    group: group.clone(),
                    app_event_id,
                    message_id,
                }
            } else {
                NodeEvent::MessageInvalidated {
                    group: group.clone(),
                    app_event_id,
                    message_id,
                }
            };
            let seq = self.note(&event)?;
            Some(Told { seq, event })
        };
        tx.commit()?;
        Ok(Some(Moved { group, told }))
    }

    /// The transport id an own row went out under, if it did.
    pub fn own_wire_id(&self, group: &[u8], app_event_id: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .c()
            .query_row(
                "SELECT wire_id FROM messages
                 WHERE group_id = ?1 AND app_event_id = ?2 AND direction = 'out'",
                params![group, app_event_id],
                |r| r.get::<_, Option<Vec<u8>>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Own rows of `group` sent at `min_epoch` or later that went out:
    /// (transport id, invalidated?).
    pub fn own_rows_since(&self, group: &[u8], min_epoch: u64) -> Result<Vec<(Vec<u8>, bool)>> {
        let mut st = self.c().prepare(
            "SELECT wire_id, state = 'invalidated' FROM messages
             WHERE group_id = ?1 AND direction = 'out' AND wire_id IS NOT NULL
               AND epoch >= ?2",
        )?;
        let rows = st.query_map(params![group, min_epoch as i64], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, bool>(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The last row stored so far.
    pub fn last_seq(&self) -> Result<i64> {
        Ok(self
            .c()
            .query_row("SELECT coalesce(max(seq), 0) FROM messages", [], |r| {
                r.get(0)
            })?)
    }

    /// Rows of `group` stored up to `max_seq` at `min_epoch` or later on a
    /// group copy the user replaced: the ids the engine knows them by (MLS id
    /// received, transport id own), for [`Self::mark_invalidated`].
    pub fn rows_of_copy(&self, group: &[u8], min_epoch: u64, max_seq: i64) -> Result<Vec<Vec<u8>>> {
        let mut st = self.c().prepare(
            "SELECT coalesce(message_id, wire_id) FROM messages
             WHERE group_id = ?1 AND seq <= ?2 AND epoch >= ?3
               AND state IN ('delivered', 'sent')
               AND coalesce(message_id, wire_id) IS NOT NULL",
        )?;
        let rows = st.query_map(params![group, max_seq, min_epoch as i64], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The message ids of what came in `group` at `min_epoch` or later and is
    /// not marked invalidated (restart check against the engine).
    pub fn received_since(&self, group: &[u8], min_epoch: u64) -> Result<Vec<Vec<u8>>> {
        let mut st = self.c().prepare(
            "SELECT message_id FROM messages
             WHERE group_id = ?1 AND epoch >= ?2 AND direction = 'in'
               AND state = 'delivered' AND message_id IS NOT NULL",
        )?;
        let rows = st.query_map(params![group, min_epoch as i64], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn messages(&self, group: &[u8]) -> Result<Vec<MessageRow>> {
        let mut st = self.c().prepare(&format!(
            "SELECT {MESSAGE} FROM messages WHERE group_id = ?1 ORDER BY seq"
        ))?;
        let rows = st.query_map(params![group], message_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Some messages of `group`, the oldest first: the last ones, those before
    /// a place, or those after one ([`PageFrom`]). At most `max`, and no more
    /// than `bytes` of payload: the page ends with whatever comes first, but
    /// one message is always there, however long. `service`: INIM's own
    /// payloads too. Nothing behind the page is read (Phase 5 patch P5.5).
    pub fn messages_page(
        &self,
        group: &[u8],
        from: PageFrom,
        service: bool,
        max: usize,
        bytes: usize,
    ) -> Result<MessagePage> {
        let (at, back) = match from {
            PageFrom::End => (i64::MAX, true),
            PageFrom::Before(p) => (p, true),
            PageFrom::After(p) => (p, false),
        };
        let (cmp, order) = if back { ("<", "DESC") } else { (">", "ASC") };
        let mut st = self.c().prepare_cached(&format!(
            "SELECT {MESSAGE}, seq, length(payload) FROM messages
             WHERE group_id = ?1 AND seq {cmp} ?2 AND (?3 OR kind <> ?4)
             ORDER BY seq {order}"
        ))?;
        let mut found = st.query(params![group, at, service, INIM_APP_KIND as i64])?;
        let mut page = MessagePage::default();
        let mut room = bytes;
        while let Some(r) = found.next()? {
            let long = r.get::<_, i64>(11)? as usize;
            if page.rows.len() >= max.max(1) || (long > room && !page.rows.is_empty()) {
                page.more = true;
                break;
            }
            room = room.saturating_sub(long);
            page.rows.push((r.get(10)?, message_row(r)?));
        }
        if back {
            page.rows.reverse();
        }
        Ok(page)
    }

    /// One message of `group`, with its place: what an event names (Phase 6
    /// patch P6.4).
    pub fn message(&self, group: &[u8], app_event_id: &str) -> Result<Option<(i64, MessageRow)>> {
        let mut st = self.c().prepare_cached(&format!(
            "SELECT {MESSAGE}, seq FROM messages WHERE group_id = ?1 AND app_event_id = ?2"
        ))?;
        let found = |r: &rusqlite::Row<'_>| Ok((r.get(10)?, message_row(r)?));
        Ok(st
            .query_row(params![group, app_event_id], found)
            .optional()?)
    }

    // ---- profiles / petnames ----

    pub fn profile(&self, npub: &Npub) -> Result<Option<(String, u64)>> {
        Ok(self
            .c()
            .query_row(
                "SELECT event_json, created_at FROM profiles WHERE npub = ?1",
                params![&npub[..]],
                |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)),
            )
            .optional()?)
    }

    /// Stores `event_json` if it is newer than the stored one.
    pub fn put_profile(
        &self,
        npub: &Npub,
        event_json: &str,
        created_at: u64,
        now_secs: u64,
    ) -> Result<bool> {
        let n = self.c().execute(
            "INSERT INTO profiles (npub, event_json, created_at, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (npub) DO UPDATE SET event_json = excluded.event_json,
                 created_at = excluded.created_at, updated_at = excluded.updated_at
             WHERE excluded.created_at > profiles.created_at",
            params![&npub[..], event_json, created_at as i64, now_secs as i64],
        )?;
        Ok(n == 1)
    }

    pub fn set_petname(&self, npub: &Npub, petname: &str, now_secs: u64) -> Result<()> {
        self.c().execute(
            "INSERT INTO petnames (npub, petname, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (npub) DO UPDATE SET petname = excluded.petname,
                 updated_at = excluded.updated_at",
            params![&npub[..], petname, now_secs as i64],
        )?;
        Ok(())
    }

    pub fn petname(&self, npub: &Npub) -> Result<Option<String>> {
        Ok(self
            .c()
            .query_row(
                "SELECT petname FROM petnames WHERE npub = ?1",
                params![&npub[..]],
                |r| r.get(0),
            )
            .optional()?)
    }

    // ------------------------------------------------ rejoin offers (0003)

    /// Records a Welcome this device sent (state `current`, seq 0); a known
    /// one is left as it is.
    pub fn insert_issued_offer(&self, o: &IssuedOffer, now_secs: u64) -> Result<()> {
        self.c().execute(
            "INSERT INTO offer_issued
                 (welcome_id, group_id, invitee, commit_id, seq, state, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (welcome_id) DO NOTHING",
            params![
                &o.welcome_id[..],
                o.group_id,
                &o.invitee[..],
                &o.commit_id[..],
                o.seq as i64,
                offer_state_str(o.withdrawn),
                now_secs as i64
            ],
        )?;
        Ok(())
    }

    fn issued_offers_where(&self, clause: &str, arg: &[u8]) -> Result<Vec<IssuedOffer>> {
        let mut st = self.c().prepare(&format!(
            "SELECT welcome_id, group_id, invitee, commit_id, seq, state
             FROM offer_issued WHERE {clause} ORDER BY welcome_id"
        ))?;
        let rows = st.query_map(params![arg], |r| {
            Ok(IssuedOffer {
                welcome_id: blob32(r.get(0)?)?,
                group_id: r.get(1)?,
                invitee: blob32(r.get(2)?)?,
                commit_id: blob32(r.get(3)?)?,
                seq: r.get::<_, i64>(4)? as u64,
                withdrawn: r.get::<_, String>(5)? == "withdrawn",
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The Welcomes this device sent in `group`.
    pub fn issued_offers(&self, group: &[u8]) -> Result<Vec<IssuedOffer>> {
        self.issued_offers_where("group_id = ?1", group)
    }

    pub fn issued_offer(&self, welcome_id: &[u8; 32]) -> Result<Option<IssuedOffer>> {
        Ok(self
            .issued_offers_where("welcome_id = ?1", &welcome_id[..])?
            .pop())
    }

    /// A new state of an issued offer; returns its new seq.
    pub fn set_issued_offer_state(
        &self,
        welcome_id: &[u8; 32],
        withdrawn: bool,
        now_secs: u64,
    ) -> Result<u64> {
        self.c().execute(
            "UPDATE offer_issued SET seq = seq + 1, state = ?2, updated_at = ?3
             WHERE welcome_id = ?1",
            params![&welcome_id[..], offer_state_str(withdrawn), now_secs as i64],
        )?;
        Ok(self.issued_offer(welcome_id)?.map_or(0, |o| o.seq))
    }

    pub fn seen_offer(&self, welcome_id: &[u8; 32]) -> Result<Option<SeenOffer>> {
        Ok(self
            .c()
            .query_row(
                "SELECT author, seq, state FROM offer_seen WHERE welcome_id = ?1",
                params![&welcome_id[..]],
                |r| {
                    Ok(SeenOffer {
                        author: blob32(r.get(0)?)?,
                        seq: r.get::<_, i64>(1)? as u64,
                        withdrawn: r.get::<_, String>(2)? == "withdrawn",
                    })
                },
            )
            .optional()?)
    }

    /// Keeps an author's state of a Welcome if its seq is newer than the one
    /// held (a Welcome with no row stands at `current`, seq 0). Returns
    /// whether it was kept.
    pub fn record_seen_offer(
        &self,
        welcome_id: &[u8; 32],
        seen: SeenOffer,
        now_secs: u64,
    ) -> Result<bool> {
        let held = self.seen_offer(welcome_id)?.map_or(0, |s| s.seq);
        if seen.seq <= held {
            return Ok(false);
        }
        self.c().execute(
            "INSERT INTO offer_seen (welcome_id, author, seq, state, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (welcome_id) DO UPDATE SET author = excluded.author,
                 seq = excluded.seq, state = excluded.state,
                 updated_at = excluded.updated_at",
            params![
                &welcome_id[..],
                &seen.author[..],
                seen.seq as i64,
                offer_state_str(seen.withdrawn),
                now_secs as i64
            ],
        )?;
        Ok(true)
    }

    /// Table names of the database (P1).
    pub fn tables(&self) -> Result<Vec<String>> {
        let mut st = self
            .c()
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

//! Migration 0014 (Phase 5 patch 2b): the events of the node, each written
//! with the state it reports, so that a crash leaves both or neither.

use std::cell::Cell;
use std::sync::Arc;

use rusqlite::{Connection, params};

use super::Db;
use crate::node::NodeEvent;
use crate::{Npub, Result};

/// An event as it is stored: its name, the group it is about, what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRow {
    pub kind: String,
    pub conversation: Option<Vec<u8>>,
    pub body: String,
}

/// Turns an event into its row; `None`: it is not kept. Called in the middle
/// of a transaction: it only reads what it is given, waits for nothing, and
/// takes no lock.
pub type MakeRow = Arc<dyn Fn(&NodeEvent) -> Option<EventRow> + Send + Sync>;

/// An event told, and its row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    pub seq: Option<i64>,
    pub event: NodeEvent,
}

/// How events are kept, and the time as the node was last told it.
#[derive(Default)]
pub(super) struct Log {
    pub(super) row_of: Option<MakeRow>,
    pub(super) now_ms: Cell<u64>,
}

impl std::fmt::Debug for Log {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Log")
            .field("kept", &self.row_of.is_some())
            .finish()
    }
}

/// The request a row goes with, if it is one that waits for a decision; the
/// message that was taken back.
fn subject_of(ev: &NodeEvent) -> Option<Vec<u8>> {
    match ev {
        NodeEvent::EnrollRequest { id, npub } => Some(request_subject(id, npub)),
        NodeEvent::MessageWithdrawn {
            group,
            app_event_id,
            ..
        } => Some(withdrawn_subject(group, app_event_id)),
        _ => None,
    }
}

fn withdrawn_subject(group: &[u8], app_event_id: &str) -> Vec<u8> {
    [b"withdrawn", group, app_event_id.as_bytes()].concat()
}

fn request_subject(id: &[u8; 16], npub: &Npub) -> Vec<u8> {
    [&id[..], &npub[..]].concat()
}

impl Db {
    pub(crate) fn keep_events(&mut self, row_of: Option<MakeRow>) {
        self.log.row_of = row_of;
    }

    pub(crate) fn time_is(&self, now_ms: u64) {
        self.log.now_ms.set(now_ms);
    }

    /// Writes `ev`, in the transaction that is open, if one is.
    pub(crate) fn note(&self, ev: &NodeEvent) -> Result<Option<i64>> {
        let Some(row) = self.log.row_of.as_ref().and_then(|f| f(ev)) else {
            return Ok(None);
        };
        self.c()
            .prepare_cached(
                "INSERT INTO events (at, type, conversation, subject, body)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![
                self.log.now_ms.get() as i64,
                row.kind,
                row.conversation,
                subject_of(ev),
                row.body,
            ])?;
        Ok(Some(self.c().last_insert_rowid()))
    }

    /// Whether an event says already that this message was taken back.
    pub(super) fn told_withdrawn(&self, group: &[u8], app_event_id: &str) -> Result<bool> {
        Ok(self.c().query_row(
            "SELECT EXISTS (SELECT 1 FROM events WHERE subject = ?1)",
            params![withdrawn_subject(group, app_event_id)],
            |r| r.get(0),
        )?)
    }

    /// A request that was refused leaves nothing (AC-T-30).
    pub(crate) fn forget_request(c: &Connection, id: &[u8; 16], npub: &Npub) -> Result<()> {
        c.execute(
            "DELETE FROM events WHERE subject = ?1",
            params![request_subject(id, npub)],
        )?;
        Ok(())
    }
}

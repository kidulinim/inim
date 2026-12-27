//! The log of events in the profile's database (ADR-015 §10; migrations 14
//! and 16). The node writes its events itself, with what they report. This is
//! the daemon's part: reading, the events that are not the node's, where a run
//! of the node begins and ends, and what is dropped.
//!
//! A number is given while the database is locked for writing, so whoever sees
//! an event has everything before it: nothing with a lower number is still to
//! come.

pub use rusqlite::Connection;
use rusqlite::{OptionalExtension, Row, params};

use crate::{CoreError, Result};

/// How long an event is kept (milliseconds).
pub const KEPT_MS: u64 = 30 * 86_400_000;
/// No more than so many are kept.
pub const KEPT: u64 = 100_000;
/// Dropped at a time, so that nobody waits for it.
pub const DROPPED_AT_ONCE: usize = 1000;

/// The log itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Log {
    pub id: [u8; 8],
    /// The last number given (0: none yet), also when that event is gone.
    pub last: u64,
    /// Events up to this number were dropped.
    pub dropped: u64,
}

/// An event as it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub seq: u64,
    /// Unix milliseconds.
    pub at: u64,
    pub kind: String,
    /// What it says: a JSON object.
    pub body: String,
}

/// What the daemon writes: a type and a JSON object.
pub type Said<'a> = (&'a str, &'a str);

pub fn log(conn: &Connection) -> Result<Log> {
    let (id, dropped): (Vec<u8>, i64) =
        conn.query_row("SELECT id, dropped FROM event_log", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    let last: Option<i64> = conn
        .query_row(
            "SELECT seq FROM sqlite_sequence WHERE name = 'events'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(Log {
        id: id
            .try_into()
            .map_err(|_| CoreError::Integrity("the event log's id".into()))?,
        last: last.unwrap_or(0) as u64,
        dropped: dropped as u64,
    })
}

fn event(r: &Row<'_>) -> rusqlite::Result<Event> {
    Ok(Event {
        seq: r.get::<_, i64>(0)? as u64,
        at: r.get::<_, i64>(1)? as u64,
        kind: r.get(2)?,
        body: r.get(3)?,
    })
}

/// The number as the database has it: one higher than it can give is after
/// all of them.
fn number(seq: u64) -> i64 {
    i64::try_from(seq).unwrap_or(i64::MAX)
}

/// The events after `seq`, the oldest first, at most `n`.
pub fn after(conn: &Connection, seq: u64, n: usize) -> Result<Vec<Event>> {
    let mut st = conn
        .prepare("SELECT seq, at, type, body FROM events WHERE seq > ?1 ORDER BY seq LIMIT ?2")?;
    let rows = st.query_map(params![number(seq), n as i64], event)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The events up to `seq`, the youngest first, at most `n`.
pub fn up_to(conn: &Connection, seq: u64, n: usize) -> Result<Vec<Event>> {
    let mut st = conn.prepare(
        "SELECT seq, at, type, body FROM events WHERE seq <= ?1 ORDER BY seq DESC LIMIT ?2",
    )?;
    let rows = st.query_map(params![number(seq), n as i64], event)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Writes an event that is not the node's. Its number.
pub fn write(conn: &Connection, at: u64, said: Said<'_>) -> Result<u64> {
    write_about(conn, at, None, said)
}

/// The same about a conversation: the event goes with it.
pub fn write_about(
    conn: &Connection,
    at: u64,
    conversation: Option<&[u8]>,
    (kind, body): Said<'_>,
) -> Result<u64> {
    conn.execute(
        "INSERT INTO events (at, type, conversation, body) VALUES (?1, ?2, ?3, ?4)",
        params![at as i64, kind, conversation, body],
    )?;
    Ok(conn.last_insert_rowid() as u64)
}

/// The same, unless the last event says just that: a node that cannot run is
/// started with every call, and must not push out what happened before.
pub fn write_news(conn: &Connection, at: u64, said: Said<'_>) -> Result<()> {
    let last = up_to(conn, u64::MAX, 1)?;
    if last.first().map(|e| (&*e.kind, &*e.body)) != Some(said) {
        write(conn, at, said)?;
    }
    Ok(())
}

/// A run of the node begins, before the node is there. When the last one
/// ended without a word, by a crash or a kill, `unsure` is written: something
/// may have changed that no event tells of. Once, until a node is there
/// again: only that can show what there is. Its number.
pub fn run_begins(conn: &Connection, at: u64, unsure: Said<'_>) -> Result<Option<u64>> {
    let tx = conn.unchecked_transaction()?;
    let last: i64 = tx.query_row("SELECT running FROM event_log", [], |r| r.get(0))?;
    tx.execute(
        "UPDATE event_log SET running = ?1",
        [if last == 0 { 1 } else { 2 }],
    )?;
    let seq = (last == 1).then(|| write(&tx, at, unsure)).transpose()?;
    tx.commit()?;
    Ok(seq)
}

/// The node is there; `first` says so.
pub fn runs(conn: &Connection, at: u64, first: Said<'_>) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("UPDATE event_log SET running = 1", [])?;
    write(&tx, at, first)?;
    tx.commit()?;
    Ok(())
}

/// A run has ended as it should, with `last`, its last event. Its number.
pub fn run_ends(conn: &Connection, at: u64, last: Said<'_>) -> Result<u64> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("UPDATE event_log SET running = 0", [])?;
    let seq = write(&tx, at, last)?;
    tx.commit()?;
    Ok(seq)
}

/// Drops the oldest of what is too old or too much, at most
/// [`DROPPED_AT_ONCE`], and none before one that is older. How many.
pub fn drop_old(conn: &Connection, now: u64) -> Result<usize> {
    let tx = conn.unchecked_transaction()?;
    let too_many = log(&tx)?.last.saturating_sub(KEPT);
    let oldest: Vec<(i64, i64)> = {
        let mut st = tx.prepare("SELECT seq, at FROM events ORDER BY seq LIMIT ?1")?;
        let rows = st.query_map([DROPPED_AT_ONCE as i64], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let old =
        |seq: i64, at: i64| seq as u64 <= too_many || (at as u64).saturating_add(KEPT_MS) <= now;
    let goes: Vec<i64> = oldest
        .into_iter()
        .map_while(|(seq, at)| old(seq, at).then_some(seq))
        .collect();
    let Some(last) = goes.last() else {
        return Ok(0);
    };
    tx.execute("DELETE FROM events WHERE seq <= ?1", [last])?;
    tx.execute("UPDATE event_log SET dropped = ?1", [last])?;
    tx.commit()?;
    Ok(goes.len())
}

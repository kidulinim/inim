//! Migration 0010 (Phase 4 WP4 patch D10): the request box (ADR-024): the
//! people I look for, where my requests lie, the requests found in my own
//! box, and its reading.

use inim_wire::request_box::Cell;
use rusqlite::{Connection, OptionalExtension, params};
use zeroize::Zeroizing;

use super::{Db, arr32};
use crate::keeper::{Health, Place};
use crate::{NodeError, Npub, Result};

fn arr16(v: Vec<u8>) -> rusqlite::Result<[u8; 16]> {
    v.try_into().map_err(|_| {
        rusqlite::Error::InvalidColumnType(0, "16 bytes".into(), rusqlite::types::Type::Blob)
    })
}

/// Whether and how often I read my box without being asked to (ADR-024
/// "The owner").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoxReading {
    /// Nobody finds me by npub: the default for agents and headless nodes.
    #[default]
    Off,
    /// Once a day: for a person's device.
    Daily,
    /// Once an hour: only for a node that runs around the clock (its
    /// readings tell nobody when it is switched on).
    Hourly,
}

impl BoxReading {
    fn as_str(self) -> &'static str {
        match self {
            BoxReading::Off => "off",
            BoxReading::Daily => "daily",
            BoxReading::Hourly => "hourly",
        }
    }
}

/// A person I look for (`box_search`).
#[derive(Clone)]
pub struct SearchRow {
    pub id: [u8; 16],
    pub npub: Npub,
    /// The signed request, while the search is open. Secret.
    pub request: Option<Zeroizing<Vec<u8>>>,
    pub created_at: u64,
    pub expires_at: u64,
    /// `open`, `found`, `expired`, `withdrawn`.
    pub state: String,
    pub health: Health,
    pub checked_day: Option<u32>,
    /// Milliseconds.
    pub live_until: u64,
    pub to_wipe: bool,
    /// The person was a contact, and I agreed that whoever answers may take
    /// the place of that (Phase 5 patch P5.5).
    pub again: bool,
}

impl std::fmt::Debug for SearchRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "SearchRow {{ state: {}, {:?} }}",
            self.state, self.health
        )
    }
}

/// A request found in my box (`box_request`).
#[derive(Clone)]
pub struct BoxRequestRow {
    pub npub: Npub,
    pub id: [u8; 16],
    /// While `pending`.
    pub request: Option<Zeroizing<Vec<u8>>>,
    /// When its seeker wrote it (s).
    pub created_at: u64,
    pub expires_at: u64,
    /// `pending`, `rejected`, `used`.
    pub state: String,
    pub received_at: u64,
}

impl std::fmt::Debug for BoxRequestRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BoxRequestRow {{ state: {} }}", self.state)
    }
}

fn health_str(h: Health) -> &'static str {
    match h {
        Health::Placing => "placing",
        Health::Kept => "kept",
        Health::TodayOnly => "today_only",
        Health::Blocked => "blocked",
    }
}

fn health_of(s: &str) -> Health {
    match s {
        "kept" => Health::Kept,
        "today_only" => Health::TodayOnly,
        "blocked" => Health::Blocked,
        _ => Health::Placing,
    }
}

const SEARCH_COLS: &str = "id, npub, request, created_at, expires_at, state, health, \
     checked_day, live_until, to_wipe, again";

fn search_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SearchRow> {
    Ok(SearchRow {
        id: arr16(r.get(0)?)?,
        npub: arr32(r.get(1)?)?,
        request: r.get::<_, Option<Vec<u8>>>(2)?.map(Zeroizing::new),
        created_at: r.get::<_, i64>(3)? as u64,
        expires_at: r.get::<_, i64>(4)? as u64,
        state: r.get(5)?,
        health: health_of(&r.get::<_, String>(6)?),
        checked_day: r.get::<_, Option<i64>>(7)?.map(|v| v as u32),
        live_until: r.get::<_, i64>(8)? as u64,
        to_wipe: r.get::<_, i64>(9)? != 0,
        again: r.get(10)?,
    })
}

const REQUEST_COLS: &str = "npub, id, request, created_at, expires_at, state, received_at";

fn request_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<BoxRequestRow> {
    Ok(BoxRequestRow {
        npub: arr32(r.get(0)?)?,
        id: arr16(r.get(1)?)?,
        request: r.get::<_, Option<Vec<u8>>>(2)?.map(Zeroizing::new),
        created_at: r.get::<_, i64>(3)? as u64,
        expires_at: r.get::<_, i64>(4)? as u64,
        state: r.get(5)?,
        received_at: r.get::<_, i64>(6)? as u64,
    })
}

impl Db {
    // ---- box_search ----

    pub(crate) fn insert_search(c: &Connection, s: &SearchRow, now_secs: u64) -> Result<()> {
        c.execute(
            "INSERT INTO box_search (id, npub, request, created_at, expires_at, state, health,
                 checked_day, live_until, to_wipe, updated_at, again)
             VALUES (?1, ?2, ?3, ?4, ?5, 'open', 'placing', NULL, ?6, 0, ?7, ?8)",
            params![
                &s.id[..],
                &s.npub[..],
                s.request.as_ref().map(|r| &r[..]),
                s.created_at as i64,
                s.expires_at as i64,
                s.live_until as i64,
                now_secs as i64,
                s.again
            ],
        )?;
        Ok(())
    }

    /// The people I look for and looked for, oldest first.
    pub fn searches(&self) -> Result<Vec<SearchRow>> {
        let mut st = self.c().prepare(&format!(
            "SELECT {SEARCH_COLS} FROM box_search ORDER BY created_at, id"
        ))?;
        let rows = st.query_map([], search_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn search(&self, id: &[u8; 16]) -> Result<Option<SearchRow>> {
        Ok(self
            .c()
            .query_row(
                &format!("SELECT {SEARCH_COLS} FROM box_search WHERE id = ?1"),
                params![&id[..]],
                search_row,
            )
            .optional()?)
    }

    /// My open search for `npub` (at most one).
    pub fn open_search(&self, npub: &Npub) -> Result<Option<SearchRow>> {
        Ok(self
            .c()
            .query_row(
                &format!("SELECT {SEARCH_COLS} FROM box_search WHERE npub = ?1 AND state = 'open'"),
                params![&npub[..]],
                search_row,
            )
            .optional()?)
    }

    /// Ends an open search (`found`, `expired`, `withdrawn`): its secret
    /// request goes; its cells are to be wiped if any lie anywhere.
    pub(crate) fn end_search(
        c: &Connection,
        id: &[u8; 16],
        state: &str,
        now_secs: u64,
    ) -> Result<()> {
        c.execute(
            "UPDATE box_search SET state = ?2, request = NULL, updated_at = ?3,
                 to_wipe = EXISTS (SELECT 1 FROM box_cell WHERE id = ?1)
             WHERE id = ?1 AND state = 'open'",
            params![&id[..], state, now_secs as i64],
        )?;
        Ok(())
    }

    pub(crate) fn set_search_health(c: &Connection, id: &[u8; 16], h: Health) -> Result<()> {
        c.execute(
            "UPDATE box_search SET health = ?2 WHERE id = ?1",
            params![&id[..], health_str(h)],
        )?;
        Ok(())
    }

    pub(crate) fn set_search_checked(c: &Connection, id: &[u8; 16], day: u32) -> Result<()> {
        c.execute(
            "UPDATE box_search SET checked_day = ?2 WHERE id = ?1",
            params![&id[..], day],
        )?;
        Ok(())
    }

    pub(crate) fn set_search_live(c: &Connection, id: &[u8; 16], until_ms: u64) -> Result<()> {
        c.execute(
            "UPDATE box_search SET live_until = ?2 WHERE id = ?1",
            params![&id[..], until_ms as i64],
        )?;
        Ok(())
    }

    /// No cell of an ended search lies anywhere any more.
    pub(crate) fn search_wiped(c: &Connection, id: &[u8; 16]) -> Result<()> {
        c.execute("DELETE FROM box_cell WHERE id = ?1", params![&id[..]])?;
        c.execute(
            "UPDATE box_search SET to_wipe = 0 WHERE id = ?1",
            params![&id[..]],
        )?;
        Ok(())
    }

    // ---- box_cell ----

    pub fn box_cells(&self, id: &[u8; 16]) -> Result<Vec<Place>> {
        let mut st = self.c().prepare(
            "SELECT day, copy, slot, cell FROM box_cell WHERE id = ?1 ORDER BY day, copy",
        )?;
        let rows = st.query_map(params![&id[..]], |r| {
            Ok((
                r.get::<_, i64>(0)? as u32,
                r.get::<_, i64>(1)? as u8,
                r.get::<_, i64>(2)? as u8,
                r.get::<_, Vec<u8>>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (day, copy, slot, cell) = row?;
            let cell = Cell::from_bytes(&cell).map_err(|_| NodeError::Db("box cell".into()))?;
            out.push(Place {
                day,
                copy,
                slot,
                cell,
            });
        }
        Ok(out)
    }

    pub(crate) fn put_box_cell(c: &Connection, id: &[u8; 16], p: &Place) -> Result<()> {
        c.execute(
            "INSERT OR REPLACE INTO box_cell (id, day, copy, slot, cell)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![&id[..], p.day, p.copy, p.slot, p.cell.as_bytes()],
        )?;
        Ok(())
    }

    pub(crate) fn delete_box_cell(c: &Connection, id: &[u8; 16], day: u32, copy: u8) -> Result<()> {
        c.execute(
            "DELETE FROM box_cell WHERE id = ?1 AND day = ?2 AND copy = ?3",
            params![&id[..], day, copy],
        )?;
        Ok(())
    }

    // ---- box_request ----

    pub(crate) fn insert_box_request(c: &Connection, r: &BoxRequestRow) -> Result<()> {
        c.execute(
            "INSERT INTO box_request (npub, id, request, created_at, expires_at, state,
                 received_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                &r.npub[..],
                &r.id[..],
                r.request.as_ref().map(|r| &r[..]),
                r.created_at as i64,
                r.expires_at as i64,
                &r.state,
                r.received_at as i64
            ],
        )?;
        Ok(())
    }

    /// The requests found in my box, oldest first.
    pub fn box_requests(&self) -> Result<Vec<BoxRequestRow>> {
        let mut st = self.c().prepare(&format!(
            "SELECT {REQUEST_COLS} FROM box_request ORDER BY received_at, npub, id"
        ))?;
        let rows = st.query_map([], request_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn box_request(&self, npub: &Npub, id: &[u8; 16]) -> Result<Option<BoxRequestRow>> {
        Ok(self
            .c()
            .query_row(
                &format!("SELECT {REQUEST_COLS} FROM box_request WHERE npub = ?1 AND id = ?2"),
                params![&npub[..], &id[..]],
                request_row,
            )
            .optional()?)
    }

    /// Settles a pending request (`rejected`, `used`): only its npub, id and
    /// term are kept.
    pub(crate) fn settle_box_request(
        c: &Connection,
        npub: &Npub,
        id: &[u8; 16],
        state: &str,
    ) -> Result<()> {
        c.execute(
            "UPDATE box_request SET state = ?3, request = NULL WHERE npub = ?1 AND id = ?2",
            params![&npub[..], &id[..], state],
        )?;
        Ok(())
    }

    pub(crate) fn delete_box_request(c: &Connection, npub: &Npub, id: &[u8; 16]) -> Result<()> {
        c.execute(
            "DELETE FROM box_request WHERE npub = ?1 AND id = ?2",
            params![&npub[..], &id[..]],
        )?;
        Ok(())
    }

    // ---- box_arrival ----

    pub(crate) fn add_box_arrival(c: &Connection, at: u64, since: u64) -> Result<()> {
        c.execute(
            "DELETE FROM box_arrival WHERE at < ?1",
            params![since as i64],
        )?;
        c.execute(
            "INSERT INTO box_arrival (at) VALUES (?1)",
            params![at as i64],
        )?;
        Ok(())
    }

    /// Requests taken into the queue at or after `since` (s).
    pub fn box_arrivals_since(&self, since: u64) -> Result<u64> {
        Ok(self.c().query_row(
            "SELECT count(*) FROM box_arrival WHERE at >= ?1",
            params![since as i64],
            |r| r.get::<_, i64>(0),
        )? as u64)
    }

    // ---- box_reading ----

    /// How I read my box, and when a floodfill last answered (ms).
    pub fn box_reading(&self) -> Result<(BoxReading, Option<u64>)> {
        let row = self
            .c()
            .query_row("SELECT mode, read_at FROM box_reading", [], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
            })
            .optional()?;
        Ok(match row {
            None => (BoxReading::Off, None),
            Some((m, at)) => (
                match m.as_str() {
                    "daily" => BoxReading::Daily,
                    "hourly" => BoxReading::Hourly,
                    _ => BoxReading::Off,
                },
                at.map(|v| v as u64),
            ),
        })
    }

    pub(crate) fn set_box_reading(c: &Connection, m: BoxReading) -> Result<()> {
        c.execute(
            "INSERT INTO box_reading (one, mode) VALUES (1, ?1)
             ON CONFLICT (one) DO UPDATE SET mode = ?1",
            params![m.as_str()],
        )?;
        Ok(())
    }

    pub(crate) fn set_box_read_at(c: &Connection, at_ms: u64) -> Result<()> {
        c.execute("UPDATE box_reading SET read_at = ?1", params![at_ms as i64])?;
        Ok(())
    }
}

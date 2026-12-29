//! Migration 0021 (E-13, the node's part): my stream key for each contact, its
//! key for me, and what is still to be said (docs/plans/e13-node.md).

use rusqlite::{Connection, OptionalExtension, params};
use zeroize::Zeroizing;

use super::{Db, MessageRow, arr32};
use crate::stream_keys::{Pair, Told};
use crate::{Npub, Result};

/// The public half of the key with this seed.
pub(crate) fn public_of(seed: &[u8; 32]) -> [u8; 32] {
    ed25519_dalek::SigningKey::from_bytes(seed)
        .verifying_key()
        .to_bytes()
}

/// What is kept of one contact. In `pair` my key is its public half.
#[derive(Clone, Default)]
pub(crate) struct StreamKeyRow {
    pub pair: Pair<[u8; 32]>,
    pub seed: Option<Zeroizing<[u8; 32]>>,
    /// The last message with my key: its group and app event id.
    pub message: Option<(Vec<u8>, String)>,
}

/// What became of a message for one recipient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arrival {
    OnWay,
    Arrived,
    Never,
}

/// The column `told`: arrived in the first millisecond of 1970 is on its way.
fn told_of(t: Option<i64>) -> Told {
    match t {
        None => Told::Never,
        Some(0) => Told::OnWay,
        Some(t) => Told::At(t as u64),
    }
}

impl Db {
    pub(crate) fn stream_key(&self, npub: &Npub) -> Result<Option<StreamKeyRow>> {
        let mut st = self.c().prepare_cached(
            "SELECT seed, number, their_key, their_number, told, group_id, app_event_id,
                    again, above, said_again_at, made_anew_at, sought, sought_at, without
             FROM stream_key WHERE npub = ?1",
        )?;
        let time = |t: Option<i64>| t.map(|t| t as u64);
        Ok(st
            .query_row(params![&npub[..]], |r| {
                // (from SQLite's own memory into what is wiped, no copy between)
                let mut seed = None;
                if let (Some(s), Some(n)) = (
                    r.get_ref(0)?.as_blob_or_null()?,
                    r.get::<_, Option<i64>>(1)?,
                ) {
                    let mut k = Zeroizing::new([0; 32]);
                    if s.len() != k.len() {
                        return Err(rusqlite::Error::InvalidColumnType(
                            0,
                            "seed".into(),
                            rusqlite::types::Type::Blob,
                        ));
                    }
                    k.copy_from_slice(s);
                    seed = Some((k, n as u64));
                }
                let theirs = match (r.get(2)?, r.get::<_, Option<i64>>(3)?) {
                    (Some(k), Some(n)) => Some((n as u64, arr32(k)?)),
                    _ => None,
                };
                let message = match (r.get(5)?, r.get(6)?) {
                    (Some(g), Some(a)) => Some((g, a)),
                    _ => None,
                };
                Ok(StreamKeyRow {
                    pair: Pair {
                        mine: seed.as_ref().map(|(s, n)| (*n, public_of(s))),
                        theirs,
                        told: told_of(r.get(4)?),
                        again: r.get(7)?,
                        above: r.get::<_, i64>(8)? as u64,
                        said_again: time(r.get(9)?),
                        made_anew: time(r.get(10)?),
                        sought: r.get(11)?,
                        sought_at: time(r.get(12)?),
                        without: r.get(13)?,
                    },
                    seed: seed.map(|(s, _)| s),
                    message,
                })
            })
            .optional()?)
    }

    pub(crate) fn put_stream_key(c: &Connection, npub: &Npub, row: &StreamKeyRow) -> Result<()> {
        let p = &row.pair;
        let told = match p.told {
            Told::Never => None,
            Told::OnWay => Some(0),
            Told::At(t) => Some((t as i64).max(1)),
        };
        let time = |t: Option<u64>| t.map(|t| t as i64);
        c.execute(
            "INSERT INTO stream_key (npub, seed, number, their_key, their_number, told, group_id,
                 app_event_id, again, above, said_again_at, made_anew_at, sought, sought_at,
                 without)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT (npub) DO UPDATE SET seed = excluded.seed, number = excluded.number,
                 their_key = excluded.their_key, their_number = excluded.their_number,
                 told = excluded.told, group_id = excluded.group_id,
                 app_event_id = excluded.app_event_id, again = excluded.again,
                 above = excluded.above, said_again_at = excluded.said_again_at,
                 made_anew_at = excluded.made_anew_at, sought = excluded.sought,
                 sought_at = excluded.sought_at, without = excluded.without",
            params![
                &npub[..],
                row.seed.as_ref().map(|s| &s[..]),
                p.mine.map(|m| m.0 as i64),
                p.theirs.as_ref().map(|t| &t.1[..]),
                p.theirs.map(|t| t.0 as i64),
                told,
                row.message.as_ref().map(|m| &m.0),
                row.message.as_ref().map(|m| &m.1),
                p.again,
                p.above as i64,
                time(p.said_again),
                time(p.made_anew),
                p.sought,
                time(p.sought_at),
                p.without,
            ],
        )?;
        Ok(())
    }

    /// The message `own` that says my key as `row` has it is written, and waits
    /// to be sent.
    pub(crate) fn say_stream_key(
        &self,
        npub: &Npub,
        row: &StreamKeyRow,
        own: &MessageRow,
        now_secs: u64,
    ) -> Result<()> {
        self.tx(|c| {
            self.insert_own(own, now_secs)?;
            Db::put_stream_key(c, npub, row)
        })
    }

    /// Both keys go: the contact's access ended, or it is made anew.
    pub(crate) fn forget_stream_key(c: &Connection, npub: &Npub) -> Result<()> {
        c.execute("DELETE FROM stream_key WHERE npub = ?1", params![&npub[..]])?;
        Ok(())
    }

    /// Whether `npub` had access to a lane of mine and has none any more.
    pub(crate) fn access_ended(&self, npub: &Npub) -> Result<bool> {
        let hit = self.c().query_row(
            "SELECT 1 FROM peer_auth WHERE npub = ?1 AND state = 'blocked'",
            params![&npub[..]],
            |_| Ok(()),
        );
        Ok(hit.optional()?.is_some())
    }

    /// Those with a key on its way, or one still to be said.
    pub(crate) fn stream_keys_owed(&self) -> Result<Vec<Npub>> {
        let mut st = self.c().prepare(
            "SELECT npub FROM stream_key WHERE told = 0 OR again = 1 OR above > 0 ORDER BY npub",
        )?;
        let rows = st.query_map([], |r| arr32(r.get(0)?))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// What became of my message `app_event_id` for `npub`; one that is not
    /// there any more never arrived.
    pub(crate) fn arrival(&self, group: &[u8], app_event_id: &str, npub: &Npub) -> Result<Arrival> {
        let state: Option<String> = self
            .c()
            .query_row(
                "SELECT coalesce(d.state, 'waiting') FROM messages m
                     LEFT JOIN delivery d ON d.group_id = m.group_id
                         AND d.app_event_id = m.app_event_id AND d.npub = ?3
                 WHERE m.group_id = ?1 AND m.app_event_id = ?2",
                params![group, app_event_id, &npub[..]],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match state.as_deref() {
            Some("delivered") => Arrival::Arrived,
            None | Some("failed") => Arrival::Never,
            Some(_) => Arrival::OnWay,
        })
    }
}

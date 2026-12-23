//! Migration 0010 (Phase 4 WP4 patch D10): contacts that ask to be added
//! again, and the groups shared before an enrollment began.

use rusqlite::{Connection, OptionalExtension, params};
use zeroize::Zeroizing;

use super::{Db, arr32};
use crate::{Npub, Result};

/// A contact of mine that lost me and asked again (`asked_again`).
#[derive(Clone)]
pub struct AskedAgainRow {
    pub npub: Npub,
    /// Of the newest such request; none written at or before it asks again.
    pub created_at: u64,
    /// The request while it waits for my decision.
    pub waiting: Option<AskedAgain>,
    pub received_at: u64,
}

#[derive(Clone)]
pub struct AskedAgain {
    /// Through a public link; else through a one-time invitation.
    pub link: bool,
    pub id: [u8; 16],
    /// The `ENROLL_REQ` body as it came. Secret (`kAB_priv`).
    pub request: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for AskedAgainRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AskedAgainRow {{ waiting: {:?} }}", self.waiting)
    }
}

impl std::fmt::Debug for AskedAgain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AskedAgain {{ link: {} }}", self.link)
    }
}

impl Db {
    pub(crate) fn put_asked_again(c: &Connection, r: &AskedAgainRow) -> Result<()> {
        let w = r.waiting.as_ref();
        c.execute(
            "INSERT OR REPLACE INTO asked_again (npub, created_at, link, id, request, received_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                &r.npub[..],
                r.created_at as i64,
                w.map(|w| w.link),
                w.map(|w| &w.id[..]),
                w.map(|w| &w.request[..]),
                r.received_at as i64
            ],
        )?;
        Ok(())
    }

    pub(crate) fn delete_asked_again(c: &Connection, npub: &Npub) -> Result<()> {
        c.execute(
            "DELETE FROM asked_again WHERE npub = ?1",
            params![&npub[..]],
        )?;
        Ok(())
    }

    /// Oldest first.
    pub fn asked_again_all(&self) -> Result<Vec<AskedAgainRow>> {
        let mut st = self.c().prepare(
            "SELECT npub, created_at, link, id, request, received_at FROM asked_again
             ORDER BY received_at, npub",
        )?;
        let rows = st.query_map([], |r| {
            let (link, id, request): (Option<bool>, Option<Vec<u8>>, Option<Vec<u8>>) =
                (r.get(2)?, r.get(3)?, r.get(4)?);
            let id = id.and_then(|v| <[u8; 16]>::try_from(v).ok());
            Ok(AskedAgainRow {
                npub: arr32(r.get(0)?)?,
                created_at: r.get::<_, i64>(1)? as u64,
                waiting: match (link, id, request) {
                    (Some(link), Some(id), Some(b)) => Some(AskedAgain {
                        link,
                        id,
                        request: Zeroizing::new(b),
                    }),
                    _ => None,
                },
                received_at: r.get::<_, i64>(5)? as u64,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn asked_again(&self, npub: &Npub) -> Result<Option<AskedAgainRow>> {
        Ok(self
            .asked_again_all()?
            .into_iter()
            .find(|r| r.npub == *npub))
    }

    /// When `npub` was placed in the lane it is in (s).
    pub fn placed_at(&self, npub: &Npub) -> Result<Option<u64>> {
        Ok(self
            .c()
            .query_row(
                "SELECT placed_at FROM peer_lane WHERE npub = ?1",
                params![&npub[..]],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .map(|v| v as u64))
    }

    // ---- group_before ----

    /// An enrollment with `npub` begins; `groups`: those we share already.
    pub(crate) fn put_groups_before(c: &Connection, npub: &Npub, groups: &[Vec<u8>]) -> Result<()> {
        c.execute(
            "DELETE FROM group_before WHERE npub = ?1",
            params![&npub[..]],
        )?;
        for g in groups {
            c.execute(
                "INSERT INTO group_before (npub, group_id) VALUES (?1, ?2)",
                params![&npub[..], &g[..]],
            )?;
        }
        Ok(())
    }

    pub fn groups_before(&self, npub: &Npub) -> Result<Vec<Vec<u8>>> {
        let mut st = self
            .c()
            .prepare("SELECT group_id FROM group_before WHERE npub = ?1")?;
        let rows = st.query_map(params![&npub[..]], |r| r.get::<_, Vec<u8>>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

//! `settings`: the contacts whose payloads this node cannot read (Phase 5 patch
//! P5.6). One card of a later version may be all there ever is of it.

use rusqlite::params;

use super::Db;
use crate::{Npub, Result};

/// The key is this and the npub in hex, the value `[theirs, build]`: their
/// version, and the build of mine that could not read it.
const KEY: &str = "protocol.";
const BUILD: &str = env!("CARGO_PKG_VERSION");

fn key(npub: &Npub) -> String {
    let hex: String = npub.iter().map(|b| format!("{b:02x}")).collect();
    format!("{KEY}{hex}")
}

impl Db {
    pub(crate) fn put_unread_version(&self, npub: &Npub, theirs: u64, now_secs: u64) -> Result<()> {
        self.c().execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value,
                 updated_at = excluded.updated_at",
            params![
                key(npub),
                format!("[{theirs},\"{BUILD}\"]"),
                now_secs as i64
            ],
        )?;
        Ok(())
    }

    pub(crate) fn no_unread_version(&self, npub: &Npub) -> Result<()> {
        self.c()
            .execute("DELETE FROM settings WHERE key = ?1", params![key(npub)])?;
        Ok(())
    }

    /// The version of theirs, of each of `contacts` it is known of. What
    /// another build could not read this one may: that is gone.
    pub(crate) fn unread_versions(&self, contacts: &[Npub]) -> Result<Vec<(Npub, u64)>> {
        let mut st = self.c().prepare(
            "SELECT key, json_extract(value, '$[0]'), json_extract(value, '$[1]') = ?2
             FROM settings WHERE substr(key, 1, length(?1)) = ?1",
        )?;
        let rows = st
            .query_map(params![KEY, BUILD], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get(2)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut out = Vec::new();
        for (k, theirs, mine) in rows {
            match contacts.iter().find(|n| key(n) == k) {
                Some(n) if mine => out.push((*n, theirs as u64)),
                _ => {
                    self.c()
                        .execute("DELETE FROM settings WHERE key = ?1", params![k])?;
                }
            }
        }
        Ok(out)
    }
}

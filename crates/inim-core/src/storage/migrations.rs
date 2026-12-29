//! Transactional schema migrations (spec §9.1, AC-P2-D06).
//!
//! Rules:
//! - migrations are numbered 1, 2, 3, … with no gaps and applied in order;
//! - each one runs in its own IMMEDIATE transaction together with its row in
//!   `schema_migrations` and `PRAGMA user_version`; a failure rolls back that
//!   migration completely and leaves the database at the previous version;
//! - a database that records a version this build does not know is refused
//!   (`schema_too_new`): never downgrade, never guess;
//! - each applied migration's SHA-256 is stored; a released migration whose
//!   text changed is refused (`storage_integrity`).
//!
//! MDK's own tables (Phase 3) are migrated by MDK; this runner only owns the
//! INIM tables and the `schema_migrations` table named in §9.1.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use sha2::{Digest, Sha256};

use crate::{CoreError, Result};

#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub sql: &'static str,
}

impl Migration {
    pub fn checksum(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(self.version.to_be_bytes());
        h.update(self.name.as_bytes());
        h.update([0]);
        h.update(self.sql.as_bytes());
        h.finalize().into()
    }
}

/// The INIM schema. Append only.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "initial",
        sql: include_str!("../../migrations/0001_initial.sql"),
    },
    Migration {
        version: 2,
        name: "phase3_binding",
        sql: include_str!("../../migrations/0002_phase3_binding.sql"),
    },
    Migration {
        version: 3,
        name: "offer_state",
        sql: include_str!("../../migrations/0003_offer_state.sql"),
    },
    Migration {
        version: 4,
        name: "contacts",
        sql: include_str!("../../migrations/0004_contacts.sql"),
    },
    Migration {
        version: 5,
        name: "links",
        sql: include_str!("../../migrations/0005_links.sql"),
    },
    Migration {
        version: 6,
        name: "rotation",
        sql: include_str!("../../migrations/0006_rotation.sql"),
    },
    Migration {
        version: 7,
        name: "offers",
        sql: include_str!("../../migrations/0007_offers.sql"),
    },
    Migration {
        version: 8,
        name: "offer_expiry",
        sql: include_str!("../../migrations/0008_offer_expiry.sql"),
    },
    Migration {
        version: 9,
        name: "invite_revoked",
        sql: include_str!("../../migrations/0009_invite_revoked.sql"),
    },
    Migration {
        version: 10,
        name: "request_box",
        sql: include_str!("../../migrations/0010_request_box.sql"),
    },
    Migration {
        version: 11,
        name: "delivery",
        sql: include_str!("../../migrations/0011_delivery.sql"),
    },
    Migration {
        version: 12,
        name: "changes",
        sql: include_str!("../../migrations/0012_changes.sql"),
    },
    Migration {
        version: 13,
        name: "agents",
        sql: include_str!("../../migrations/0013_agents.sql"),
    },
    Migration {
        version: 14,
        name: "conversations_events",
        sql: include_str!("../../migrations/0014_conversations_events.sql"),
    },
    Migration {
        version: 15,
        name: "texts",
        sql: include_str!("../../migrations/0015_texts.sql"),
    },
    Migration {
        version: 16,
        name: "event_log",
        sql: include_str!("../../migrations/0016_event_log.sql"),
    },
    Migration {
        version: 17,
        name: "group_log",
        sql: include_str!("../../migrations/0017_group_log.sql"),
    },
    Migration {
        version: 18,
        name: "approvals",
        sql: include_str!("../../migrations/0018_approvals.sql"),
    },
    Migration {
        version: 19,
        name: "own_conversations",
        sql: include_str!("../../migrations/0019_own_conversations.sql"),
    },
    Migration {
        version: 20,
        name: "receipts",
        sql: include_str!("../../migrations/0020_receipts.sql"),
    },
    Migration {
        version: 21,
        name: "stream_keys",
        sql: include_str!("../../migrations/0021_stream_keys.sql"),
    },
];

/// Highest schema version this build knows.
pub fn latest(list: &[Migration]) -> i64 {
    list.last().map_or(0, |m| m.version)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub from: i64,
    pub to: i64,
    pub applied: Vec<i64>,
}

const BOOKKEEPING: &str = "CREATE TABLE IF NOT EXISTS schema_migrations (
    version     INTEGER PRIMARY KEY,
    name        TEXT    NOT NULL,
    checksum    BLOB    NOT NULL CHECK (length(checksum) = 32),
    applied_at  INTEGER NOT NULL
) STRICT;";

fn check_list(list: &[Migration]) -> Result<()> {
    for (i, m) in list.iter().enumerate() {
        if m.version != i as i64 + 1 {
            return Err(CoreError::Internal(format!(
                "migration list is not 1..n without gaps (entry {i} has version {})",
                m.version
            )));
        }
    }
    Ok(())
}

/// Current version recorded in the database (0 for a new database).
pub fn current_version(conn: &Connection) -> Result<i64> {
    let has_table: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations')",
        [],
        |r| r.get(0),
    )?;
    if !has_table {
        return Ok(0);
    }
    Ok(conn
        .query_row("SELECT max(version) FROM schema_migrations", [], |r| {
            r.get::<_, Option<i64>>(0)
        })
        .optional()?
        .flatten()
        .unwrap_or(0))
}

/// Verifies the recorded history against `list` without changing anything.
pub fn verify(conn: &Connection, list: &[Migration]) -> Result<i64> {
    check_list(list)?;
    let current = current_version(conn)?;
    if current == 0 {
        return Ok(0);
    }
    let known = latest(list);
    if current > known {
        return Err(CoreError::SchemaTooNew {
            found: current,
            supported: known,
        });
    }
    let mut stmt =
        conn.prepare("SELECT version, name, checksum FROM schema_migrations ORDER BY version")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Vec<u8>>(2)?,
        ))
    })?;
    for (expect, row) in (1i64..).zip(rows) {
        let (version, name, sum) = row?;
        if version != expect {
            return Err(CoreError::Integrity(format!(
                "schema_migrations has a gap or reordering at version {version}"
            )));
        }
        let m = &list[(version - 1) as usize];
        if m.name != name || m.checksum()[..] != sum[..] {
            return Err(CoreError::Integrity(format!(
                "migration {version} ({name}) differs from this build's migration"
            )));
        }
    }
    let user_version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if user_version != current {
        return Err(CoreError::Integrity(format!(
            "user_version {user_version} disagrees with schema_migrations {current}"
        )));
    }
    Ok(current)
}

/// Brings the database to `latest(list)`.
pub fn migrate(conn: &mut Connection, list: &[Migration], now: u64) -> Result<MigrationReport> {
    let from = verify(conn, list)?;
    let mut applied = Vec::new();
    for m in list.iter().filter(|m| m.version > from) {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(BOOKKEEPING)?;
        tx.execute_batch(m.sql)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at) VALUES (?1, ?2, ?3, ?4)",
            params![m.version, m.name, &m.checksum()[..], now as i64],
        )?;
        // PRAGMA does not take bound parameters; the value is an integer we own.
        tx.execute_batch(&format!("PRAGMA user_version = {}", m.version))?;
        tx.commit()?;
        tracing::info!(
            version = m.version,
            name = m.name,
            "schema migration applied"
        );
        applied.push(m.version);
    }
    Ok(MigrationReport {
        from,
        to: latest(list),
        applied,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const V2: Migration = Migration {
        version: 2,
        name: "add_notes",
        sql: "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL) STRICT;
              INSERT INTO settings (key, value, updated_at) VALUES ('notes.enabled', 'true', 0);",
    };

    fn mem() -> Connection {
        Connection::open_in_memory().expect("mem")
    }

    #[test]
    fn shipped_list_is_contiguous() {
        check_list(MIGRATIONS).expect("contiguous");
        assert!(latest(MIGRATIONS) >= 1);
    }

    #[test]
    fn fresh_database_reaches_latest() {
        let mut c = mem();
        let r = migrate(&mut c, MIGRATIONS, 5).expect("migrate");
        assert_eq!(r.from, 0);
        assert_eq!(r.to, latest(MIGRATIONS));
        assert_eq!(verify(&c, MIGRATIONS).expect("verify"), latest(MIGRATIONS));
        // Idempotent.
        let r2 = migrate(&mut c, MIGRATIONS, 6).expect("again");
        assert!(r2.applied.is_empty());
    }

    /// An existing profile at v1 with data upgrades to v2 and keeps its rows.
    #[test]
    fn upgrade_existing_profile_keeps_data() {
        let mut c = mem();
        migrate(&mut c, &MIGRATIONS[..1], 1).expect("v1");
        c.execute(
            "INSERT INTO audit_log (at, action, actor, outcome) VALUES (1, 'x', 'owner', 'ok')",
            [],
        )
        .expect("data");
        let list = [MIGRATIONS[0], V2];
        let r = migrate(&mut c, &list, 2).expect("v2");
        assert_eq!(
            r,
            MigrationReport {
                from: 1,
                to: 2,
                applied: vec![2]
            }
        );
        let n: i64 = c
            .query_row("SELECT count(*) FROM audit_log", [], |r| r.get(0))
            .expect("count");
        assert_eq!(n, 1);
        let v: String = c
            .query_row(
                "SELECT value FROM settings WHERE key = 'notes.enabled'",
                [],
                |r| r.get(0),
            )
            .expect("setting");
        assert_eq!(v, "true");
    }

    /// A failing migration leaves the database exactly at the previous version.
    #[test]
    fn failing_migration_rolls_back() {
        let mut c = mem();
        migrate(&mut c, &MIGRATIONS[..1], 1).expect("v1");
        let broken = Migration {
            version: 2,
            name: "broken",
            sql: "CREATE TABLE half (x INTEGER) STRICT; INSERT INTO no_such_table VALUES (1);",
        };
        let list = [MIGRATIONS[0], broken];
        assert!(migrate(&mut c, &list, 2).is_err());
        assert_eq!(current_version(&c).expect("v"), 1);
        let half: bool = c
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'half')",
                [],
                |r| r.get(0),
            )
            .expect("q");
        assert!(!half, "partial DDL must be rolled back");
        assert_eq!(verify(&c, MIGRATIONS).expect("verify"), 1);
    }

    #[test]
    fn newer_database_refused() {
        let mut c = mem();
        migrate(&mut c, &[MIGRATIONS[0], V2], 1).expect("v2");
        assert!(matches!(
            migrate(&mut c, &MIGRATIONS[..1], 2),
            Err(CoreError::SchemaTooNew {
                found: 2,
                supported: 1
            })
        ));
    }

    #[test]
    fn edited_migration_refused() {
        let mut c = mem();
        migrate(&mut c, &MIGRATIONS[..1], 1).expect("v1");
        let edited = Migration {
            sql: "CREATE TABLE identity (x INTEGER);",
            ..MIGRATIONS[0]
        };
        assert!(matches!(
            verify(&c, &[edited]),
            Err(CoreError::Integrity(_))
        ));
    }

    #[test]
    fn user_version_mismatch_refused() {
        let mut c = mem();
        migrate(&mut c, MIGRATIONS, 1).expect("migrate");
        c.execute_batch("PRAGMA user_version = 99").expect("tamper");
        assert!(matches!(
            verify(&c, MIGRATIONS),
            Err(CoreError::Integrity(_))
        ));
    }

    #[test]
    fn gapped_list_refused() {
        let gap = [MIGRATIONS[0], Migration { version: 3, ..V2 }];
        assert!(migrate(&mut mem(), &gap, 1).is_err());
    }
}

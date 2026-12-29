//! SQLCipher database (spec §4, §9.1–9.2; AC-P2-D04).
//!
//! - `rusqlite` with `bundled-sqlcipher` (the line mdk-sqlite-storage 0.8.0
//!   uses, ADR-007);
//! - the 32-byte random database key is given as a raw key (`x'…'`), so
//!   SQLCipher runs no passphrase KDF of its own: key derivation is the
//!   keystore's job (Argon2id for passphrases);
//! - pinned SQLCipher parameters (`cipher_compatibility = 4`,
//!   `temp_store = MEMORY`, SQLCipher presence check, key check through
//!   `sqlite_master`). This is the INIM database; the engine keeps its own
//!   (ADR-007 option D), keyed from the same root with another HKDF label;
//! - verify on open, stop on corruption (§9.2): `cipher_integrity_check`
//!   (page HMACs), `quick_check`, then the migration history;
//! - WAL with `synchronous = FULL` (an MLS transition must survive power
//!   loss once committed) and `secure_delete = ON`.
//!
//! Blocking: callers run this on a blocking thread (the daemon uses
//! `spawn_blocking`); OpenMLS/MDK storage is synchronous as well (§4).

pub mod migrations;

use std::fs::OpenOptions;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Once;

use rusqlite::{Connection, OpenFlags};
use zeroize::Zeroizing;

use crate::secret::Key32;
use crate::{CoreError, Result};

pub use migrations::{MIGRATIONS, MigrationReport};

#[derive(Debug)]
pub struct Storage {
    conn: Connection,
    path: PathBuf,
    cipher_version: String,
    schema_version: i64,
}

/// What `open` did, for logs and the unlock outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenReport {
    pub created: bool,
    pub migration: MigrationReport,
}

fn apply_key(conn: &Connection, key: &Key32) -> Result<()> {
    let hexkey = Zeroizing::new(hex::encode(key.expose()));
    let stmt = Zeroizing::new(format!("PRAGMA key = \"x'{}'\";", hexkey.as_str()));
    conn.execute_batch(&stmt)?;
    conn.execute_batch("PRAGMA cipher_compatibility = 4; PRAGMA temp_store = MEMORY;")?;
    Ok(())
}

fn cipher_version(conn: &Connection) -> Result<String> {
    match conn.query_row("PRAGMA cipher_version", [], |r| r.get::<_, String>(0)) {
        Ok(v) if !v.trim().is_empty() => Ok(v),
        Ok(_) | Err(rusqlite::Error::QueryReturnedNoRows) => Err(CoreError::SqlCipherUnavailable),
        Err(e) => Err(e.into()),
    }
}

/// Makes SQLCipher ready for all threads. By itself SQLite says it is ready
/// before SQLCipher in it is: a thread that opens its first database while
/// another one is still at that is refused its key. So one thread makes the
/// first connection of the process, and the others wait for it. Whoever opens
/// an encrypted database without this module calls it before.
pub fn ready() {
    static READY: Once = Once::new();
    READY.call_once(|| drop(Connection::open_in_memory()));
}

fn check_key(conn: &Connection) -> Result<()> {
    match conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    }) {
        Ok(_) => Ok(()),
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ffi::ErrorCode::NotADatabase =>
        {
            Err(CoreError::BadSecret)
        }
        Err(e) => Err(e.into()),
    }
}

fn integrity(conn: &Connection) -> Result<()> {
    // SQLCipher: one row per page whose HMAC fails; no rows = intact.
    let mut stmt = conn.prepare("PRAGMA cipher_integrity_check")?;
    let mut rows = stmt.query([])?;
    if let Some(r) = rows.next()? {
        let msg: String = r.get(0).unwrap_or_else(|_| "page HMAC failure".into());
        return Err(CoreError::Integrity(format!(
            "cipher_integrity_check: {msg}"
        )));
    }
    let qc: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if qc != "ok" {
        return Err(CoreError::Integrity(format!("quick_check: {qc}")));
    }
    Ok(())
}

/// Whether the database at `path` is whole, every page and as one, read with
/// `key` through a connection of its own while others have it open (Phase 5
/// patch P5.5). [`CoreError::Integrity`]: it is damaged. `key` is known to be
/// the right one, so a first page that it does not open is damage too. Any
/// other error says only that it could not be read now.
pub fn verify(path: &Path, key: &Key32) -> Result<()> {
    ready();
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    apply_key(&conn, key)?;
    conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
    let looked = check_key(&conn).and_then(|()| integrity(&conn));
    looked.map_err(|e| match damage(e) {
        CoreError::BadSecret => CoreError::Integrity(FIRST_PAGE.into()),
        e => e,
    })
}

/// What is said of a database whose first page the right key does not open.
pub const FIRST_PAGE: &str = "the first page cannot be read";

/// An error with which SQLite says that the file is damaged is one of its
/// integrity.
fn damage(e: CoreError) -> CoreError {
    match e {
        CoreError::Storage(rusqlite::Error::SqliteFailure(f, why))
            if f.code == rusqlite::ffi::ErrorCode::DatabaseCorrupt =>
        {
            CoreError::Integrity(why.unwrap_or_else(|| f.to_string()))
        }
        e => e,
    }
}

/// True if the file starts with the plain SQLite header (i.e. NOT encrypted).
pub fn is_plaintext_sqlite(path: &Path) -> Result<bool> {
    use std::io::Read;
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let mut h = [0u8; 16];
    match f.read_exact(&mut h) {
        Ok(()) => Ok(&h == b"SQLite format 3\0"),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn restrict_files(path: &Path) -> Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let p = dir.join(format!("{name}{suffix}"));
        if p.exists() {
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

impl Storage {
    /// Opens (or creates, if `create`) the database with `key`, verifies it
    /// and brings the schema to the latest version.
    pub fn open(path: &Path, key: &Key32, create: bool, now: u64) -> Result<(Self, OpenReport)> {
        Self::open_with(path, key, create, now, MIGRATIONS).map_err(damage)
    }

    pub(crate) fn open_with(
        path: &Path,
        key: &Key32,
        create: bool,
        now: u64,
        list: &[migrations::Migration],
    ) -> Result<(Self, OpenReport)> {
        let exists = path.exists();
        if !exists && !create {
            return Err(CoreError::Integrity(format!(
                "database {} is missing",
                path.display()
            )));
        }
        if exists && create {
            return Err(CoreError::AlreadyInitialized);
        }
        if exists && is_plaintext_sqlite(path)? {
            return Err(CoreError::Integrity(
                "database file is not encrypted".into(),
            ));
        }
        if !exists {
            // Pre-create with 0600 so the file never exists with wider rights.
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)?;
        }
        ready();
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        apply_key(&conn, key)?;
        let cipher_version = cipher_version(&conn)?;
        check_key(&conn)?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA secure_delete = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA busy_timeout = 5000;",
        )?;
        if exists {
            integrity(&conn)?;
        }
        let migration = migrations::migrate(&mut conn, list, now)?;
        if is_plaintext_sqlite(path)? {
            return Err(CoreError::Integrity(
                "database file was written without encryption".into(),
            ));
        }
        restrict_files(path)?;
        let schema_version = migration.to;
        Ok((
            Storage {
                conn,
                path: path.to_owned(),
                cipher_version,
                schema_version,
            },
            OpenReport {
                created: !exists,
                migration,
            },
        ))
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn cipher_version(&self) -> &str {
        &self.cipher_version
    }

    pub fn schema_version(&self) -> i64 {
        self.schema_version
    }

    /// Closes the connection; SQLCipher wipes its key material on close.
    pub fn close(self) -> Result<()> {
        self.conn.close().map_err(|(_, e)| CoreError::Storage(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use migrations::Migration;

    #[test]
    fn create_reopen_wrong_key() {
        let d = tempfile::tempdir().expect("tmp");
        let p = d.path().join("inim.db");
        let k = Key32::random().expect("rng");
        let (s, rep) = Storage::open(&p, &k, true, 1).expect("create");
        assert!(rep.created);
        assert!(!s.cipher_version().is_empty());
        assert_eq!(s.schema_version(), migrations::latest(MIGRATIONS));
        s.conn()
            .execute(
                "INSERT INTO settings (key, value, updated_at) VALUES ('a', '1', 1)",
                [],
            )
            .expect("write");
        s.close().expect("close");
        assert!(
            !is_plaintext_sqlite(&p).expect("hdr"),
            "file must be encrypted"
        );
        assert_eq!(
            std::fs::metadata(&p).expect("md").permissions().mode() & 0o777,
            0o600
        );
        let (s, rep) = Storage::open(&p, &k, false, 2).expect("reopen");
        assert!(!rep.created);
        let v: String = s
            .conn()
            .query_row("SELECT value FROM settings WHERE key = 'a'", [], |r| {
                r.get(0)
            })
            .expect("read");
        assert_eq!(v, "1");
        s.close().expect("close");
        let wrong = Key32::random().expect("rng");
        assert!(matches!(
            Storage::open(&p, &wrong, false, 3),
            Err(CoreError::BadSecret)
        ));
        assert!(matches!(
            Storage::open(&p, &k, true, 3),
            Err(CoreError::AlreadyInitialized)
        ));
    }

    #[test]
    fn plaintext_database_refused() {
        let d = tempfile::tempdir().expect("tmp");
        let p = d.path().join("plain.db");
        let c = Connection::open(&p).expect("plain");
        c.execute_batch("CREATE TABLE t (x INTEGER);").expect("ddl");
        drop(c);
        assert!(is_plaintext_sqlite(&p).expect("hdr"));
        let k = Key32::random().expect("rng");
        assert!(matches!(
            Storage::open(&p, &k, false, 1),
            Err(CoreError::Integrity(_))
        ));
    }

    /// Flipping bytes inside an encrypted page that the open path does not
    /// otherwise read (the last audit_log page) is still detected on open by
    /// `cipher_integrity_check` (§9.2 "verify on load; stop on corruption").
    #[test]
    fn corrupted_page_detected() {
        let d = tempfile::tempdir().expect("tmp");
        let p = d.path().join("inim.db");
        let k = Key32::random().expect("rng");
        let (s, _) = Storage::open(&p, &k, true, 1).expect("create");
        for i in 0..2000 {
            s.conn()
                .execute(
                    "INSERT INTO audit_log (at, action, actor, outcome) VALUES (?1, 'fill', 'owner', 'ok')",
                    [i],
                )
                .expect("fill");
        }
        s.conn()
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .expect("checkpoint");
        s.close().expect("close");
        let mut bytes = std::fs::read(&p).expect("read");
        let pages = bytes.len() / 4096;
        assert!(pages > 8, "need several pages, have {pages}");
        let at = (pages - 1) * 4096 + 1000; // inside the last page
        bytes[at] ^= 0xFF;
        std::fs::write(&p, &bytes).expect("write");
        match Storage::open(&p, &k, false, 2) {
            Err(CoreError::Integrity(m)) => assert!(m.contains("cipher_integrity_check"), "{m}"),
            other => panic!("corruption must stop the open as storage_integrity, got {other:?}"),
        }
    }

    #[test]
    fn upgrade_on_open() {
        let d = tempfile::tempdir().expect("tmp");
        let p = d.path().join("inim.db");
        let k = Key32::random().expect("rng");
        let (s, _) = Storage::open_with(&p, &k, true, 1, &MIGRATIONS[..1]).expect("v1");
        s.close().expect("close");
        let v2 = Migration {
            version: 2,
            name: "t",
            sql: "CREATE TABLE t2 (x INTEGER) STRICT;",
        };
        let list = [MIGRATIONS[0], v2];
        let (s, rep) = Storage::open_with(&p, &k, false, 2, &list).expect("v2");
        assert_eq!(rep.migration.applied, vec![2]);
        assert_eq!(s.schema_version(), 2);
        s.close().expect("close");
        // An older build refuses the newer file.
        assert!(matches!(
            Storage::open_with(&p, &k, false, 3, &MIGRATIONS[..1]),
            Err(CoreError::SchemaTooNew { .. })
        ));
    }
}

//! Profile directory and header.
//!
//! One directory per profile, owned by exactly one core process (§3, §9.4):
//!
//! ```text
//! <profile>/            mode 0700, owned by the user
//!   profile.cbor        header: id, unlock mode, wrapped DB key (no secrets in clear)
//!   inim.db             SQLCipher database (+ -wal / -shm while open)
//!   engine.db           the engine's SQLCipher database (inimd's node)
//!   router/             the router inimd runs (Phase 4 WP5a)
//!   transit.cbor        whether that router relays, if the user has said so
//!   inimd.lock          owner lock (flock) + pid, for diagnostics
//!   inimd.sock          local IPC socket of the owner daemon (mode 0600)
//!   ipc.token           owner token for the IPC handshake (mode 0600)
//! ```
//!
//! The header and `transit.cbor` are readable while the profile is locked. They
//! are deterministic CBOR (ADR-003 profile) and written atomically.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use inim_cbor::Value;

use crate::keystore::Protector;
use crate::{CoreError, Result};

pub const HEADER_TYPE: &str = "inim-profile";
pub const HEADER_VERSION: u64 = 1;

#[derive(Debug, Clone)]
pub struct ProfilePaths {
    pub dir: PathBuf,
}

impl ProfilePaths {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        ProfilePaths { dir: dir.into() }
    }
    pub fn header(&self) -> PathBuf {
        self.dir.join("profile.cbor")
    }
    pub fn db(&self) -> PathBuf {
        self.dir.join("inim.db")
    }

    /// The engine database (MLS state; §9.3, ADR-007), opened by the owner
    /// daemon's node with a key derived from the same profile root.
    pub fn engine_db(&self) -> PathBuf {
        self.dir.join("engine.db")
    }
    /// What the user says of transit ([`crate::transit`]).
    pub fn transit(&self) -> PathBuf {
        self.dir.join("transit.cbor")
    }
    pub fn lock(&self) -> PathBuf {
        self.dir.join("inimd.lock")
    }
    pub fn socket(&self) -> PathBuf {
        self.dir.join("inimd.sock")
    }
    pub fn token(&self) -> PathBuf {
        self.dir.join("ipc.token")
    }
    pub fn log(&self) -> PathBuf {
        self.dir.join("inimd.log")
    }

    /// True while a daemon owns the profile: it holds a `flock` on
    /// [`lock`](Self::lock), which the kernel drops with the process. The
    /// socket does not tell: a stopping daemon removes it first and lets go
    /// of the profile last.
    pub fn is_owned(&self) -> std::io::Result<bool> {
        let f = match File::open(self.lock()) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e),
        };
        // shared, and gone again with `f`: two askers do not see each other
        match f.try_lock_shared() {
            Ok(()) => Ok(false),
            Err(TryLockError::WouldBlock) => Ok(true),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }
}

/// Default profile directory: `$XDG_DATA_HOME/inim/profiles/default`, else
/// `$HOME/.local/share/inim/profiles/default`.
pub fn default_profile_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local/share"))
        })?;
    Some(base.join("inim/profiles/default"))
}

/// Creates the profile directory (0700) if missing; refuses a directory that
/// another user owns or that group/others can access (fail closed, §14.1).
pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    if !dir.exists() {
        if let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        fs::DirBuilder::new().mode(0o700).create(dir)?;
    }
    let md = fs::symlink_metadata(dir)?;
    if !md.is_dir() {
        return Err(CoreError::InvalidArgument(format!(
            "profile path {} is not a directory",
            dir.display()
        )));
    }
    if md.uid() != rustix::process::geteuid().as_raw() {
        return Err(CoreError::InvalidArgument(format!(
            "profile directory {} is owned by another user",
            dir.display()
        )));
    }
    if md.permissions().mode() & 0o077 != 0 {
        return Err(CoreError::InvalidArgument(format!(
            "profile directory {} is accessible by group/others; run: chmod 700 {}",
            dir.display(),
            dir.display()
        )));
    }
    Ok(())
}

/// Writes `bytes` to `path` atomically: temp file (0600) in the same
/// directory, fsync, rename, fsync of the directory.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| CoreError::Internal("atomic write without parent".into()))?;
    let name = path
        .file_name()
        .ok_or_else(|| CoreError::Internal("atomic write without file name".into()))?;
    let mut tmp_name = name.to_os_string();
    tmp_name.push(format!(".tmp.{}", std::process::id()));
    let tmp = dir.join(tmp_name);
    let res = (|| -> Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        File::open(dir)?.sync_all()?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

/// The profile header (`profile.cbor`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub profile_id: [u8; 16],
    /// Unix seconds.
    pub created_at: u64,
    /// Idle auto-lock in seconds; 0 = never (default for unattended modes).
    pub lock_timeout_s: u64,
    pub unlock: Protector,
}

impl Header {
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let v = Value::map([
            ("t", Value::text(HEADER_TYPE)),
            ("v", Value::Uint(HEADER_VERSION)),
            ("id", Value::bytes(self.profile_id.to_vec())),
            ("created_at", Value::Uint(self.created_at)),
            ("lock_timeout_s", Value::Uint(self.lock_timeout_s)),
            ("unlock", self.unlock.to_cbor()),
        ]);
        inim_cbor::encode(&v).map_err(|e| CoreError::Internal(format!("cbor: {e}")))
    }

    pub fn from_bytes(b: &[u8]) -> Result<Self> {
        let v = inim_cbor::decode(b).map_err(|e| CoreError::Header(format!("cbor: {e}")))?;
        let bad = |w: &str| CoreError::Header(w.to_owned());
        if v.get("t").and_then(Value::as_text) != Some(HEADER_TYPE) {
            return Err(bad("not an INIM profile header"));
        }
        match v.get("v").and_then(Value::as_uint) {
            Some(HEADER_VERSION) => {}
            Some(other) => {
                return Err(bad(&format!(
                    "header version {other} is not supported by this build"
                )));
            }
            None => return Err(bad("missing version")),
        }
        let known = ["t", "v", "id", "created_at", "lock_timeout_s", "unlock"];
        if let Some(m) = v.as_map()
            && let Some(k) = m.keys().find(|k| !known.contains(&k.0.as_str()))
        {
            return Err(bad(&format!("unknown header field {:?}", k.0)));
        }
        let profile_id: [u8; 16] = v
            .get("id")
            .and_then(Value::as_bytes)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| bad("id"))?;
        let created_at = v
            .get("created_at")
            .and_then(Value::as_uint)
            .ok_or_else(|| bad("created_at"))?;
        let lock_timeout_s = v
            .get("lock_timeout_s")
            .and_then(Value::as_uint)
            .ok_or_else(|| bad("lock_timeout_s"))?;
        let unlock = Protector::from_cbor(v.get("unlock").ok_or_else(|| bad("unlock"))?)?;
        Ok(Header {
            profile_id,
            created_at,
            lock_timeout_s,
            unlock,
        })
    }

    pub fn load(path: &Path) -> Result<Option<Self>> {
        match fs::read(path) {
            Ok(b) => Self::from_bytes(&b).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn store(&self, path: &Path) -> Result<()> {
        write_atomic(path, &self.to_bytes()?)
    }

    pub fn profile_id_hex(&self) -> String {
        hex::encode(self.profile_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keystore::{KdfParams, UnlockMode};
    use crate::secret::Key32;

    fn sample() -> Header {
        let kdf = KdfParams::insecure_for_tests();
        let kek = Key32::random().expect("rng");
        let dek = Key32::random().expect("rng");
        Header {
            profile_id: [9; 16],
            created_at: 1_765_000_000,
            lock_timeout_s: 900,
            unlock: Protector::seal(
                &[9; 16],
                UnlockMode::Passphrase,
                Some(kdf),
                None,
                &kek,
                &dek,
            )
            .expect("seal"),
        }
    }

    #[test]
    fn header_round_trip_and_atomic_store() {
        let d = tempfile::tempdir().expect("tmp");
        let p = d.path().join("profile.cbor");
        let h = sample();
        h.store(&p).expect("store");
        assert_eq!(Header::load(&p).expect("load"), Some(h));
        assert_eq!(
            fs::metadata(&p).expect("md").permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(Header::load(&d.path().join("absent")).expect("load"), None);
    }

    #[test]
    fn header_refuses_unknown_and_future() {
        let h = sample();
        let mut v = inim_cbor::decode(&h.to_bytes().expect("b")).expect("d");
        if let Value::Map(m) = &mut v {
            m.insert("extra".into(), Value::Null);
        }
        assert!(Header::from_bytes(&inim_cbor::encode(&v).expect("e")).is_err());
        if let Value::Map(m) = &mut v {
            m.remove(&"extra".into());
            m.insert("v".into(), Value::Uint(2));
        }
        assert!(Header::from_bytes(&inim_cbor::encode(&v).expect("e")).is_err());
        assert!(Header::from_bytes(b"not cbor").is_err());
    }

    #[test]
    fn private_dir_rules() {
        let d = tempfile::tempdir().expect("tmp");
        let p = d.path().join("a/b/profile");
        ensure_private_dir(&p).expect("create");
        assert_eq!(
            fs::metadata(&p).expect("md").permissions().mode() & 0o777,
            0o700
        );
        fs::set_permissions(&p, fs::Permissions::from_mode(0o750)).expect("chmod");
        assert!(ensure_private_dir(&p).is_err());
    }
}

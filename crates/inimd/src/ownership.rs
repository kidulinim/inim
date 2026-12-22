//! Single owner per profile (spec §3, §9.4): an exclusive `flock` on
//! `<profile>/inimd.lock`, held for the daemon's lifetime.
//!
//! The kernel releases the lock when the process dies, so a crashed owner
//! never leaves a stale lock; the pid inside the file is only for the error
//! message. Socket and token files left by a crash are replaced only after
//! the lock is held.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

#[derive(Debug)]
pub struct Ownership {
    _file: File,
}

#[derive(Debug, thiserror::Error)]
pub enum OwnershipError {
    #[error("profile is owned by another inimd (pid {0})")]
    Owned(String),
    #[error("cannot take the profile lock: {0}")]
    Io(#[from] std::io::Error),
}

pub fn acquire(path: &Path) -> Result<Ownership, OwnershipError> {
    let mut f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)?;
    match f.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            let mut s = String::new();
            let _ = f.read_to_string(&mut s);
            let pid = s.trim();
            return Err(OwnershipError::Owned(if pid.is_empty() {
                "unknown".into()
            } else {
                pid.to_owned()
            }));
        }
        Err(TryLockError::Error(e)) => return Err(e.into()),
    }
    f.set_len(0)?;
    f.seek(SeekFrom::Start(0))?;
    writeln!(f, "{}", std::process::id())?;
    f.sync_all()?;
    Ok(Ownership { _file: f })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_owner_refused_until_release() {
        let d = tempfile::tempdir().expect("tmp");
        let paths = inim_core::ProfilePaths::new(d.path());
        let owned = || paths.is_owned().expect("lock file");
        assert!(!owned(), "no lock file yet");
        let p = paths.lock();
        let a = acquire(&p).expect("first");
        assert!(owned());
        match acquire(&p) {
            Err(OwnershipError::Owned(pid)) => assert_eq!(pid, std::process::id().to_string()),
            other => panic!("expected Owned, got {other:?}"),
        }
        drop(a);
        assert!(!owned());
        acquire(&p).expect("after release");
    }
}

//! Databases and groups that are damaged, and one node for a profile (Phase 5
//! patch P5.5; AC-T-12, AC-T-24, spec §9.2, §9.4).
//!
//! **Nothing on a damaged database.** The engine's holds the MLS state: a node
//! that goes on with half of it may use a key twice or give a group a history
//! that never was. Both databases are looked at before anything is read, page
//! by page (SQLCipher's HMACs) and as a whole (`quick_check`): some 10 ms a
//! megabyte. The core's by the storage layer as it opens it, the engine's here,
//! for the engine does not. The node does not open on a damaged one.
//!
//! **While it runs**, an error of a database, or of the engine, makes the node
//! look at both files, at most once in [`FILES_EVERY_MS`]. Whole, it goes on: a
//! full disk or a lock held too long is no damage. Damaged, it is dead: what it
//! was about to send is not sent, and every call is refused with the reason.
//!
//! **No error need ever come**: what a running node uses lies in SQLite's
//! memory. A file that somebody has written over would be found with the next
//! start, months later on a server, and nothing of the time since could be
//! read. So both are looked at without a reason too, as often as their size
//! allows for about a thousandth of the time ([`next_look`], Phase 5 patch
//! P5.6). The node is never woken for it.
//!
//! **One group** whose state cannot be read is put aside by the engine as it
//! opens. It is [`GroupStatus::Damaged`]: told once a run, nothing is sent
//! there, everything else goes on. A new copy replaces it, as one that is lost:
//! the member is invited again, or the contact added again.
//!
//! **One node.** A lock beside the engine's database, held while the node
//! lives; the kernel lets go of it when the process ends.

use std::collections::{BTreeSet, VecDeque};
use std::ffi::OsString;
use std::fs::{File, OpenOptions, TryLockError};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use inim_core::keystore::{DB_LABEL_CORE, DB_LABEL_ENGINE, derive_db_key};
use inim_core::{CoreError, Key32, storage};
use inim_mls::cgka_traits::engine::GroupHydrationQuarantineReason as Why;
use inim_mls::cgka_traits::error::EngineError;
use inim_mls::cgka_traits::storage::{GroupStorage, StorageError};
use inim_mls::host::HostError;

use super::{GroupStatus, Node, NodeEvent, NodeOptions};
use crate::{NodeError, Npub, Result};

/// The databases are looked at because of an error at most this often.
pub const FILES_EVERY_MS: u64 = 600_000;

/// Without a reason they are looked at again so long after for each megabyte of
/// them. A look takes some 10 ms a megabyte, so that is a thousandth of the
/// time. The size counts and not how long it took: for how long damage goes
/// unnoticed must not depend on what else the machine did at that moment.
const LOOK_MS_A_MB: u64 = 10_000;
/// A device may be much slower: never more than a hundredth of its time. The
/// quickest of the last three looks counts for that, for one that had to wait
/// for the disk says nothing about the device.
const LOOK_SHARE: u32 = 100;
/// At least and at most.
const LOOK_LEAST_MS: u64 = 30_000;
const LOOK_MOST_MS: u64 = 86_400_000;

/// `bytes`: the size of both; `took`: how long the last looks took.
fn next_look(bytes: u64, took: &[Duration]) -> u64 {
    let by_size = bytes.saturating_mul(LOOK_MS_A_MB) / 1_000_000;
    let took = took.iter().min().copied().unwrap_or_default();
    let by_time = u64::try_from(took.saturating_mul(LOOK_SHARE).as_millis());
    by_size
        .max(by_time.unwrap_or(LOOK_MOST_MS))
        .clamp(LOOK_LEAST_MS, LOOK_MOST_MS)
}

/// The two databases, as [`NodeError::Damaged`] names them.
pub(crate) const CORE: &str = "core";
pub(crate) const ENGINE: &str = "engine";

/// The databases of a node and what they are read with; its lock.
pub(super) struct Files {
    core: (PathBuf, Key32),
    engine: (PathBuf, Key32),
    /// Held while the node lives.
    _lock: Lock,
    /// When they were looked at last for a reason.
    looked: Option<u64>,
    /// When they are looked at without one; `None`: this node does not do it,
    /// or has not begun to.
    next: Option<u64>,
    by_itself: bool,
    /// How long it took the last three times.
    took: VecDeque<Duration>,
    /// An error that may come of them was met since.
    doubt: bool,
    /// Which one is damaged, and how.
    damaged: Option<(&'static str, String)>,
    /// Groups whose state cannot be read, and that was told.
    groups: BTreeSet<Vec<u8>>,
}

fn look(what: &'static str, (path, key): &(PathBuf, Key32)) -> Result<()> {
    storage::verify(path, key).map_err(|e| match e {
        CoreError::Integrity(detail) => NodeError::Damaged { what, detail },
        e => e.into(),
    })
}

impl Files {
    /// Takes the profile for this node and looks at the engine's database.
    pub(super) fn take(opts: &NodeOptions) -> Result<Files> {
        let lock = take_lock(&opts.engine_db)?;
        let files = Files {
            core: (
                opts.inim_db.clone(),
                derive_db_key(&opts.root, DB_LABEL_CORE),
            ),
            engine: (
                opts.engine_db.clone(),
                derive_db_key(&opts.root, DB_LABEL_ENGINE),
            ),
            _lock: lock,
            looked: None,
            next: None,
            by_itself: opts.look_at_files,
            took: VecDeque::new(),
            doubt: false,
            damaged: None,
            groups: BTreeSet::new(),
        };
        if files.engine.0.exists() {
            look(ENGINE, &files.engine)?;
        }
        Ok(files)
    }

    pub(super) fn damaged(&self) -> Option<NodeError> {
        let (what, detail) = self.damaged.as_ref()?;
        Some(NodeError::Damaged {
            what,
            detail: detail.clone(),
        })
    }
}

/// The lock of a profile. Closing the file is not enough to let it go: while
/// another thread starts a program, that has for a moment (up to 4 ms seen)
/// whatever is open here, and the next one to open the profile would be refused.
struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn take_lock(engine_db: &Path) -> Result<Lock> {
    let mut name: OsString = engine_db.as_os_str().to_owned();
    name.push(".lock");
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(Path::new(&name))
        .map_err(|e| NodeError::Db(format!("lock: {e}")))?;
    match f.try_lock() {
        Ok(()) => Ok(Lock(f)),
        Err(TryLockError::WouldBlock) => Err(NodeError::Refused("profile_in_use")),
        Err(TryLockError::Error(e)) => Err(NodeError::Db(format!("lock: {e}"))),
    }
}

/// Whether `e` may come of a damaged database.
fn may_be_damage(e: &NodeError) -> bool {
    match e {
        NodeError::Db(_) => true,
        NodeError::Host(h) => engine_may_be_damaged(h),
        _ => false,
    }
}

fn engine_may_be_damaged(e: &HostError) -> bool {
    match e {
        HostError::Storage(_) => true,
        HostError::Engine(EngineError::Storage(s)) => !matches!(
            s,
            StorageError::NotFound | StorageError::AlreadyExists | StorageError::Busy(_)
        ),
        // OpenMLS says what its storage said in words
        HostError::Engine(e) => e.privacy_safe_kind() == "backend",
        HostError::Contract(_) => false,
    }
}

fn why_str(w: Why) -> &'static str {
    match w {
        Why::OpenMlsLoadFailed => "state",
        Why::OpenMlsGroupMissing => "state_missing",
        Why::MemberValidationFailed => "members",
        Why::GroupRecordLoadFailed => "record",
        Why::PendingCommitRecoveryFailed => "pending_change",
        Why::RewindRestoreFailed => "rewind",
        Why::UnsupportedCiphersuite => "ciphersuite",
    }
}

impl Node {
    /// A call of this node ended with `e`: if that may come of a damaged
    /// database, both are looked at, at most once in [`FILES_EVERY_MS`]. An
    /// error ([`NodeError::Damaged`]) says that the node is dead: whoever runs
    /// it stops it and hands on nothing it had to send.
    pub fn step_failed(&mut self, e: &NodeError, now: u64) -> Result<()> {
        if may_be_damage(e) {
            self.files.doubt = true;
        }
        self.look_at_files(now)
    }

    /// The engine could not do something, and the node goes on without it.
    pub(super) fn engine_failed(&mut self, e: &HostError) {
        if engine_may_be_damaged(e) {
            self.files.doubt = true;
        }
    }

    /// Looks at both databases if there is a reason to and it was not done just
    /// before, or if it is time to.
    pub(super) fn look_at_files(&mut self, now: u64) -> Result<()> {
        if let Some(e) = self.files.damaged() {
            return Err(e);
        }
        let f = &mut self.files;
        if f.by_itself && f.next.is_none() {
            f.next = Some(now + LOOK_LEAST_MS);
        }
        let due = f.next.is_some_and(|t| now >= t);
        let just = f.looked.is_some_and(|t| now < t + FILES_EVERY_MS);
        if !due && (!f.doubt || just) {
            return Ok(());
        }
        if f.doubt {
            f.looked = Some(now);
        }
        f.doubt = false;
        let began = Instant::now();
        let seen = look(CORE, &f.core).and_then(|()| look(ENGINE, &f.engine));
        if f.by_itself {
            f.took.push_front(began.elapsed());
            f.took.truncate(3);
            let bytes = [&f.core.0, &f.engine.0]
                .map(|p| std::fs::metadata(p).map_or(0, |m| m.len()))
                .iter()
                .sum();
            f.next = Some(now + next_look(bytes, f.took.make_contiguous()));
        }
        match seen {
            Ok(()) => self.bump("files_whole"),
            Err(NodeError::Damaged { what, detail }) => {
                self.bump("files_damaged");
                self.files.damaged = Some((what, detail.clone()));
                self.dead = true;
                self.out.clear();
                drop(self.take_netdb_actions());
                return Err(NodeError::Damaged { what, detail });
            }
            // it could not be read now (a full disk, a lock): that is no
            // damage, and it is looked at again
            Err(_) => {
                self.bump("files_not_looked_at");
                self.files.doubt = true;
            }
        }
        self.tell_damaged_groups();
        Ok(())
    }

    /// When both databases are looked at next without a reason.
    #[cfg(feature = "sim")]
    pub fn next_look_for_test(&self) -> Option<u64> {
        self.files.next
    }

    /// Whether the engine cannot read the state of `group`.
    pub(super) fn is_damaged(&self, group: &[u8]) -> bool {
        (self.host.engine.quarantined_groups().iter()).any(|(g, _)| g.as_slice() == group)
    }

    /// Tells of the groups whose state cannot be read, each once.
    pub(super) fn tell_damaged_groups(&mut self) {
        let all = self.host.engine.quarantined_groups();
        self.files
            .groups
            .retain(|g| all.iter().any(|(x, _)| x.as_slice() == g.as_slice()));
        for (g, why) in all {
            let group = g.as_slice().to_vec();
            if self.is_former(&group) || !self.files.groups.insert(group.clone()) {
                continue;
            }
            self.bump("group_damaged");
            self.tell(NodeEvent::GroupDamaged {
                group,
                reason: why_str(why),
            });
        }
    }

    /// A Welcome of `peer` could not be taken: `e`. If the engine stumbled
    /// over what it has of a group, and there is one whose state cannot be
    /// read and that `peer` is in, that is what stands in the way of the new
    /// copy: the engine's rows of it go, and the Welcome is taken when it comes
    /// again. What was written there stays. (Not `forget_group_local`: after
    /// that the engine takes only a Welcome that says when it was made, and
    /// ours do not.)
    pub(super) fn make_room_for_copy(&mut self, peer: &Npub, e: &HostError) -> Result<()> {
        let of_a_group = matches!(
            e,
            HostError::Engine(
                EngineError::Backend(_) | EngineError::Storage(_) | EngineError::UnknownGroup(_)
            )
        );
        if !of_a_group {
            return Ok(());
        }
        for (g, why) in self.host.engine.quarantined_groups() {
            let unreadable = matches!(
                why,
                Why::OpenMlsLoadFailed | Why::OpenMlsGroupMissing | Why::GroupRecordLoadFailed
            );
            let there = self.host.storage.list_groups()?.contains(&g);
            if unreadable && there && self.db.wrote_or_got(g.as_slice(), peer)? {
                self.host.storage.delete_group(&g)?;
                self.bump("damaged_copy_deleted");
                return Ok(());
            }
        }
        Ok(())
    }

    /// The state of `group` if it cannot be read.
    pub(super) fn damaged_status(&self, group: &[u8]) -> Option<GroupStatus> {
        self.is_damaged(group).then_some(GroupStatus::Damaged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DS7: what it costs is a thousandth of the time where a look takes 10 ms a
    /// megabyte, and a hundredth at most where it takes longer.
    #[test]
    fn ds7_how_often() {
        const MB: u64 = 1_000_000;
        let ms = |ms: &[u64]| -> Vec<Duration> {
            ms.iter().map(|ms| Duration::from_millis(*ms)).collect()
        };
        assert_eq!(next_look(0, &[]), 30_000);
        assert_eq!(next_look(3 * MB, &ms(&[30])), 30_000);
        assert_eq!(next_look(7 * MB, &ms(&[70])), 70_000);
        assert_eq!(next_look(1_000 * MB, &ms(&[10_000])), 10_000_000);
        assert_eq!(next_look(100_000 * MB, &ms(&[1_000_000])), 86_400_000);
        assert_eq!(next_look(u64::MAX, &[Duration::MAX]), 86_400_000);
        // a machine four times as slow, or a small database and a busy one:
        // no later
        assert_eq!(next_look(3 * MB, &ms(&[130])), 30_000);
        assert_eq!(next_look(7 * MB, &ms(&[280])), 70_000);
        // a hundred times as slow: later
        assert_eq!(next_look(3 * MB, &ms(&[3_000])), 300_000);
        // one that had to wait for the disk
        assert_eq!(next_look(3 * MB, &ms(&[3_000, 40, 50])), 30_000);
    }

    /// DS8: the profile is free as soon as the node is gone, although a program
    /// that is being started still has the file.
    #[cfg(feature = "sim")]
    #[test]
    fn ds8_free_at_once() {
        let d = tempfile::tempdir().expect("tmp");
        let p = d.path().join("engine.db");
        let lock = take_lock(&p).expect("free");
        let in_use = |l: Result<Lock>| matches!(l, Err(NodeError::Refused("profile_in_use")));
        assert!(in_use(take_lock(&p)));
        // (what the program has: the same open file)
        let program = lock.0.try_clone().expect("copy");
        drop(lock);
        let again = take_lock(&p).expect("free again");
        drop(program);
        assert!(in_use(take_lock(&p)), "it takes nothing with it");
        drop(again);
    }
}

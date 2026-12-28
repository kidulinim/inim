//! The profile owner's state machine (spec §3, §9.3–9.4; AC-P2-D03, D05, D07).
//!
//! ```text
//!   Uninitialized ──initialize──▶ Unlocked ◀──unlock── Locked
//!                                    │  ▲                ▲
//!                                    │  └───(any op)     │
//!                                    └──lock / idle──────┘
//! ```
//!
//! `Core` is synchronous and owns the only database connection; the daemon
//! keeps it behind one mutex and calls it from blocking threads, so every
//! mutation of a profile is serialized by its single owner (§9.4).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::json;

use crate::audit::{self, Outcome};
use crate::identity::{self, IdentityInfo};
use crate::info::NotOpened;
use crate::keystore::{self, KdfParams, PlatformKeystore, Protector, UnlockMode};
use crate::profile::{self, Header, ProfilePaths};
use crate::secret::{Key32, SecretString};
use crate::storage::{self, Storage};
use crate::{CoreError, Result};

/// Platform kind; decides defaults such as transit (§7.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformKind {
    Desktop,
    Headless,
    Android,
}

#[derive(Debug, Clone)]
pub struct CoreConfig {
    pub platform: PlatformKind,
    /// Platform keystore for `platform` mode (Android Keystore, OS keyring).
    pub platform_keystore: Option<Arc<dyn PlatformKeystore>>,
    /// Argon2id parameters for new passphrase profiles; `None` = defaults.
    /// Below-floor values are accepted only in test builds.
    pub kdf_override: Option<KdfParams>,
}

impl Default for CoreConfig {
    fn default() -> Self {
        CoreConfig {
            platform: PlatformKind::Headless,
            platform_keystore: None,
            kdf_override: None,
        }
    }
}

/// How a new profile is protected.
#[derive(Debug)]
pub enum InitUnlock {
    Passphrase(SecretString),
    /// Create a new key file at this path (absolute); unlock reads it.
    KeyFile(PathBuf),
    /// Create a new key file at this path for the operator to move into a
    /// secret store; the daemon is then started with `--unlock-fd N`.
    Fd(PathBuf),
    /// Wrap with the platform keystore under this alias.
    Platform(String),
}

#[derive(Debug)]
pub struct InitRequest {
    pub unlock: InitUnlock,
    /// Idle auto-lock; `None` = 900 s for passphrase, 0 (never) otherwise.
    pub lock_timeout_s: Option<u64>,
}

/// Secret material for `unlock`.
#[derive(Debug)]
pub enum UnlockSecret {
    Passphrase(SecretString),
    /// Read the key file named in the header (keyfile mode).
    KeyFileFromHeader,
    /// Key-file content from an inherited fd or a file the client read
    /// (keyfile or fd mode).
    Kek(Key32),
    Platform,
}

impl UnlockSecret {
    fn kind(&self) -> &'static str {
        match self {
            UnlockSecret::Passphrase(_) => "passphrase",
            UnlockSecret::KeyFileFromHeader => "keyfile",
            UnlockSecret::Kek(_) => "key material",
            UnlockSecret::Platform => "platform",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StateName {
    Uninitialized,
    Locked,
    Unlocked,
}

#[derive(Debug, Clone, Serialize)]
pub struct InitOutcome {
    pub state: StateName,
    pub profile_id: String,
    pub unlock_mode: &'static str,
    pub lock_timeout_s: u64,
    pub schema_version: i64,
    /// Key file created for keyfile / fd mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyfile: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnlockOutcome {
    pub state: StateName,
    /// False if the profile was already unlocked (idempotent unlock).
    pub changed: bool,
    pub schema_version: i64,
    pub migrations_applied: Vec<i64>,
    pub failed_attempts_before: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LockReason {
    Explicit,
    Idle,
    Shutdown,
}

#[derive(Debug, Clone, Serialize)]
pub struct LockOutcome {
    pub state: StateName,
    pub changed: bool,
    pub reason: LockReason,
}

#[derive(Debug, Clone, Serialize)]
pub struct IdentityOutcome {
    pub identity: IdentityInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<&'static str>,
}

#[derive(Debug)]
enum State {
    Uninitialized,
    Locked,
    Unlocked(Box<Unlocked>),
}

/// An unlocked profile: its database and the profile root key, which the
/// owner daemon's node needs to open its databases (§9.3: both database keys
/// derive from it). Dropped, and zeroized, at lock.
struct Unlocked {
    storage: Storage,
    root: Key32,
}

impl std::ops::Deref for Unlocked {
    type Target = Storage;
    fn deref(&self) -> &Storage {
        &self.storage
    }
}

impl std::ops::DerefMut for Unlocked {
    fn deref_mut(&mut self) -> &mut Storage {
        &mut self.storage
    }
}

impl std::fmt::Debug for Unlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Unlocked").finish_non_exhaustive()
    }
}

/// What the owner daemon opens the node with (inim-node `NodeOptions`):
/// the profile root key and the account's Nostr secret key. Both zeroize on
/// drop; `Debug` shows neither.
pub struct NodeKeys {
    pub root: Key32,
    pub nostr_secret: Key32,
}

impl std::fmt::Debug for NodeKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeKeys").finish_non_exhaustive()
    }
}

/// Failed-unlock throttle: free attempts, then exponential delay (cap 60 s).
#[derive(Debug, Default)]
struct Throttle {
    failures: u32,
    next_allowed: Option<Instant>,
}

impl Throttle {
    const FREE: u32 = 3;
    const CAP_S: u64 = 60;

    fn check(&self, now: Instant) -> Result<()> {
        if let Some(t) = self.next_allowed
            && now < t
        {
            let left = (t - now).as_secs().max(1);
            return Err(CoreError::RateLimited {
                retry_after_s: left,
            });
        }
        Ok(())
    }

    fn fail(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1);
        if self.failures >= Self::FREE {
            let exp = (self.failures - Self::FREE).min(6);
            let delay = (1u64 << exp).min(Self::CAP_S);
            self.next_allowed = Some(now + Duration::from_secs(delay));
        }
    }

    fn take(&mut self) -> u32 {
        let n = self.failures;
        *self = Throttle::default();
        n
    }
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug)]
pub struct Core {
    paths: ProfilePaths,
    config: CoreConfig,
    header: Option<Header>,
    state: State,
    throttle: Throttle,
    last_activity: Instant,
    /// Why it could not be opened when it was tried last.
    not_opened: Option<NotOpened>,
}

const DEFAULT_PASSPHRASE_LOCK_S: u64 = 900;

impl Core {
    /// Opens a profile directory: Locked if it has a header, Uninitialized
    /// otherwise. A malformed header is an error (fail closed).
    pub fn open(paths: ProfilePaths, config: CoreConfig) -> Result<Self> {
        profile::ensure_private_dir(&paths.dir)?;
        let header = Header::load(&paths.header())?;
        let state = if header.is_some() {
            State::Locked
        } else {
            State::Uninitialized
        };
        Ok(Core {
            paths,
            config,
            header,
            state,
            throttle: Throttle::default(),
            last_activity: Instant::now(),
            not_opened: None,
        })
    }

    /// Why the profile is locked, when it is not because nobody has opened it
    /// yet: its database is damaged, its key file is gone.
    pub fn not_opened(&self) -> Option<&NotOpened> {
        self.not_opened.as_ref()
    }

    pub fn paths(&self) -> &ProfilePaths {
        &self.paths
    }

    pub fn state(&self) -> StateName {
        match self.state {
            State::Uninitialized => StateName::Uninitialized,
            State::Locked => StateName::Locked,
            State::Unlocked(_) => StateName::Unlocked,
        }
    }

    pub fn unlock_mode(&self) -> Option<UnlockMode> {
        self.header.as_ref().map(|h| h.unlock.mode)
    }

    fn storage(&mut self) -> Result<&mut Storage> {
        match &mut self.state {
            State::Unlocked(s) => {
                self.last_activity = Instant::now();
                Ok(s)
            }
            State::Locked => Err(CoreError::Locked),
            State::Uninitialized => Err(CoreError::NotInitialized),
        }
    }

    /// The database for a command of the owner (`agents`, `audit`): counts as
    /// activity, as every other one.
    pub fn for_owner(&mut self) -> Result<&rusqlite::Connection> {
        Ok(self.storage()?.conn())
    }

    /// The database for a call of an agent: **no activity** (ADR-015 §6). A
    /// program that asks every few seconds must not keep a person's profile
    /// open.
    pub fn for_agents(&self) -> Result<&rusqlite::Connection> {
        match &self.state {
            State::Unlocked(u) => Ok(u.storage.conn()),
            State::Locked => Err(CoreError::Locked),
            State::Uninitialized => Err(CoreError::NotInitialized),
        }
    }

    // ---- initialize -------------------------------------------------------

    pub fn initialize(&mut self, req: InitRequest) -> Result<InitOutcome> {
        if self.header.is_some() {
            return Err(CoreError::AlreadyInitialized);
        }
        self.quarantine_orphan_db()?;
        let profile_id: [u8; 16] = {
            let k = Key32::random()?;
            let mut id = [0u8; 16];
            id.copy_from_slice(&k.expose()[..16]);
            id
        };
        let dek = Key32::random()?;
        let mut created_keyfile = None;
        let protector = match &req.unlock {
            InitUnlock::Passphrase(pw) => {
                if pw.is_empty() {
                    return Err(CoreError::InvalidArgument("empty passphrase".into()));
                }
                let kdf = match &self.config.kdf_override {
                    Some(k) => {
                        #[cfg(not(any(test, feature = "test-support")))]
                        k.check_floor()?;
                        k.clone()
                    }
                    None => KdfParams::new_default()?,
                };
                let kek = kdf.derive(pw)?;
                Protector::seal(
                    &profile_id,
                    UnlockMode::Passphrase,
                    Some(kdf),
                    None,
                    &kek,
                    &dek,
                )?
            }
            InitUnlock::KeyFile(path) | InitUnlock::Fd(path) => {
                if !path.is_absolute() {
                    return Err(CoreError::InvalidArgument(
                        "key file path must be absolute".into(),
                    ));
                }
                let kek = keystore::create_kek_file(path)?;
                created_keyfile = Some(path.clone());
                let (mode, stored) = match &req.unlock {
                    InitUnlock::KeyFile(p) => (UnlockMode::KeyFile, Some(p.clone())),
                    _ => (UnlockMode::Fd, None),
                };
                Protector::seal(&profile_id, mode, None, stored, &kek, &dek)?
            }
            InitUnlock::Platform(alias) => {
                let ks = self.config.platform_keystore.clone().ok_or_else(|| {
                    CoreError::Unsupported("no platform keystore on this host".into())
                })?;
                Protector::seal_platform(ks.as_ref(), alias, &dek)?
            }
        };
        let mode = protector.mode;
        let lock_timeout_s = req.lock_timeout_s.unwrap_or(if mode.is_unattended() {
            0
        } else {
            DEFAULT_PASSPHRASE_LOCK_S
        });
        let header = Header {
            profile_id,
            created_at: now_unix(),
            lock_timeout_s,
            unlock: protector,
        };
        // Database first, header last: a crash in between leaves a database
        // nobody can open (its key was never stored); the next initialize
        // quarantines it.
        let db_key = keystore::derive_db_key(&dek, keystore::DB_LABEL_CORE);
        let (storage, report) = Storage::open(&self.paths.db(), &db_key, true, now_unix())?;
        drop(db_key);
        if let Err(e) = header.store(&self.paths.header()) {
            let _ = storage.close();
            let _ = std::fs::remove_file(self.paths.db());
            return Err(e);
        }
        audit::record(
            storage.conn(),
            now_unix(),
            "profile.initialize",
            Outcome::Ok,
            Some(json!({ "unlock_mode": mode.as_str(), "lock_timeout_s": lock_timeout_s })),
        )?;
        tracing::info!(mode = mode.as_str(), "profile initialized");
        let out = InitOutcome {
            state: StateName::Unlocked,
            profile_id: header.profile_id_hex(),
            unlock_mode: mode.as_str(),
            lock_timeout_s,
            schema_version: report.migration.to,
            keyfile: created_keyfile,
        };
        self.header = Some(header);
        self.state = State::Unlocked(Box::new(Unlocked { storage, root: dek }));
        self.last_activity = Instant::now();
        Ok(out)
    }

    /// A database without a header can never be opened (its key existed only
    /// in memory). Move it aside instead of deleting anything.
    fn quarantine_orphan_db(&self) -> Result<()> {
        let db = self.paths.db();
        if !db.exists() {
            return Ok(());
        }
        let stamp = now_unix();
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let src = PathBuf::from(format!("{}{suffix}", db.display()));
            if src.exists() {
                let dst = PathBuf::from(format!("{}.orphan-{stamp}{suffix}", db.display()));
                std::fs::rename(&src, &dst)?;
            }
        }
        tracing::warn!("database without a profile header moved aside");
        Ok(())
    }

    // ---- unlock / lock ----------------------------------------------------

    pub fn unlock(&mut self, secret: UnlockSecret) -> Result<UnlockOutcome> {
        let r = self.open_with(secret);
        match &r {
            Ok(_) => self.not_opened = None,
            // what was given is not what opens it: that says nothing about it
            Err(
                CoreError::BadSecret
                | CoreError::RateLimited { .. }
                | CoreError::WrongUnlockMethod { .. }
                | CoreError::NotInitialized,
            ) => {}
            Err(e) => {
                self.not_opened = Some(NotOpened {
                    code: e.code(),
                    detail: e.to_string(),
                });
            }
        }
        r
    }

    fn open_with(&mut self, secret: UnlockSecret) -> Result<UnlockOutcome> {
        let header = match (&self.state, &self.header) {
            (State::Uninitialized, _) | (_, None) => return Err(CoreError::NotInitialized),
            (State::Unlocked(s), _) => {
                return Ok(UnlockOutcome {
                    state: StateName::Unlocked,
                    changed: false,
                    schema_version: s.schema_version(),
                    migrations_applied: vec![],
                    failed_attempts_before: 0,
                });
            }
            (State::Locked, Some(h)) => h.clone(),
        };
        let now = Instant::now();
        self.throttle.check(now)?;
        let mode = header.unlock.mode;
        let mismatch = |got: &'static str| CoreError::WrongUnlockMethod {
            expected: mode.as_str(),
            got,
        };
        let dek = match (mode, &secret) {
            (UnlockMode::Passphrase, UnlockSecret::Passphrase(pw)) => {
                let kdf = header
                    .unlock
                    .kdf
                    .as_ref()
                    .ok_or_else(|| CoreError::Header("passphrase mode without kdf".into()))?;
                let kek = kdf.derive(pw)?;
                header.unlock.open(&header.profile_id, &kek)
            }
            (UnlockMode::KeyFile, UnlockSecret::KeyFileFromHeader) => {
                let path = header
                    .unlock
                    .keyfile
                    .as_ref()
                    .ok_or_else(|| CoreError::Header("keyfile mode without path".into()))?;
                let kek = keystore::read_kek_file(path)?;
                header.unlock.open(&header.profile_id, &kek)
            }
            (UnlockMode::KeyFile | UnlockMode::Fd, UnlockSecret::Kek(kek)) => {
                header.unlock.open(&header.profile_id, kek)
            }
            (UnlockMode::Platform, UnlockSecret::Platform) => {
                let ks = self.config.platform_keystore.clone().ok_or_else(|| {
                    CoreError::Unsupported("no platform keystore on this host".into())
                })?;
                header.unlock.open_platform(ks.as_ref())
            }
            _ => return Err(mismatch(secret.kind())),
        };
        drop(secret);
        let dek = match dek {
            Ok(k) => k,
            Err(CoreError::BadSecret) => {
                self.throttle.fail(now);
                tracing::warn!(failures = self.throttle.failures, "unlock refused");
                return Err(CoreError::BadSecret);
            }
            Err(e) => return Err(e),
        };
        let db_key = keystore::derive_db_key(&dek, keystore::DB_LABEL_CORE);
        let (storage, report) = match Storage::open(&self.paths.db(), &db_key, false, now_unix()) {
            Ok(x) => x,
            // The header opened, so the key is right for this profile: a
            // database that refuses it is not this profile's database.
            Err(CoreError::BadSecret) => {
                return Err(CoreError::Integrity(
                    "inim.db: the first page cannot be read, or it is of another profile".into(),
                ));
            }
            // (there are two databases)
            Err(CoreError::Integrity(why)) => {
                return Err(CoreError::Integrity(format!("inim.db: {why}")));
            }
            Err(e) => return Err(e),
        };
        drop(db_key);
        identity::verify(storage.conn())?;
        let failed_before = self.throttle.take();
        audit::record(
            storage.conn(),
            now_unix(),
            "profile.unlock",
            Outcome::Ok,
            Some(json!({
                "unlock_mode": mode.as_str(),
                "failed_attempts_before": failed_before,
                "migrations_applied": report.migration.applied,
            })),
        )?;
        tracing::info!(mode = mode.as_str(), "profile unlocked");
        let out = UnlockOutcome {
            state: StateName::Unlocked,
            changed: true,
            schema_version: storage.schema_version(),
            migrations_applied: report.migration.applied.clone(),
            failed_attempts_before: failed_before,
        };
        self.state = State::Unlocked(Box::new(Unlocked { storage, root: dek }));
        self.last_activity = Instant::now();
        Ok(out)
    }

    /// The keys the owner daemon opens the node with: `locked` while locked,
    /// `no_identity` before an identity exists. Not audited (no secret
    /// leaves the process; the node holds the same keys while it runs).
    pub fn node_keys(&mut self) -> Result<NodeKeys> {
        match &mut self.state {
            State::Unlocked(u) => {
                let nostr_secret =
                    identity::secret_key(u.storage.conn())?.ok_or(CoreError::NoIdentity)?;
                Ok(NodeKeys {
                    root: u.root.clone(),
                    nostr_secret,
                })
            }
            State::Locked => Err(CoreError::Locked),
            State::Uninitialized => Err(CoreError::NotInitialized),
        }
    }

    pub fn lock(&mut self, reason: LockReason) -> Result<LockOutcome> {
        match std::mem::replace(&mut self.state, State::Locked) {
            State::Unlocked(u) => {
                let Unlocked { storage, root } = *u;
                drop(root);
                let _ = audit::record(
                    storage.conn(),
                    now_unix(),
                    "profile.lock",
                    Outcome::Ok,
                    Some(json!({ "reason": reason })),
                );
                storage.close()?;
                tracing::info!(?reason, "profile locked");
                Ok(LockOutcome {
                    state: StateName::Locked,
                    changed: true,
                    reason,
                })
            }
            State::Locked => Ok(LockOutcome {
                state: StateName::Locked,
                changed: false,
                reason,
            }),
            State::Uninitialized => {
                self.state = State::Uninitialized;
                Err(CoreError::NotInitialized)
            }
        }
    }

    /// Counts an owner request served outside the core (the daemon's node
    /// methods) as activity for the idle lock. No effect while locked.
    pub fn touch(&mut self) {
        if matches!(self.state, State::Unlocked(_)) {
            self.last_activity = Instant::now();
        }
    }

    /// Seconds until the idle lock, if one is armed.
    pub fn idle_lock_in(&self, now: Instant) -> Option<Duration> {
        let h = self.header.as_ref()?;
        if h.lock_timeout_s == 0 || !matches!(self.state, State::Unlocked(_)) {
            return None;
        }
        let deadline = self.last_activity + Duration::from_secs(h.lock_timeout_s);
        Some(deadline.saturating_duration_since(now))
    }

    /// Locks if the idle timeout has passed. Called by the daemon's timer.
    pub fn lock_if_idle(&mut self, now: Instant) -> Result<Option<LockOutcome>> {
        match self.idle_lock_in(now) {
            Some(left) if left.is_zero() => self.lock(LockReason::Idle).map(Some),
            _ => Ok(None),
        }
    }

    // ---- identity ---------------------------------------------------------

    pub fn generate_identity(&mut self) -> Result<IdentityOutcome> {
        let s = self.storage()?;
        let id = identity::generate(s.conn(), now_unix())?;
        audit::record(s.conn(), now_unix(), "identity.generate", Outcome::Ok, None)?;
        Ok(IdentityOutcome {
            identity: id,
            warning: None,
        })
    }

    pub fn import_identity(&mut self, nsec: SecretString) -> Result<IdentityOutcome> {
        let s = self.storage()?;
        let id = identity::import(s.conn(), &nsec, now_unix())?;
        drop(nsec);
        audit::record(s.conn(), now_unix(), "identity.import", Outcome::Ok, None)?;
        Ok(IdentityOutcome {
            identity: id,
            warning: Some(identity::IMPORT_LINKABILITY_WARNING),
        })
    }

    /// Explicit, confirmed export (§5.1). `confirm` must be true; a refused
    /// export is audited too.
    pub fn export_identity(&mut self, confirm: bool) -> Result<SecretString> {
        let s = self.storage()?;
        if !confirm {
            audit::record(
                s.conn(),
                now_unix(),
                "identity.export",
                Outcome::Refused,
                Some(json!({ "reason": "confirmation_required" })),
            )?;
            return Err(CoreError::ConfirmationRequired);
        }
        let nsec = identity::export_nsec(s.conn())?;
        audit::record(s.conn(), now_unix(), "identity.export", Outcome::Ok, None)?;
        tracing::warn!("identity exported (nsec left the core)");
        Ok(nsec)
    }

    /// The same for an agent, after the owner's yes (ADR-015 §9). No activity;
    /// the rows are the daemon's.
    pub fn export_identity_for_agent(&self) -> Result<SecretString> {
        let nsec = identity::export_nsec(self.for_agents()?)?;
        tracing::warn!("identity exported to an agent (nsec left the core)");
        Ok(nsec)
    }

    pub fn own_identity(&mut self) -> Result<Option<IdentityInfo>> {
        identity::load(self.storage()?.conn())
    }

    pub fn audit_recent(&mut self, limit: u32) -> Result<Vec<audit::AuditEntry>> {
        audit::recent(self.storage()?.conn(), limit.min(1000))
    }

    // ---- info -------------------------------------------------------------

    /// `inim info` (§10.2): app, identity, storage, transport, transit, groups.
    /// Never fails because the profile is locked; locked sections say so.
    pub fn info(&self) -> crate::info::Info {
        use crate::info::*;
        let now = Instant::now();
        let header = self.header.as_ref();
        let (identity, storage) = match &self.state {
            State::Unlocked(s) => {
                let id = identity::load(s.conn());
                let identity = match id {
                    Ok(Some(i)) => IdentitySection::Present(i),
                    Ok(None) => IdentitySection::None,
                    Err(e) => IdentitySection::Error(e.code().to_owned()),
                };
                (
                    identity,
                    StorageSection {
                        engine: "sqlcipher",
                        cipher_version: Some(s.cipher_version().to_owned()),
                        schema_version: Some(s.schema_version()),
                        schema_supported: storage::migrations::latest(storage::MIGRATIONS),
                        db_path: s.path().to_owned(),
                        db_bytes: std::fs::metadata(s.path()).ok().map(|m| m.len()),
                    },
                )
            }
            _ => (
                if header.is_some() {
                    IdentitySection::Locked
                } else {
                    IdentitySection::None
                },
                StorageSection {
                    engine: "sqlcipher",
                    cipher_version: None,
                    schema_version: None,
                    schema_supported: storage::migrations::latest(storage::MIGRATIONS),
                    db_path: self.paths.db(),
                    db_bytes: std::fs::metadata(self.paths.db()).ok().map(|m| m.len()),
                },
            ),
        };
        let unlock = header.map(|h| UnlockSection {
            mode: h.unlock.mode.as_str(),
            unattended: h.unlock.mode.is_unattended(),
            lock_timeout_s: h.lock_timeout_s,
            idle_lock_in_s: self.idle_lock_in(now).map(|d| d.as_secs()),
            keyfile: h.unlock.keyfile.clone(),
            failed: self.not_opened.clone(),
            platform_keystore: match h.unlock.mode {
                UnlockMode::Platform => self.config.platform_keystore.as_ref().map(|k| k.name()),
                _ => None,
            },
            kdf: h.unlock.kdf.as_ref().map(|k| KdfSection {
                algorithm: "argon2id",
                m_kib: k.m_kib,
                t: k.t,
                p: k.p,
            }),
        });
        Info {
            app: AppSection::current(),
            profile: ProfileSection {
                path: self.paths.dir.clone(),
                id: header.map(Header::profile_id_hex),
                created_at: header.map(|h| h.created_at),
                platform: self.config.platform,
            },
            state: self.state(),
            unlock,
            identity,
            storage,
            transport: TransportSection::not_configured(),
            transit: TransitSection::defaults_for(self.config.platform),
            groups: GroupsSection::no_engine(),
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        if matches!(self.state, State::Unlocked(_)) {
            let _ = self.lock(LockReason::Shutdown);
        }
    }
}

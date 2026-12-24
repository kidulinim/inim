//! Core errors with stable machine codes (spec §10.3 "structured errors").
//!
//! `CoreError::code()` is the identifier frontends and agents match on; it
//! never changes once released. Messages are for humans and never contain
//! secrets (passphrases, keys, nsec, invitation contents).

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("the profile is not initialized")]
    NotInitialized,
    #[error("the profile is already initialized")]
    AlreadyInitialized,
    #[error("the profile is locked")]
    Locked,
    #[error("the profile is already unlocked")]
    AlreadyUnlocked,
    #[error("wrong passphrase or key")]
    BadSecret,
    #[error("too many failed unlock attempts; retry in {retry_after_s} s")]
    RateLimited { retry_after_s: u64 },
    #[error("this unlock needs {expected}, got {got}")]
    WrongUnlockMethod {
        expected: &'static str,
        got: &'static str,
    },
    #[error("key file {path} is not safe: {reason}")]
    KeyFileInsecure { path: PathBuf, reason: String },
    #[error("an identity already exists; the npub of a profile never changes")]
    IdentityExists,
    #[error("the profile has no identity yet")]
    NoIdentity,
    #[error("this operation needs explicit confirmation")]
    ConfirmationRequired,
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    /// Well-formed, and not done; the reason is a stable word.
    #[error("refused: {0}")]
    Refused(&'static str),
    #[error("profile header: {0}")]
    Header(String),
    #[error("database schema {found} is newer than this build ({supported})")]
    SchemaTooNew { found: i64, supported: i64 },
    #[error("database integrity: {0}")]
    Integrity(String),
    #[error("SQLCipher is not available in the linked SQLite")]
    SqlCipherUnavailable,
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("storage: {0}")]
    Storage(#[from] rusqlite::Error),
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("internal: {0}")]
    Internal(String),
}

impl CoreError {
    /// Stable machine-readable code (snake_case).
    pub fn code(&self) -> &'static str {
        match self {
            CoreError::NotInitialized => "not_initialized",
            CoreError::AlreadyInitialized => "already_initialized",
            CoreError::Locked => "locked",
            CoreError::AlreadyUnlocked => "already_unlocked",
            CoreError::BadSecret => "bad_secret",
            CoreError::RateLimited { .. } => "rate_limited",
            CoreError::WrongUnlockMethod { .. } => "wrong_unlock_method",
            CoreError::KeyFileInsecure { .. } => "keyfile_insecure",
            CoreError::IdentityExists => "identity_exists",
            CoreError::NoIdentity => "no_identity",
            CoreError::ConfirmationRequired => "confirmation_required",
            CoreError::InvalidArgument(_) => "invalid_params",
            CoreError::Refused(_) => "refused",
            CoreError::Header(_) => "profile_header_invalid",
            CoreError::SchemaTooNew { .. } => "schema_too_new",
            CoreError::Integrity(_) => "storage_integrity",
            CoreError::SqlCipherUnavailable => "sqlcipher_unavailable",
            CoreError::Unsupported(_) => "unsupported",
            CoreError::Storage(_) => "storage",
            CoreError::Io(_) => "io",
            CoreError::Internal(_) => "internal",
        }
    }
}

pub type Result<T, E = CoreError> = std::result::Result<T, E>;

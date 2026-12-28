//! `inim info` (spec §10.2, AC-P2-D02): app, profile, unlock mode (§9.3
//! "shown in info"), identity, storage, transport, transit, groups.
//!
//! Sections that later phases fill (transport: Phase 4, groups: Phase 3)
//! report their status explicitly instead of being absent, so a frontend or
//! agent never mistakes "not built yet" for "empty".

use std::path::PathBuf;

use serde::Serialize;

use crate::core::{PlatformKind, StateName};
use crate::identity::IdentityInfo;

#[derive(Debug, Clone, Serialize)]
pub struct Info {
    pub app: AppSection,
    pub profile: ProfileSection,
    pub state: StateName,
    pub unlock: Option<UnlockSection>,
    pub identity: IdentitySection,
    pub storage: StorageSection,
    pub transport: TransportSection,
    pub transit: TransitSection,
    pub groups: GroupsSection,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppSection {
    pub name: &'static str,
    pub core_version: &'static str,
    /// Version of the local IPC / core API (spec §12); bumped by inim-ipc.
    pub spec: &'static str,
}

impl AppSection {
    pub fn current() -> Self {
        AppSection {
            name: "inim",
            core_version: env!("CARGO_PKG_VERSION"),
            spec: "v0.12",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProfileSection {
    pub path: PathBuf,
    pub id: Option<String>,
    pub created_at: Option<u64>,
    pub platform: PlatformKind,
}

#[derive(Debug, Clone, Serialize)]
pub struct KdfSection {
    pub algorithm: &'static str,
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnlockSection {
    pub mode: &'static str,
    pub unattended: bool,
    pub lock_timeout_s: u64,
    pub idle_lock_in_s: Option<u64>,
    /// Why the last try did not open it, unless it was what was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed: Option<NotOpened>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyfile: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform_keystore: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kdf: Option<KdfSection>,
}

/// Why a profile could not be opened ([`crate::Core::not_opened`]).
#[derive(Debug, Clone, Serialize)]
pub struct NotOpened {
    pub code: &'static str,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IdentitySection {
    /// The profile is locked; the npub is inside the encrypted database.
    Locked,
    None,
    Present(IdentityInfo),
    Error(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageSection {
    pub engine: &'static str,
    pub cipher_version: Option<String>,
    pub schema_version: Option<i64>,
    pub schema_supported: i64,
    pub db_path: PathBuf,
    pub db_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransportSection {
    pub status: &'static str,
    pub detail: &'static str,
}

impl TransportSection {
    pub fn not_configured() -> Self {
        TransportSection {
            status: "not_configured",
            detail: "the core runs no router; inimd reports its router here (Phase 4 WP5a)",
        }
    }
}

/// Transit settings (§7.7). Here the platform's defaults; what the user said
/// ([`crate::transit`]) and what the router does are `inimd`'s to say.
#[derive(Debug, Clone, Serialize)]
pub struct TransitSection {
    pub enabled: bool,
    pub share_percent: u8,
    pub source: &'static str,
    pub applied: bool,
}

impl TransitSection {
    pub fn defaults_for(p: PlatformKind) -> Self {
        let (enabled, share_percent) = match p {
            PlatformKind::Android => (false, 20),
            PlatformKind::Desktop | PlatformKind::Headless => (true, 50),
        };
        TransitSection {
            enabled,
            share_percent,
            source: "default",
            applied: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct GroupsSection {
    pub count: Option<u64>,
    pub detail: &'static str,
}

impl GroupsSection {
    pub fn no_engine() -> Self {
        GroupsSection {
            count: None,
            detail: "MLS engine (MDK) arrives in Phase 3",
        }
    }
}

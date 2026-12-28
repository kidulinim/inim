//! INIM core library (lane L3, spec §13 Phase 2).
//!
//! Phase 2 scope: profile ownership, identity import/export, SQLCipher
//! storage with transactional migrations, the key-protection ("Keystore")
//! abstraction, lock/unlock and `info`. MDK/Marmot (Phase 3) and the I2P
//! transport (Phase 4) plug into [`core::Core`] later.
//!
//! The library is synchronous and has no async runtime dependency, so the
//! same code can run in `inimd` (desktop/headless) and inside the Android
//! app through UniFFI (Phase 7).

pub mod agents;
pub mod approvals;
pub mod audit;
pub mod core;
pub mod error;
pub mod events;
pub mod identity;
pub mod info;
pub mod keystore;
pub mod origins;
pub mod profile;
pub mod secret;
pub mod storage;
pub mod texts;
pub mod transit;

pub use crate::core::{
    Core, CoreConfig, InitRequest, InitUnlock, LockReason, NodeKeys, PlatformKind, StateName,
    UnlockSecret,
};
pub use crate::error::{CoreError, Result};
pub use crate::profile::ProfilePaths;
pub use crate::secret::{Key32, SecretString};

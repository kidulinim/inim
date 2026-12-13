//! Pinning check for the Marmot/MLS engine (ADR-001, AC-P0-01, AC-P0-02).
//!
//! This crate links MDK at the exact pinned versions and holds the facts
//! the tests in `tests/pins.rs` verify. It is not used by `inimd` or `inim`
//! before Phase 3.

/// Marmot protocol revision MDK 0.8.0 implements: the last MIP-00..03 change
/// before MIP-01 extension v3 (marmot-protocol/marmot, 2026-03-31).
/// The earlier candidate `f825024f` (2026-11-09) is the post-MIP "v2 spec"
/// (MIP files removed on 2026-07-02 by `c47436a6`); see docs/plans/p0-pins.md.
pub const MARMOT_MIP_COMMIT: &str = "0a827b750b5f20df56dadc2ea8a15cf3aa372704";

/// MDK refuses KeyPackage and Welcome events without at least one relay URL
/// (MIP-00/02). INIM has no relays (spec §6.1): this placeholder is a valid
/// `wss://` URL under the RFC 6761 `.invalid` TLD, which never resolves, so
/// no client can dial it. Proposed in docs/adr/ADR-020-relay-placeholder.md.
pub const RELAY_PLACEHOLDER: &str = "wss://inim.invalid";

/// The only ciphersuite Marmot requires (spec §4): 0x0001.
pub const CIPHERSUITE_TAG: &str = "0x0001";

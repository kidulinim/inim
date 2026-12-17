//! `inim-i2cp`: how the INIM core talks to its router (spec §7, Phase 4 WP1).
//!
//! - [`keys`]: the Destination of a profile (Ed25519 signing key, sig type 7;
//!   X25519 crypto key, type 4), its hashes and addresses, and the i2pd
//!   keys-file format the stand's helper reads.
//! - [`msg`]: the I2CP messages the INIM fork uses, as bytes.
//! - [`client`]: one I2CP connection over a stream the caller gives
//!   (Unix socket on desktop and headless, a socketpair end on Android).
//! - [`ls2`]: the plain LeaseSet2 of a session that does not publish its
//!   LeaseSet (the Encrypted LeaseSet is `inim-els`, WP2).
//! - [`datagram`]: Datagram2 and Datagram3 inside the one-member gzip frame
//!   the F-9 router check accepts (`f9-datagrams.md` §3).
//! - [`control`]: the INIM control channel (`f8-control-channel.md`,
//!   `f5-events.md`, `f6-transit-policy.md`).
//!
//! No message, key or payload is logged by this crate; `Debug` of key
//! material prints the address only.

pub mod base;
pub mod client;
pub mod control;
pub mod datagram;
pub mod keys;
pub mod ls2;
pub mod mapping;
pub mod msg;

/// Errors of this crate. No variant carries input bytes.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("malformed: {0}")]
    Malformed(&'static str),
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    #[error("too large: {0}")]
    TooLarge(&'static str),
    #[error("protocol: {0}")]
    Protocol(&'static str),
    /// The control channel answered `ok: false` with this code.
    #[error("refused by the router: {0}")]
    Refused(String),
    /// The router sent an `error` frame (control channel) and closed.
    #[error("router error frame: {0}")]
    RouterError(String),
    #[error("connection closed by the router")]
    Closed,
    #[error("timed out")]
    Timeout,
    #[error("randomness unavailable")]
    Rng,
    #[error("cbor: {0}")]
    Cbor(#[from] inim_cbor::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

pub use keys::{Destination, LocalKeys};

//! INIM frames — the wire layer of the INIM I2P binding (spec v0.12 §6.3,
//! ADR-021, design `docs/plans/p3-binding.md`).
//!
//! A frame is one datagram payload: a CBOR map in the ADR-003 profile with the
//! keys `v` (wire version), `t` (type), `id` (16 bytes), `fr` (fragment index
//! and count, only on fragments) and `b` (body). Nothing in a frame names a
//! sender, a conversation or content.
//!
//! Sizes come from measurements: no frame is longer than [`FRAME_SIZE`]
//! (E-10: 6 571 bytes of datagram payload = 7 tunnel messages, valid for a
//! Datagram2 retry as well); a longer body is cut into at most
//! [`MAX_FRAGMENTS`] fragments.
//!
//! The contact objects of Phase 4 (ADR-005 "Wire formats (frozen)": cards,
//! invitations, the `ENROLL_REQ` / `ENROLL_RESP` bodies, the transport app
//! payloads) are in [`contact`], with the text rule of names and notes in
//! [`text`]; the request box of a person found by npub (ADR-024) is in
//! [`request_box`].
//!
//! The crate does no I/O and has no engine dependency.

pub mod body;
pub mod contact;
pub mod frag;
pub mod frame;
pub mod ids;
pub mod read;
pub mod request_box;
pub mod stream;
pub mod sync;
pub mod text;

pub use body::{
    AckBody, AckEntry, AckLevel, EventBody, EventKind, HelloBody, KpResp, KpResult, NEEDED,
    OfferState, OfferStateBody, RecoveryBody, RecoverySource, RecoveryStep,
};
pub use frag::{Insert, Reassembler, ReassemblyLimits, split};
pub use frame::{Frame, FrameType};
pub use ids::{TransportId, frame_id_of, group_message_id, welcome_id};
pub use sync::{SyncAsk, SyncBucket, SyncFrom, SyncList, SyncOutcome, SyncReq, SyncResp};

/// Wire version of this crate's frames (§6.3 `v`).
pub const WIRE_VERSION: u64 = 1;

/// The largest datagram payload a node hands to the router (E-10 run of
/// record 49229625256: n* = 7 tunnel messages, Datagram2 payload).
pub const FRAME_SIZE: usize = 6571;

/// The largest I2CP `SendMessage` payload of the fork (F-9). Above
/// [`FRAME_SIZE`] nothing is sent anyway; kept for the simulated network.
pub const I2CP_MAX_PAYLOAD: usize = 62_686;

/// The largest datagram that fits a garlic message on the fork (E-10 row 4:
/// 62 608 bytes are dropped silently with `MessageStatus` 4).
pub const GARLIC_SILENT_DROP_FROM: usize = 62_608;

/// At most this many fragments per frame (≈ 418 KB of body).
pub const MAX_FRAGMENTS: usize = 64;

/// Why a frame or a body is refused. The `Display` strings are the keywords
/// the vectors use.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    #[error("cbor: {0}")]
    Cbor(#[from] inim_cbor::Error),
    #[error("protocol_mismatch: wire version {0}")]
    ProtocolMismatch(u64),
    #[error("unknown type {0}")]
    UnknownType(u64),
    #[error("reserved frame type {0}")]
    ReservedType(u64),
    #[error("shape: {0}")]
    Shape(&'static str),
    #[error("frame longer than the frame size: {0} bytes")]
    TooLong(usize),
    #[error("frame_too_large: body needs more than {MAX_FRAGMENTS} fragments")]
    FrameTooLarge,
    #[error("fragment: {0}")]
    Fragment(&'static str),
}

impl WireError {
    /// A stable category name, shared with the vectors and the Python checker.
    pub fn category(&self) -> &'static str {
        match self {
            WireError::Cbor(_) => "cbor",
            WireError::ProtocolMismatch(_) => "protocol_mismatch",
            WireError::UnknownType(_) => "unknown_type",
            WireError::ReservedType(_) => "reserved_type",
            WireError::Shape(_) => "shape",
            WireError::TooLong(_) => "too_long",
            WireError::FrameTooLarge => "frame_too_large",
            WireError::Fragment(_) => "fragment",
        }
    }
}

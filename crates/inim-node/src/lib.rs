//! The INIM node (spec v0.12 §6, §13 Phase 3; ADR-021; design
//! `docs/plans/p3-binding.md`): a sans-IO state machine over the MDK engine
//! (`inim-mls`) and INIM's frames (`inim-wire`).
//!
//! A node is driven by three calls — [`Node::on_transport_event`] (the transport's
//! events of ADR-025, [`Node::on_datagram`] among them), [`Node::on_tick`]
//! and the user operations — and hands out what the transport must do
//! ([`Node::take_actions`]: the actions of ADR-025, the desired state of
//! every local Destination and the datagrams) and when to wake
//! ([`Node::next_wake`]). Nothing in it blocks, sleeps or opens a socket:
//! Phase 4 puts it behind the daemon and `inim-transport`; the tests drive
//! it from the simulated network in [`sim`] (feature `sim`), which
//! implements the same contract.

pub mod db;
pub mod keeper;
mod link;
mod node;
pub mod profile;
#[cfg(feature = "sim")]
pub mod sim;
#[cfg(feature = "sim")]
pub mod sim_netdb;

pub use link::{kind_of_attempt, retry_delay_ms};
pub use node::{
    ANSWER_ATTEMPTS, APART_MS, BOOTSTRAP_EXTRA_S, BOX_RATE_PER_HOUR, CrashPoint, Delivery,
    DeliveryState, ENROLL_CLOSE_S, ENROLL_LINGER_S, EnrollRequestView, GroupStatus, InvitationView,
    InviteOptions, KP_RENEW_S, LINK_RATE_PER_HOUR, LINK_REQUEST_S, LIVE_SEARCH_MS, LinkOptions,
    LinkView, MAX_BOX_QUEUE, MAX_CLAIMS, MAX_ENROLL_FRAGMENTS, MAX_LINK_QUEUE, MAX_LINKS,
    MAX_OUTSTANDING_INVITES, MAX_SEARCHES, Node, NodeEvent, NodeOptions, OFFER_LIFETIME_S,
    OFFER_RETRY_CAP_S, OFFER_RETRY_S, OfferCheck, OpId, READ_FLOODFILLS, READ_FLOODFILLS_JAVA,
    RecoveryStatus, RejoinOffer, RevocationState, RevocationStatus, SearchOptions, SearchStart,
    SearchState, SearchView, WATCH_COPIED_MS, WATCH_EVERY_MS, WATCH_MS,
};

/// An account id: the 32-byte x-only public key (the npub's bytes).
pub type Npub = [u8; 32];
/// An I2P Destination hash.
pub type Dest = [u8; 32];

/// The I2P datagram format a unit is sent as (ADR-002): Datagram3 first,
/// Datagram2 for the first retry, then alternating.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DatagramKind {
    D3,
    D2,
}

/// Keys on one lane's client list (ADR-023: `82 − 1 − L_max`, L_max = 3;
/// `inim-els`'s bound, ADR-025 A3).
pub const LANE_KEYS: usize = inim_transport_api::MAX_CLIENT_KEYS;
/// Lanes of a profile by default (ADR-023 item 7: `lanes_full` beyond).
pub const MAX_LANES: u8 = 8;
/// Seconds a lane other than lane 1 stays open with no peer (ADR-023 item
/// 6); tests set less with [`NodeOptions::lane_idle_s`].
pub const LANE_IDLE_S: u64 = 86_400;

/// First retry after an attempt (E-3, E-10).
pub const FIRST_RETRY_MS: u64 = 3_000;
/// Backoff cap (§8.3).
pub const RETRY_CAP_MS: u64 = 600_000;
/// Gap between units to a cold peer (E-3 New Session limit). i2pd takes a
/// New Session at a Destination only when more than 200 ms passed since the
/// last one it took (`INCOMING_SESSIONS_MINIMAL_INTERVAL`, a strict `>`), so
/// a gap of exactly 200 ms lost every second unit whenever the tunnels'
/// jitter narrowed it: 250 ms (patch D3, was 200).
pub const COLD_GAP_MS: u64 = 250;
/// Gap between two `HELLO`s of a node, whatever their lanes and peers
/// (patch D3): the contacts of one lane answer it about this far apart, and
/// each answer is a New Session at that lane, so the same gap as to a cold
/// peer. A start with eight full lanes sends 624 in about 2.6 minutes.
pub const HELLO_GAP_MS: u64 = COLD_GAP_MS;
/// A peer's `HELLO` resets its sessions at most this often (patch D3):
/// against a duplicated or a misused `HELLO`. Two `HELLO`s of two runs of
/// one contact are further apart (its restart and its lane's E3), so a
/// restart's `HELLO` is never held back (the stand's TS6, TS7, TS11 restart
/// Alice's core three times within a few minutes).
pub const HELLO_RESET_MIN_MS: u64 = 5_000;
/// The protocol version a `HELLO` names (spec §6.3, p3-binding §2).
pub const HELLO_VERSION: u64 = 1;
/// Attempts of a `HELLO` that its contact does not acknowledge (patch D3):
/// the frame layer's delays, 3, 6, 12, 24 s (± 20 %).
pub const HELLO_ATTEMPTS: u32 = 5;
/// Units in flight to a warm peer (E-3 window).
pub const WINDOW: usize = 8;
/// A unit not acknowledged after this long no longer counts as in flight.
pub const INFLIGHT_TIMEOUT_MS: u64 = 3_000;
/// MLS reads a message as long as fewer than this many later ones of its
/// sender in its epoch were read before it (the engine's
/// `DEFAULT_OUT_OF_ORDER_TOLERANCE`; row DL1 checks it): the key of an older
/// one is gone.
pub const OUT_OF_ORDER: u64 = 100;
/// So no message leaves more than this many places ahead of the oldest one
/// of its group the peer has not taken (Phase 5 patch 1). The rest of
/// [`OUT_OF_ORDER`] is for places that never left (a crash between the
/// encryption and its record).
pub const ORDER_WINDOW: u64 = 64;
/// Epochs behind its own in which a member still reads a message (the
/// engine's `V1_APP_MESSAGE_PAST_EPOCH_LIMIT`; row DL1).
pub const PAST_EPOCHS: u64 = 5;
/// After this many attempts in a row that the peer was heard after, without
/// a word on the frame, the messages behind it wait no longer: the peer
/// cannot take it in. At 30 % loss either way 1 frame in 200 is lost as often
/// by chance, over 13 minutes; the peer then may not read it, and it is
/// encrypted again.
pub const IGNORED_ATTEMPTS: u32 = 8;
/// A frame the peer holds unopened is asked about no sooner than this.
pub const HELD_PROBE_MS: u64 = 30_000;
/// How long a member on my own branch and epoch may say it holds a message
/// of mine unopened before I take it for unreadable: its engine tries what
/// it holds after every change of epoch, in slices.
pub const HELD_GRACE_MS: u64 = 60_000;
/// Times one message is encrypted for a member that could not read it
/// before, the first time included; then its delivery has failed (Signal
/// Desktop and WhatsApp Web stop after five as well).
pub const MAX_ENCRYPTIONS: u32 = 5;
/// Secondary targets are retried this long after the first ACK, then
/// abandoned (`sync_window`, §6.8).
pub const SYNC_WINDOW_MS: u64 = 14 * 24 * 3_600 * 1_000;
/// `KP_FETCH` gives up after this many attempts (`kp_unavailable`).
pub const KP_FETCH_ATTEMPTS: u32 = 6;
/// Attempts of a relayed offer (patch C2); after them the sender's own
/// resend of the offer covers the target's silence.
pub const RELAY_ATTEMPTS: u32 = 8;
/// `EVENT`s a lane takes per minute from Destinations no contact is bound
/// to (spec §6.5, §7.6; patch C2: a migrated contact before its card update).
pub const UNKNOWN_EVENTS_PER_MIN: u32 = 30;
/// Unconsumed KeyPackages one peer may hold from this node.
pub const MAX_UNCONSUMED_KP_PER_PEER: usize = 2;
/// Largest app payload the node hands to the engine (its `EVENT` must fit in
/// 64 fragments with the MLS overhead).
pub const MAX_APP_PAYLOAD: usize = 256 * 1024;
/// How long a completed inbound frame is remembered, to re-ACK duplicates.
pub const DONE_MEMORY_MS: u64 = 600_000;
/// How long an invitee waits for the author's answer to an `OFFER_STATE`
/// query before it shows the offer as not confirmed (ADR-021 item 9).
pub const OFFER_QUERY_MS: u64 = 30_000;

/// A halted copy's recovery request lives this long, in seconds (MDK
/// `REQUEST_LIFETIME_SECS`; ADR-021 item 10).
pub const RECOVERY_REQUEST_S: u64 = 600;
/// A request's expiry may be this far past the request lifetime (clock skew).
pub const RECOVERY_SKEW_S: u64 = 60;
/// Delays between a halted copy's sends of one request (MDK
/// `RECOVERY_RETRY_SECS`).
pub const RECOVERY_RETRY_MS: [u64; 5] = [5_000, 15_000, 30_000, 60_000, 120_000];
/// Sends of one recovery episode before it parks until the user retries
/// (MDK `MAX_RECIPIENT_ATTEMPTS`).
pub const RECOVERY_MAX_SENDS: u32 = 32;
/// After a coordinator stages a recovery of a member, it stages none for
/// that member of that group for this long (MDK `COMMIT_COOLDOWN_SECS`).
pub const RECOVERY_COOLDOWN_MS: u64 = 600_000;
/// Recoveries a node coordinates at once.
pub const RECOVERY_MAX_SERVES: usize = 256;

/// Errors of the node. Messages carry no key material or content.
#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    #[error("{0}")]
    Host(#[from] inim_mls::host::HostError),
    #[error("database: {0}")]
    Db(String),
    #[error("refused: {0}")]
    Refused(&'static str),
    /// Our own transport policy refuses every other member of the group
    /// (I2CP `MessageStatus` 5, ADR-021 item 8): nothing was sent or staged.
    #[error("access revoked for every other member")]
    AccessRevoked,
    /// A crash point was hit (feature `sim`): the node must be dropped.
    #[error("crashed at {0:?}")]
    Crashed(CrashPoint),
}

impl From<inim_mls::cgka_traits::error::EngineError> for NodeError {
    fn from(e: inim_mls::cgka_traits::error::EngineError) -> Self {
        NodeError::Host(e.into())
    }
}

impl From<inim_mls::cgka_traits::storage::StorageError> for NodeError {
    fn from(e: inim_mls::cgka_traits::storage::StorageError) -> Self {
        NodeError::Host(e.into())
    }
}

pub type Result<T> = std::result::Result<T, NodeError>;

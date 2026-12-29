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

mod answers;
pub mod db;
pub mod keeper;
mod link;
mod node;
mod pace;
pub mod profile;
mod reply;
#[cfg(feature = "sim")]
pub mod sim;
#[cfg(feature = "sim")]
pub mod sim_netdb;
mod stream_keys;
mod ways;

pub use db::{ChangeKind, EventRow, MakeRow, Told};
pub use link::{kind_of_attempt, retry_delay_ms};
pub use node::{
    ANSWER_ATTEMPTS, APART_MS, BOOTSTRAP_EXTRA_S, BOX_RATE_PER_HOUR, Change, ChangeState,
    CrashPoint, Delivery, DeliveryState, ENROLL_CLOSE_S, ENROLL_LINGER_S, EnrollRequestView,
    FILES_EVERY_MS, GroupStatus, HELLO_AGAIN_MS, InvitationView, InviteOptions, KP_RENEW_S,
    LINK_RATE_PER_HOUR, LINK_REQUEST_S, LIVE_SEARCH_MS, LinkOptions, LinkView, MAX_BOX_QUEUE,
    MAX_CLAIMS, MAX_ENROLL_FRAGMENTS, MAX_LINK_LIFETIME_S, MAX_LINK_QUEUE, MAX_LINKS,
    MAX_OUTSTANDING_INVITES, MAX_SEARCHES, Node, NodeEvent, NodeOptions, OFFER_LIFETIME_S,
    OFFER_RETRY_CAP_S, OFFER_RETRY_S, OfferCheck, OpId, ProtocolMismatch, READ_FLOODFILLS,
    READ_FLOODFILLS_JAVA, RecoveryStatus, RejoinOffer, RevocationState, RevocationStatus, Rift,
    RiftKind, SearchOptions, SearchStart, SearchState, SearchView, WATCH_COPIED_MS, WATCH_EVERY_MS,
    WATCH_MS, Withdrawn,
};
pub use reply::{reply_tags, reply_to};
pub use ways::{WayView, WaysReader};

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
/// A `HELLO` that left less than this before the router had read the lane's
/// list back arrives after it: its reset finds the list, and no second one is
/// needed (Phase 5 patch P5.5).
pub const HELLO_FRESH_MS: u64 = 1_000;
/// While one reset follows another the time between them doubles, up to this
/// (Phase 5 patch 3): a contact that says `HELLO` over and over does not
/// make this device look up its LeaseSet every five seconds.
pub const HELLO_RESET_MAX_MS: u64 = 300_000;
/// After this long without a reset it begins with [`HELLO_RESET_MIN_MS`]
/// again.
pub const HELLO_RESET_REST_MS: u64 = 3_600_000;
/// The protocol version a `HELLO` names (spec §6.3, p3-binding §2).
pub const HELLO_VERSION: u64 = 1;
/// Attempts of a `HELLO` that its contact does not acknowledge (patch D3):
/// the frame layer's delays, 3, 6, 12, 24 s (± 20 %).
pub const HELLO_ATTEMPTS: u32 = 5;
/// Units in flight to a warm peer (E-3 window), to begin with and at least.
pub const WINDOW: usize = 12;
/// At most, once the way has shown that it carries them.
pub const WINDOW_MAX: usize = 64;
/// How long the first answer of a peer is waited for (Phase 5 patch 3).
pub const START_TIMEOUT_MS: u64 = FIRST_RETRY_MS;
/// So many of the times a unit left are kept, to tell which of them the
/// answers belong to.
pub const TIMES_KEPT: usize = 8;
/// Bounds of the wait once the round trip is known.
pub const TIMEOUT_MIN_MS: u64 = 1_000;
pub const TIMEOUT_MAX_MS: u64 = 60_000;
/// The shortest round trip is forgotten after one to two of these: another
/// tunnel may be much longer than the one before it.
pub const PATH_MEMORY_MS: u64 = 60_000;
/// While an enrollment is young somebody looks at the screen: its frames are
/// repeated at least once in [`TIMEOUT_MAX_MS`], for this long after the first
/// attempt; then as seldom as everything else.
pub const ENROLL_EAGER_MS: u64 = 30 * 60_000;
/// Attempts of one frame without a word on it, from which on the wait doubles
/// with each, even if the peer is there and answers others.
pub const PATIENCE: u32 = 8;
/// A peer that was there just now and falls silent is asked at least this
/// often for [`LOST_WAY_MS`], at most [`LOST_PROBES`] times more than
/// [`PATIENCE`]: a tunnel that broke is replaced within a minute or so.
pub const LOST_PROBE_MS: u64 = 15_000;
pub const LOST_WAY_MS: u64 = 180_000;
pub const LOST_PROBES: u32 = 8;
/// `ACK`s to one peer leave at most this often, with all there is to say.
pub const ACK_GAP_MS: u64 = 200;
/// An `ACK` with fewer entries than this says again what was said last.
pub const ACK_AGAIN: usize = 16;
/// For this long: later its sender has asked again itself.
pub const ACK_AGAIN_MS: u64 = 120_000;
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
/// Places past [`ORDER_WINDOW`] for a message that says how to reach a device
/// (Phase 5 patch 3): without it the peer may not be able to say that it took
/// the others.
pub const WAY_PLACES: u64 = 16;
/// Epochs behind its own in which a member still reads a message (the
/// engine's `V1_APP_MESSAGE_PAST_EPOCH_LIMIT`; row DL1).
pub const PAST_EPOCHS: u64 = 5;
/// After this many attempts in a row that the peer was heard after, without
/// a word on the frame, the messages behind it wait no longer: the peer
/// cannot take it in. At 30 % loss either way 1 frame in 200 is lost as often
/// by chance, over 13 minutes; the peer then may not read it, and it is
/// encrypted again.
pub const IGNORED_ATTEMPTS: u32 = 8;
/// After this many attempts in a row of one frame without a sign of its peer
/// (some 45 s) the peer is taken to be away (Phase 5 patch 2): one unit of
/// the oldest frame goes on asking, everything else waits until the peer is
/// heard. At 30 % loss either way one lone frame in 15 meets this by chance,
/// and then only waits for the next answer.
pub const AWAY_ATTEMPTS: u32 = 4;
/// A question to a peer that is away: not answered for this long, it does not
/// count for the round trip of a later one, and another frame may ask.
pub const AWAY_PROBE_MS: u64 = 30_000;
/// Something new for a peer that is away: it is asked at once, but this long
/// after the last question (Phase 5 patch 3; 30 s until then: now that the
/// questions are a minute apart, a text would meet that wait every other
/// time).
pub const AWAY_NEW_MS: u64 = 8_000;
/// But for each peer that is away this long, up to [`AWAY_PROBE_MS`]: a busy
/// group with many absent members.
pub const AWAY_NEW_SHARE_MS: u64 = 1_000;
/// A peer away for this long is asked [`AWAY_LONG_FACTOR`] times more seldom,
/// once an hour at the end: a contact that comes back says so itself (its
/// `HELLO`), so does this device when its own lane was down.
pub const AWAY_LONG_MS: u64 = 24 * 3_600_000;
pub const AWAY_LONG_FACTOR: u64 = 6;
/// A peer that was heard since the start and went away less than
/// [`AWAY_SOON_MS`] ago is asked at least this often (0 to 20 % sooner): a
/// phone goes from one network to another, a laptop is opened again, and
/// neither node knows that the way is back (Phase 5 patch 3).
pub const AWAY_SOON_GAP_MS: u64 = 60_000;
pub const AWAY_SOON_MS: u64 = 3_600_000;
/// But for each peer that is away and asked at least this long: many of them
/// together cost no more than one question in this time.
pub const AWAY_SHARE_MS: u64 = 4_000;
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
/// Changes of a group are kept for others this long after they came.
pub const SYNC_CHANGES_MS: u64 = 90 * 24 * 3_600 * 1_000;
/// Of each group so many messages are kept for others, …
pub const SYNC_MESSAGES: u32 = 5_000;
/// … so many changes, …
pub const SYNC_CHANGES: u32 = 1_000;
/// … and so many bytes of both.
pub const SYNC_BYTES: u64 = 64 * 1024 * 1024;
/// Something came to a group: it is compared with other members between this
/// long and twice as long after (ADR-006), …
pub const SYNC_QUIET_MS: u64 = 60_000;
/// … but not again within this time.
pub const SYNC_GAP_MS: u64 = 300_000;
/// A member that has not got all of mine yet is given so long to come to the
/// branch that leads, before the user is told of a split.
pub const SYNC_UNEVEN_MS: u64 = 6 * SYNC_GAP_MS;
/// Nothing came to a group: one member is asked all the same, between this
/// long and twice as long after the last round.
pub const SYNC_IDLE_MS: u64 = 24 * 3_600 * 1_000;
/// One member after the other is asked at this distance.
pub const SYNC_NEXT_MS: u64 = 10_000;
/// A comparison not answered in this time is given up, until the member is
/// heard.
pub const SYNC_ANSWER_MS: u64 = 45_000;
/// What was asked for and does not come: nothing of it for this long.
pub const SYNC_SEND_MS: u64 = 90_000;
/// A message held unopened: its sender is asked for what is missing after
/// this long.
pub const SYNC_HELD_MS: u64 = 30_000;
/// A member that was brought back and is still listed as one whose copy went
/// another way ([`Node::rifts`]) is asked again between this long and twice as
/// long after: its user may have agreed, and nobody has to say so. Listed for
/// long, it is asked less often: after an eighth of that time, up to a day.
pub const SYNC_LISTED_MS: u64 = 20 * 60_000;
/// A member is in a later or another state of the group: it is asked after
/// this long.
pub const SYNC_ASTRAY_MS: u64 = 60_000;
/// Somebody who could not be asked is heard: it is asked after this long.
pub const SYNC_BACK_MS: u64 = 15_000;
/// Who sees in a question that the asker has something else asks in turn
/// between this long and twice as long after.
pub const SYNC_REACT_MS: u64 = 1_000;
/// Frames of one epoch compared as one; more are divided.
pub const SYNC_SPLIT: usize = 256;
/// What was made more epochs ahead of the one this device is in is not
/// asked for yet.
pub const SYNC_AHEAD: u64 = 16;
/// A change that would make older messages unreadable, before it is known
/// that none of them is lacking, waits this long at most without any
/// progress.
pub const SYNC_DOOR_MS: u64 = 180_000;
/// `SYNC_REQ`s of one peer looked at in a minute.
pub const SYNC_PER_MIN: u32 = 60;
/// `KP_FETCH` gives up after this many attempts (`kp_unavailable`); one for an
/// invitation or a new group goes on until the member is heard (Phase 5
/// patch 2).
pub const KP_FETCH_ATTEMPTS: u32 = 6;
/// KeyPackages of a member asked for in a row because none was of use; then
/// it is not invited.
pub const KP_TRIES: u32 = 6;
/// Once the first of several KeyPackages is here, the others are waited for
/// this long; who has not answered then is invited later.
pub const GATHER_MS: u64 = 60_000;
/// Messages of mine in one epoch after which my leaf gets new keys (a new
/// epoch). Half of what a member may miss of them and still read the next
/// (the engine's `DEFAULT_MAXIMUM_FORWARD_DISTANCE`, 1000).
pub const REFRESH_MESSAGES: u64 = 500;
/// Or this long after the first of them, in seconds (MDK's own app renews
/// after 24 to 36 days).
pub const REFRESH_AGE_S: u64 = 30 * 86_400;
/// My messages of a branch of the group that lost are sent again this long
/// after it did, if it has not come back.
pub const RESEND_LOST_MS: u64 = 30_000;
/// What waited too long is looked for this often.
pub const SWEEP_MS: u64 = 600_000;
/// How long a change that ended is remembered, in seconds.
pub const CHANGE_MEMORY_S: u64 = 14 * 86_400;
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
    /// A database of the profile is damaged (`core` or `engine`): nothing is
    /// sent on it (Phase 5 patch P5.5, AC-T-12).
    #[error("the {what} database is damaged: {detail}")]
    Damaged { what: &'static str, detail: String },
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

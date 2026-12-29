//! The node: engine + frame layer + KeyPackage exchange + projection into
//! the INIM database (p3-binding §2–§9).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use inim_core::Key32;
use inim_mls::cgka_engine::{ConvergenceClock, key_package_metadata};
use inim_mls::cgka_traits::app_components::NOSTR_ROUTING_COMPONENT_ID;
use inim_mls::cgka_traits::app_event::{MARMOT_APP_EVENT_KIND_CHAT, MarmotAppEvent};
use inim_mls::cgka_traits::engine::{
    CgkaEngine, CreateGroupRequest, GroupEvent, KeyPackage, SendIntent, SupersededIntentOutcome,
    SupersededIntentReport,
};
use inim_mls::cgka_traits::engine_state::GroupLifecycleState;
use inim_mls::cgka_traits::group::ProtocolProfile;
use inim_mls::cgka_traits::message::MessageState as EngineMessageState;
use inim_mls::cgka_traits::storage::{CommittedRosterStorage, GroupStorage, MessageStorage};
use inim_mls::cgka_traits::transport::{
    Timestamp, TransportEnvelope, TransportMessage, TransportSource,
};
use inim_mls::cgka_traits::types::{GroupId, MemberId, MessageId};
use inim_mls::host::{Acked, Host, Refusal, Wire, endpoint_for, member_of};
use inim_transport_api::{Action, Kind, LocalId, Version};
use inim_wire::frag::{Insert, Reassembler, ReassemblyLimits};
use inim_wire::{
    AckBody, AckEntry, AckLevel, EventBody, EventKind, FRAME_SIZE, Frame, FrameType, KpResp,
    KpResult, OfferState, OfferStateBody, WireError, frame_id_of, group_message_id, welcome_id,
};
use k256::schnorr::SigningKey;
use sha2::{Digest, Sha256};

use crate::answers::Diag;
use crate::db::{
    ChangeKind, ChangeMember, Db, Direction, InboxRow, IssuedKp, IssuedOffer, LocalDestRow,
    MakeRow, MessageRow, MessageState, SeenOffer, Stored, Told,
};
use crate::link::{Answer, Link, Unit, What};
use crate::profile::{
    self, BLANK_D_TAG, ContactLabel, INIM_APP_KIND, LabelSource, PROFILE_D_TAG, ProfileFields,
};
use crate::reply::reply_to;
use crate::ways::WaysReader;
use crate::{
    DONE_MEMORY_MS, DatagramKind, Dest, KP_FETCH_ATTEMPTS, MAX_APP_PAYLOAD,
    MAX_UNCONSUMED_KP_PER_PEER, NodeError, Npub, RELAY_ATTEMPTS, Result, SYNC_WINDOW_MS,
};

mod card;
mod changes;
mod conversation;
mod damage;
mod delivery;
mod dests;
mod enroll;
mod hello;
mod links;
mod offer;
mod protocol;
mod read;
mod recovery;
mod request_box;
mod revoke;
mod rotation;
mod search;
mod standing;
mod streams;
mod sync;

pub use changes::{Change, ChangeState};
pub(crate) use damage::CORE as CORE_DB;
pub use damage::FILES_EVERY_MS;
pub use delivery::{Delivery, DeliveryState, Withdrawn};
pub use offer::{OFFER_LIFETIME_S, OFFER_RETRY_CAP_S, OFFER_RETRY_S};
pub use protocol::{HELLO_AGAIN_MS, ProtocolMismatch};
pub use sync::{Rift, RiftKind};

/// The `RemoteRef` a card names (the simulator's `card_hash`).
#[cfg(feature = "sim")]
pub(crate) fn card_remote_pub(
    card: &inim_wire::contact::ContactCard,
) -> inim_transport_api::RemoteRef {
    dests::card_remote(card)
}

pub use enroll::{
    ANSWER_ATTEMPTS, BOOTSTRAP_EXTRA_S, ENROLL_CLOSE_S, ENROLL_LINGER_S, EnrollRequestView,
    InvitationView, InviteOptions, KP_RENEW_S, MAX_CLAIMS, MAX_ENROLL_FRAGMENTS,
    MAX_OUTSTANDING_INVITES,
};
use enroll::{CLAIM_ACCEPTED, CLAIM_ANSWERED, CLAIM_PENDING, IN_ACCEPTED, IN_ACK, IN_REQUESTED};
pub use links::{
    LINK_RATE_PER_HOUR, LINK_REQUEST_S, LinkOptions, LinkView, MAX_LINK_LIFETIME_S, MAX_LINK_QUEUE,
    MAX_LINKS,
};
pub use recovery::RecoveryStatus;
pub use request_box::{
    APART_MS, BOX_RATE_PER_HOUR, MAX_BOX_QUEUE, READ_FLOODFILLS, READ_FLOODFILLS_JAVA,
    WATCH_COPIED_MS, WATCH_EVERY_MS, WATCH_MS,
};
pub use revoke::{RevocationState, RevocationStatus};
pub use search::{
    LIVE_SEARCH_MS, MAX_SEARCHES, SearchOptions, SearchStart, SearchState, SearchView,
};

/// The transport kind of a unit (ADR-025 `Kind`).
fn wire_kind(k: DatagramKind) -> Kind {
    match k {
        DatagramKind::D2 => Kind::D2,
        DatagramKind::D3 => Kind::D3,
    }
}

/// Handle of a user operation that completes later (KeyPackages first).
pub type OpId = u64;

/// Where a crash can be injected (feature `sim`; matrix row C1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashPoint {
    /// `engine.send` returned, nothing frozen yet.
    AfterSendBeforeFreeze,
    /// Fanout frozen (H1), nothing sent yet.
    AfterFreezeBeforeTransmit,
    /// Some fragments of a frame left, the others not.
    BetweenFragments,
    /// `ingest` / `join_welcome` returned, no `ACK` sent.
    AfterIngestBeforeAck,
    /// A DELIVERED arrived, the commit not yet confirmed.
    AfterDeliveredBeforeConfirm,
    /// Commit confirmed, owed Welcomes not yet sent.
    AfterConfirmBeforeWelcome,
    /// Invitee: the request and every key persisted, nothing handed out
    /// (ADR-005 steps 2–3).
    EnrollAfterRequestPersisted,
    /// Inviter: a valid request persisted (`claimed`), no `ACK` sent.
    EnrollAfterClaimPersisted,
    /// Inviter: the acceptance persisted (placed, consumed), nothing handed
    /// out (step 5).
    EnrollAfterAcceptPersisted,
    /// Invitee: the inviter's card stored (`accepted`), no `ACK` sent
    /// (step 6).
    EnrollAfterResponseStored,
    /// Two crossed enrollments, both accepted: my acceptance rolled back,
    /// the inviter's answer not stored yet (patch D4).
    EnrollAfterCrossedRolledBack,
    /// Inviter: the response's `ACK` persisted, no group created (step 7).
    EnrollAfterResponseDelivered,
    /// Inviter: the 1:1 group created, its id not stored.
    EnrollAfterGroupCreated,
    /// Either side: the enrollment stored as established, what it met (my
    /// open request, a request waiting for me) not settled (patch D4).
    EnrollAfterEstablished,
    /// Link owner: a request queued (`pending`), no credential handed out,
    /// no `ACK` sent (patch B2).
    LinkAfterRequestPersisted,
    /// Seeker: my request and its invitation stored, nothing put into the
    /// box yet (patch D10).
    SearchAfterPersisted,
    /// Owner: a request found in my box stored, nobody told (patch D10).
    BoxAfterRequestPersisted,
    /// A contact that lost me is to be added again: its old access is
    /// revoked, its request not taken yet (patch D10).
    AgainAfterOldRevoked,
    /// A revocation persisted (§7.9 B.5), no action handed out.
    RevokeAfterPersisted,
    /// Inviter: a credential rotation persisted, its `NewKey` not sent
    /// (patch C1).
    RotateAfterPersisted,
    /// Lane owner: the peer's new client key persisted, no A3 handed out,
    /// no `Applied` sent.
    RotateAfterApplied,
    /// A lane migration is stored (new row, cards owed), nothing emitted
    /// (patch C2).
    LaneAfterMigrated,
    /// My offer to a group member is stored, not sent.
    OfferAfterPersisted,
    /// A member became a peer by offers (stored), nothing emitted.
    OfferAfterCompleted,
    /// An own message is stored, the engine has not got it (Phase 5 patch 1).
    MessageAfterStored,
    /// The engine took a group message in, the node has not stored it.
    AfterIngestBeforeStored,
    /// A member cannot read a message of mine: stored as to be encrypted
    /// again, its old copy not given up yet.
    MessageAfterUnreadable,
    /// A message of mine is to be withdrawn and does not go out any more; that
    /// it is taken back is not told yet (Phase 5 patch P5.5).
    MessageBeforeWithdrawn,
    /// What the user has read is stored, no receipt says it yet (Phase 5 patch
    /// P5.5).
    ReadBeforeReceipt,
    /// A read receipt is stored, the engine has not got it (Phase 5 patch
    /// P5.5).
    ReceiptAfterStored,
    /// A message with my stream key is stored, and with it the key; neither the
    /// transport nor the engine has it (E-13).
    StreamKeyAfterStored,
    /// A contact's stream key is stored, and it is not said that it was handled.
    StreamKeyAfterTaken,
    /// A change of a group is stored, the engine has not got it (Phase 5
    /// patch 2).
    ChangeAfterStored,
    /// The engine founded a group, the node has not noted which.
    FoundedBeforeStored,
}

/// Times in a row the engine is asked at its own pace for what it did not
/// settle (20 s, or as many of its slices); then twice as seldom each time,
/// up to [`POLL_CAP_MS`].
const PATIENT_POLLS: u32 = 100;
const POLL_CAP_MS: u64 = 600_000;
/// Times the engine may fail at a frame before its sender is answered.
const INGEST_TRIES: u32 = 3;

/// Epochs back from the present one in which a row may still change branch
/// (the engine rewinds 6).
const CHECK_EPOCHS: u64 = 16;

/// What happened, for the application (the daemon / agent API later).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeEvent {
    GroupCreated {
        op: OpId,
        group: Vec<u8>,
    },
    Invited {
        op: OpId,
        group: Vec<u8>,
    },
    KeyPackage {
        op: OpId,
        peer: Npub,
        key_package: Vec<u8>,
    },
    OpFailed {
        op: OpId,
        reason: &'static str,
    },
    /// The invitee persisted its join (its DELIVERED for the Welcome).
    WelcomeDelivered {
        group: Vec<u8>,
        to: Npub,
    },
    Joined {
        group: Vec<u8>,
        welcomer: Option<Npub>,
    },
    /// A message came (not one of INIM's own payloads).
    Message {
        group: Vec<u8>,
        author: Npub,
        app_event_id: String,
        kind: u64,
    },
    /// A message of mine (not one of INIM's own payloads) is stored and will
    /// go, now or when its turn comes: written with the message itself
    /// (Phase 5 patch P5.5).
    MessageQueued {
        group: Vec<u8>,
        app_event_id: String,
    },
    /// The contact `npub` speaks a version of the protocol that this node does
    /// not, or needs of it what it cannot do ([`Node::protocol_of`]): told
    /// once, until something of it is understood again, which `None` says
    /// (Phase 5 patch P5.5, AC-T-28).
    ContactProtocol {
        npub: Npub,
        mismatch: Option<ProtocolMismatch>,
    },
    /// The user took a message of mine back ([`Node::cancel_message`]).
    /// `gone`: nobody has it and nobody will, and it is forgotten; else
    /// whoever has it keeps it.
    MessageWithdrawn {
        group: Vec<u8>,
        app_event_id: String,
        gone: bool,
    },
    /// The state of `group` in the engine's database cannot be read: nothing
    /// is sent there, and what others write cannot be read, until this device
    /// is given a new copy ([`GroupStatus::Damaged`]). Told once a run (Phase
    /// 5 patch P5.5).
    GroupDamaged {
        group: Vec<u8>,
        reason: &'static str,
    },
    /// A message is on a branch of its group that lost: nobody reads it any
    /// more, or it is sent again. `message_id`: what the engine calls it.
    MessageInvalidated {
        group: Vec<u8>,
        app_event_id: String,
        message_id: Vec<u8>,
    },
    /// A message marked invalidated counts again: its branch was selected
    /// after all, or, one of mine, it was sent again on the other.
    MessageRestored {
        group: Vec<u8>,
        app_event_id: String,
        message_id: Vec<u8>,
    },
    /// An own application message reached no member and has no target left
    /// (`reason` `access_revoked`: our transport policy refuses every member
    /// it was owed to, ADR-021 item 8).
    NotDelivered {
        group: Vec<u8>,
        app_event_id: String,
        message_id: Vec<u8>,
        reason: &'static str,
    },
    /// A message of mine (not one of INIM's own payloads) got further at
    /// one recipient: it holds it (`Received`), stored it (`Delivered`), its
    /// user has read it (`Read`), or it will not get it (`Failed`, with the `reason` of
    /// [`Delivery::reason`]). [`Node::deliveries`] has all of them.
    Delivery {
        group: Vec<u8>,
        app_event_id: String,
        npub: Npub,
        state: DeliveryState,
        reason: Option<String>,
    },
    /// One of my changes got further ([`Node::changes`]). `reason`: why, for
    /// `Failed`; `superseded` for one that is `Queued` again because its
    /// branch of the group lost.
    Change {
        change: OpId,
        /// `None`: the group is not founded yet.
        group: Option<Vec<u8>>,
        kind: ChangeKind,
        state: ChangeState,
        reason: Option<String>,
    },
    /// `to` can never join from the invitation it got (it lost the keys for
    /// it). The node removes it and invites it anew by itself, once.
    WelcomeFailed {
        group: Vec<u8>,
        to: Npub,
    },
    /// `from` invited me to a group, and this device cannot join from the
    /// invitation; `from` is told.
    WelcomeUnusable {
        from: Npub,
        reason: String,
    },
    /// I am not in the group any more: removed, or gone by myself. What was
    /// said stays.
    GroupEnded {
        group: Vec<u8>,
    },
    /// The change that had put me out of the group lost to another branch: I
    /// am in it.
    GroupReturned {
        group: Vec<u8>,
    },
    /// The copy of the group of a member and mine will not come together by
    /// themselves ([`Node::rifts`]).
    GroupRift {
        group: Vec<u8>,
        rift: Rift,
    },
    /// They have: mine and that of `npub`, or, if it is `None`, those of all.
    GroupMended {
        group: Vec<u8>,
        npub: Option<Npub>,
    },
    /// The engine fails at something another member sent (`message`), or at
    /// its own work for the group (`group`), time after time. Once per group
    /// and run.
    EngineTrouble {
        group: Vec<u8>,
        what: &'static str,
        reason: String,
    },
    ProfileUpdated {
        npub: Npub,
    },
    /// An own group change (rename, invite, removal, component edit) lost
    /// a same-epoch race to another branch, and what became of it: the
    /// engine's decision (`Reissued`, `Conflict`, `AlreadySatisfied`,
    /// `ReinviteRequired`, `Abandoned`, …). An invite needs fresh
    /// KeyPackages, which the node fetches itself (p3-binding §12).
    ChangeSuperseded {
        group: Vec<u8>,
        kind: String,
        outcome: String,
    },
    /// The answer to [`Node::check_rejoin_offer`]: what the offer's author
    /// says of it, or `Unconfirmed` when it did not answer within
    /// [`crate::OFFER_QUERY_MS`] (consent is not blocked). `copy_ahead` is a
    /// local hint only: the copy this device holds is at a later epoch than
    /// the offer (ADR-021 item 9).
    OfferChecked {
        group: Vec<u8>,
        welcome_id: Vec<u8>,
        state: OfferCheck,
        copy_ahead: bool,
    },
    /// The group's engine reached `Unrecoverable` (spec `FORKED`): sending
    /// to it halts, nothing of it is applied, and the node asks an admin to
    /// replace this copy (ADR-021 item 10). Once per episode.
    GroupForked {
        group: Vec<u8>,
    },
    /// The halted copy was replaced by a verified Welcome from the
    /// recovery `coordinator` (or is usable again): sending works again.
    GroupRecovered {
        group: Vec<u8>,
        coordinator: Option<Npub>,
    },
    /// The recovery of a halted copy used its sends, or no admin of the copy
    /// is a peer: it waits for [`Node::retry_recovery`].
    RecoveryParked {
        group: Vec<u8>,
    },
    /// As an admin, this node committed the recovery of `member`'s halted
    /// copy (its Welcome follows the commit's confirmation).
    MemberRecovered {
        group: Vec<u8>,
        member: Npub,
    },
    /// The author of a held rejoin offer changed its state: `current` false
    /// hides it, true shows it again (ADR-021 item 9).
    RejoinOfferChanged {
        group: Vec<u8>,
        welcome_id: Vec<u8>,
        current: bool,
    },
    /// A replacement Welcome for a group this device holds a copy of: the
    /// copy is replaced only on the user's consent ([`Node::confirm_rejoin`];
    /// [`Node::decline_rejoin`] refuses it).
    RejoinOffered {
        group: Vec<u8>,
        welcome_id: Vec<u8>,
        welcomer: Option<Npub>,
        epoch: u64,
    },
    /// A request for one of my `ask` invitations waits for my decision
    /// ([`Node::enrollment_requests`], [`Node::accept_request`],
    /// [`Node::reject_request`]).
    EnrollRequest {
        id: [u8; 16],
        npub: Npub,
    },
    /// A contact was placed in my lane `local` (ADR-023 item 2).
    ContactAdded {
        npub: Npub,
        local: LocalId,
    },
    /// The enrollment of the invitation `id` with `npub` is established:
    /// the Welcome of its 1:1 group was processed (invitee) or delivered
    /// (inviter).
    EnrollmentEstablished {
        id: [u8; 16],
        npub: Npub,
    },
    /// An enrollment ended without a contact: `consumed`, `expired`,
    /// `timeout` (invitee), `response_undelivered` (inviter, rolled back).
    EnrollmentFailed {
        id: [u8; 16],
        npub: Npub,
        reason: &'static str,
    },
    /// One of my invitations expired.
    InvitationExpired {
        id: [u8; 16],
    },
    /// ADR-025 E6 (§7.6): a remote's resolved Destination or LeaseSet key
    /// is not the one its card names; nothing was sent to it.
    PeerKeyMismatch {
        local: LocalId,
        remote: Dest,
    },
    /// The queue of my public link `link_id` changed: `waiting` requests
    /// pending (listed by [`Node::enrollment_requests`]; no notification
    /// per request, ADR-005).
    LinkRequests {
        link_id: [u8; 16],
        waiting: usize,
    },
    /// One of my public links expired.
    LinkExpired {
        link_id: [u8; 16],
    },
    /// The requests in my box changed (patch D10): `waiting` for my decision
    /// (listed by [`Node::enrollment_requests`], as those of a link).
    BoxRequests {
        waiting: usize,
    },
    /// A search of mine for `npub` stands elsewhere (patch D10,
    /// [`Node::searches`]).
    SearchChanged {
        id: [u8; 16],
        npub: Npub,
        state: SearchState,
    },
    /// The typed result of a revocation changed (§7.9 B.7).
    RevocationChanged {
        npub: Npub,
        status: RevocationStatus,
    },
    /// A credential rotation with `npub` finished on this side (ADR-005
    /// step 10): the inviter switched to its own key, or the lane's owner
    /// confirmed the peer's new key.
    CredentialRotated {
        npub: Npub,
    },
    /// The bootstrap key of `npub` left my lane's list unrotated at the end
    /// of its window: `npub` cannot reach me until it rotates.
    BootstrapExpired {
        npub: Npub,
    },
    /// The bootstrap window with `npub` ended before my rotation was
    /// confirmed; the rotation keeps trying.
    RotationOverdue {
        npub: Npub,
    },
    /// Lane `n` moved to a new Destination with the same LeaseSet key
    /// (patch C2): `old` closed, `new` opened, its peers sent the new card.
    LaneMigrated {
        n: u8,
        old: LocalId,
        new: LocalId,
    },
    /// A contact's newer card took effect (its Destination or keys).
    CardUpdated {
        npub: Npub,
    },
    /// A group member's offer waits for the user (policy `ask`):
    /// [`Node::accept_offer`] or [`Node::refuse_offer`].
    OfferRequest {
        group: Vec<u8>,
        npub: Npub,
    },
    /// A group member became a peer by offers, placed in `local`.
    OfferCompleted {
        npub: Npub,
        local: LocalId,
    },
    /// My offer to a group member expired unanswered
    /// ([`OFFER_LIFETIME_S`]): no new offer to it until its own offer
    /// arrives or the user accepts its held one (patch C2b).
    OfferExpired {
        npub: Npub,
    },
}

/// What the author of a rejoin offer says of it ([`NodeEvent::OfferChecked`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferCheck {
    /// Its commit is on the author's selected branch.
    Current,
    /// It is not: the offer is hidden and consent is refused.
    Withdrawn,
    /// The author did not answer in time.
    Unconfirmed,
}

/// An invitee's open `OFFER_STATE` query (ADR-021 item 9).
struct OfferQuery {
    group: Vec<u8>,
    peer: Npub,
    frame: [u8; 16],
    deadline: u64,
}

/// A stored rejoin offer ([`NodeEvent::RejoinOffered`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejoinOffer {
    pub welcome_id: Vec<u8>,
    pub welcomer: Option<Npub>,
    pub epoch: u64,
}

/// Group status shown to the user/agent (p3-binding §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupStatus {
    Ok,
    /// The engine repairs the group and queues sends meanwhile.
    Recovering,
    /// `Unrecoverable`: sending halts (spec `FORKED`).
    Forked,
    /// Its state in the database cannot be read (Phase 5 patch P5.5): it needs
    /// a new copy.
    Damaged,
}

/// Where a node keeps its state and with which keys.
#[derive(Clone)]
pub struct NodeOptions {
    pub inim_db: PathBuf,
    pub engine_db: PathBuf,
    /// The profile root key (both database keys derive from it, §9.3).
    pub root: Key32,
    /// The account's Nostr secret key.
    pub nostr_secret: Key32,
    pub clock: Option<Arc<dyn ConvergenceClock>>,
    /// The engine's monotonic clock (its work budgets); `None`: the system
    /// clock. Only the simulator sets it (row V13).
    pub monotonic: Option<Arc<dyn inim_mls::cgka_traits::maintenance::MonotonicClock>>,
    /// Keys one lane's client list holds ([`crate::LANE_KEYS`], 78; tests
    /// set fewer to exercise further lanes, ADR-023).
    pub lane_keys: usize,
    /// Seconds an extra lane stays open with no peer before it is closed
    /// and its keys deleted ([`crate::LANE_IDLE_S`], 24 h; tests set less,
    /// ADR-023 item 6).
    pub lane_idle_s: u64,
    /// Whether the node looks at its databases every so often without a reason
    /// (module `damage`); not in a simulation, where a year takes minutes.
    pub look_at_files: bool,
    /// Whether this node has the stream plane (ADR-026): stream keys are said
    /// and handed to the transport (A10), and `HELLO` names it. Off as long as
    /// the transport does nothing with them (E13.3).
    pub streams: bool,
    /// How an event becomes a row of the table `events`, written with the
    /// state it reports ([`Node::take_numbered_events`]); `None`: events are
    /// told and not kept.
    pub event_row: Option<MakeRow>,
}

impl std::fmt::Debug for NodeOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeOptions")
            .field("inim_db", &self.inim_db)
            .field("engine_db", &self.engine_db)
            .finish_non_exhaustive()
    }
}

/// Collects what the host sends during one call.
#[derive(Default)]
struct Collect(Vec<(MemberId, TransportMessage)>);

impl Wire for Collect {
    fn send(&mut self, _from: &MemberId, to: &MemberId, msg: &TransportMessage) {
        self.0.push((to.clone(), msg.clone()));
    }
}

enum OpKind {
    /// Fresh KeyPackages for an own invite that lost to another branch.
    Reinvite {
        group: Vec<u8>,
        commit: MessageId,
    },
    Fetch,
}

struct Op {
    kind: OpKind,
    members: Vec<Npub>,
    kps: BTreeMap<Npub, KeyPackage>,
}

#[derive(Clone)]
struct Fetch {
    op: OpId,
    peer: Npub,
    tries: u32,
}

struct Done {
    level: AckLevel,
    diag: Option<(u64, [u8; 8])>,
    at: u64,
}

struct Signer(SigningKey);

impl std::fmt::Debug for Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Signer([REDACTED])")
    }
}

fn npub_of(m: &MemberId) -> Option<Npub> {
    m.as_slice().try_into().ok()
}

fn member(n: &Npub) -> MemberId {
    MemberId::new(n.to_vec())
}

fn random16() -> [u8; 16] {
    let mut b = [0u8; 16];
    // The OS RNG failing leaves no safe way to continue.
    #[expect(clippy::expect_used, reason = "no fallback for a failing OS RNG")]
    getrandom::fill(&mut b).expect("OS random number generator");
    b
}

fn random32() -> [u8; 32] {
    let mut b = [0u8; 32];
    #[expect(clippy::expect_used, reason = "no fallback for a failing OS RNG")]
    getrandom::fill(&mut b).expect("OS random number generator");
    b
}

pub struct Node {
    host: Host,
    db: Db,
    me: MemberId,
    npub: Npub,
    signer: Signer,
    link: Link,
    reasm: Reassembler<Npub>,
    done: BTreeMap<(Npub, [u8; 16]), Done>,
    fetches: BTreeMap<[u8; 16], Fetch>,
    ops: BTreeMap<OpId, Op>,
    next_op: OpId,
    wakes: BTreeMap<Vec<u8>, u64>,
    by_dest: BTreeMap<Dest, Npub>,
    dest_of: BTreeMap<Npub, Dest>,
    /// What the transport must do, in order (ADR-025 A1 … A7).
    out: Vec<Action>,
    /// The local Destinations (migration 0004).
    dests: BTreeMap<LocalId, LocalDestRow>,
    /// The local Destinations the transport holds open (A1 handed out, no
    /// A2 since): a revoked link keeps its keys closed (patch B2). Actions
    /// for another `id` are not handed out; its full state goes with A1.
    open_dests: BTreeSet<LocalId>,
    /// The remotes each of them holds a credential for (A5, A6): nothing is
    /// sent to another.
    ring: BTreeSet<(LocalId, Dest)>,
    /// `process_app_inbox` is running (it is not re-entered).
    in_app_inbox: bool,
    /// Groups to look through for members to offer to (patch C2).
    roster_due: BTreeSet<Vec<u8>>,
    /// `(author, target)` of other members' offers just projected.
    relay_candidates: Vec<(Npub, Npub)>,
    /// When a peer's repeated offer was answered last (ms; `answer_repeat`).
    offers_answered: BTreeMap<Npub, u64>,
    /// Offers relayed already.
    relayed: BTreeSet<([u8; 32], Npub)>,
    /// Group `EVENT`s received lately, by transport id, for a relay of an
    /// offer in one that the engine applies later (offer.rs).
    recent_events: BTreeMap<[u8; 32], offer::RecentEvent>,
    /// Unknown-Destination `EVENT`s per lane: (minute, count).
    unknown_events: BTreeMap<LocalId, (u64, u32)>,
    /// Refused A3s and A5s waiting to go out again, by lane (a rotation's,
    /// an enrollment's, a peer's credential).
    rotation_retry: BTreeMap<LocalId, rotation::RotationRetry>,
    /// A request I made, by `(invitation id, inviter)`: the client-list
    /// version of its lane that holds `kAB`; it leaves after E3 for it
    /// (owner decision 2026-12-20, patch D1). Memory only: after a start
    /// the lane's current version, which the start publishes.
    request_wait: BTreeMap<([u8; 16], Npub), Version>,
    /// Lane 1: Phase 3 peers authorized by hash live there.
    lane1: LocalId,
    /// The lane of each contact made by enrollment.
    lane_of: BTreeMap<Npub, LocalId>,
    lane_keys: usize,
    lane_idle_s: u64,
    /// The next check of the extra lanes (ADR-023 item 6); 0: not yet
    /// checked since the start.
    lanes_check_at: u64,
    /// E5 per local Destination.
    up: BTreeMap<LocalId, bool>,
    /// E3: the highest verified client-list version per local Destination
    /// (per transport session: not persisted).
    verified: BTreeMap<LocalId, Version>,
    /// The enrollment frame layer (Datagram2 only), keyed by pair.
    elink: Link,
    ereasm: Reassembler<[u8; 32]>,
    /// Pair key → (local Destination, remote Destination).
    pairs: BTreeMap<[u8; 32], (LocalId, Dest)>,
    /// The enrollment whose 1:1 group is being created.
    enroll_create: Option<([u8; 16], Npub)>,
    /// When the next enrollment timer is due.
    enroll_wake: Option<u64>,
    /// My request box and my searches (patch D10).
    boxes: request_box::Boxes,
    events: Vec<Told>,
    /// The conversations that are only read (Phase 5 patch 2b).
    former: BTreeSet<Vec<u8>>,
    /// Commits this device applied that lost to another branch, for the
    /// engine's decision on their intents (handled in `pump`).
    superseded_due: Vec<MessageId>,
    /// A lost invite waits for fresh KeyPackages.
    reinvite_due: bool,
    /// Groups whose selected branch changed: own rows to check.
    branch_changed: BTreeSet<Vec<u8>>,
    /// Peers our own transport policy refuses (ADR-021 item 8): learned from
    /// `MessageStatus` 5 or told by [`Node::set_access`]. Not persisted: after
    /// a restart the first refused send teaches it again.
    refused: BTreeSet<Npub>,
    /// Groups whose own Welcomes' commits may have changed branch (ADR-021
    /// item 9).
    offers_due: BTreeSet<Vec<u8>>,
    /// Open `OFFER_STATE` queries by Welcome transport id.
    offer_queries: BTreeMap<[u8; 32], OfferQuery>,
    /// Groups whose copy turned `Unrecoverable` since the last pump.
    forked_due: BTreeSet<Vec<u8>>,
    /// Recovery of halted copies, by group (ADR-021 item 10).
    asks: BTreeMap<Vec<u8>, recovery::Ask>,
    /// Recoveries this node coordinates, by (group, request).
    serves: BTreeMap<(Vec<u8>, [u8; 32]), recovery::Serve>,
    /// (group, member) → until when no recovery of it is staged again.
    recovery_cooldown: BTreeMap<(Vec<u8>, Npub), u64>,
    /// `HELLO`s owed and the resets they brought (patch D3).
    hello: hello::Hello,
    /// What became of messages (Phase 5 patch 1).
    deliveries: delivery::Deliveries,
    /// Own changes of groups (Phase 5 patch 2).
    changes: changes::Changes,
    /// Contacts to look at: whether they are to be told what was read (Phase
    /// 5 patch P5.5).
    reading: read::Reading,
    /// The keys of the stream plane (E-13).
    streams: streams::Streams,
    /// Contacts that speak another version (Phase 5 patch P5.5).
    protocols: protocol::Protocols,
    /// Comparing groups with other members (Phase 5 patch P5.4).
    syncs: sync::Syncs,
    /// Frames the engine failed at, and how often.
    untaken: BTreeMap<[u8; 16], u32>,
    /// For a test: the engine fails at the next so many frames.
    #[cfg(feature = "sim")]
    fail_ingest: u32,
    /// Groups whose engine has something left that it does not settle, and
    /// how often in a row it was asked.
    unsettled: BTreeMap<Vec<u8>, u32>,
    /// For a test: the engine never settles.
    #[cfg(feature = "sim")]
    never_settles: bool,
    /// Groups the user was told the engine has trouble with.
    troubled: BTreeSet<(Vec<u8>, &'static str)>,
    stats: BTreeMap<&'static str, u64>,
    last_maintain: u64,
    crash: Option<CrashPoint>,
    dead: bool,
    /// The databases and the lock of the profile (Phase 5 patch P5.5): the
    /// last field, for the lock is let go when all else is closed.
    files: damage::Files,
}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Node")
            .field("npub", &hex::encode(self.npub))
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl Node {
    /// Opens a node (H4): both encrypted databases, hydrated groups, the
    /// engine's pending events projected, frozen fanouts and owed Welcomes
    /// resumed with all their fragments.
    ///
    /// Not on a damaged database ([`NodeError::Damaged`]), nor while another
    /// node has the profile (`profile_in_use`).
    pub fn open(opts: &NodeOptions, now: u64) -> Result<Node> {
        let files = damage::Files::take(opts)?;
        let mut db = Db::open(&opts.inim_db, &opts.root, now / 1000)?;
        db.keep_events(opts.event_row.clone());
        db.time_is(now);
        let mut host = Host::open_with(
            &opts.engine_db,
            &opts.root,
            &opts.nostr_secret,
            opts.clock.clone(),
            opts.monotonic.clone(),
        )?;
        host.wire_notes_attempts();
        let signer = SigningKey::from_slice(opts.nostr_secret.expose())
            .map_err(|_| NodeError::Refused("nostr_key"))?;
        let npub: Npub = signer.verifying_key().to_bytes().into();
        let me = host.id.clone();
        if me.as_slice() != npub {
            return Err(NodeError::Refused("engine_identity"));
        }
        let mut node = Node {
            host,
            db,
            me,
            npub,
            signer: Signer(signer),
            link: Link::default(),
            reasm: Reassembler::new(ReassemblyLimits::default()),
            done: BTreeMap::new(),
            fetches: BTreeMap::new(),
            ops: BTreeMap::new(),
            next_op: changes::MEMORY_OPS,
            wakes: BTreeMap::new(),
            by_dest: BTreeMap::new(),
            dest_of: BTreeMap::new(),
            out: Vec::new(),
            dests: BTreeMap::new(),
            open_dests: BTreeSet::new(),
            ring: BTreeSet::new(),
            in_app_inbox: false,
            roster_due: BTreeSet::new(),
            relay_candidates: Vec::new(),
            offers_answered: BTreeMap::new(),
            relayed: BTreeSet::new(),
            recent_events: BTreeMap::new(),
            unknown_events: BTreeMap::new(),
            rotation_retry: BTreeMap::new(),
            request_wait: BTreeMap::new(),
            lane1: 0,
            lane_of: BTreeMap::new(),
            lane_keys: opts.lane_keys.clamp(1, crate::LANE_KEYS),
            lane_idle_s: opts.lane_idle_s,
            lanes_check_at: 0,
            up: BTreeMap::new(),
            verified: BTreeMap::new(),
            elink: Link::d2_only(),
            ereasm: Reassembler::new(ReassemblyLimits::default()),
            pairs: BTreeMap::new(),
            enroll_create: None,
            enroll_wake: None,
            boxes: request_box::Boxes::new(),
            events: Vec::new(),
            former: BTreeSet::new(),
            superseded_due: Vec::new(),
            reinvite_due: false,
            branch_changed: BTreeSet::new(),
            refused: BTreeSet::new(),
            offers_due: BTreeSet::new(),
            offer_queries: BTreeMap::new(),
            forked_due: BTreeSet::new(),
            asks: BTreeMap::new(),
            serves: BTreeMap::new(),
            recovery_cooldown: BTreeMap::new(),
            hello: hello::Hello::default(),
            deliveries: delivery::Deliveries::default(),
            changes: changes::Changes::default(),
            reading: read::Reading::default(),
            streams: streams::Streams::new(opts.streams),
            protocols: protocol::Protocols::default(),
            syncs: sync::Syncs::default(),
            untaken: BTreeMap::new(),
            #[cfg(feature = "sim")]
            fail_ingest: 0,
            unsettled: BTreeMap::new(),
            #[cfg(feature = "sim")]
            never_settles: false,
            troubled: BTreeSet::new(),
            stats: BTreeMap::new(),
            last_maintain: now,
            crash: None,
            dead: false,
            files,
        };
        // ADR-025 decision 3: the local Destinations and their complete
        // desired state, before anything is sent.
        node.ensure_lane1(now)?;
        node.reload_dests()?;
        for (n, d) in node.db.peers()? {
            node.by_dest.insert(d, n);
            node.dest_of.insert(n, d);
        }
        for p in node.db.peer_lanes()? {
            node.lane_of.insert(p.npub, p.local_id);
        }
        let ids: Vec<LocalId> = node.dests.keys().copied().collect();
        for id in ids {
            if node.wants_open(id)? {
                node.emit_full(id)?;
                // a lane opened: its first E3 sends `HELLO`s (patch D3)
                node.hello_opened(id);
            }
        }
        node.former = node.former_groups()?;
        node.protocols_resume()?;
        node.check_branches(now)?;
        node.drain_events()?;
        node.project(now)?;
        node.delivery_resume(now)?;
        node.changes_resume(now)?;
        node.conversations_resume(now)?;
        node.read_resume()?;
        node.streams_resume()?;
        let mut w = Collect::default();
        node.host.resume(now, &mut w)?;
        node.dispatch(w, now)?;
        // nobody was heard yet: the first frame to each peer asks for all
        node.link.ask_first(now);
        for g in node.host.storage.list_groups()? {
            node.wakes.insert(g.as_slice().to_vec(), now);
        }
        for g in node.host.engine.unrecoverable_group_ids() {
            node.forked_due.insert(g.as_slice().to_vec());
        }
        node.tell_damaged_groups();
        node.withdraw_resume(now)?;
        node.pump(now)?;
        node.enroll_resume(now)?;
        node.link_resume(now)?;
        node.box_resume(now)?;
        node.revoke_resume(now)?;
        node.rotation_resume(now)?;
        node.card_resume(now)?;
        node.offers_resume(now)?;
        node.sync_resume(now)?;
        // an own change that lost just before, and an invitation that was
        // being made again: nothing else may wake this node for them
        node.reissue_superseded(now, true)?;
        node.pump(now)?;
        Ok(node)
    }

    // ------------------------------------------------------------ access

    pub fn npub(&self) -> Npub {
        self.npub
    }

    pub fn member_id(&self) -> MemberId {
        self.me.clone()
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut Host {
        &mut self.host
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub fn stats(&self) -> &BTreeMap<&'static str, u64> {
        &self.stats
    }

    /// Reads the numbers of the way to each contact while the node runs
    /// elsewhere: how long its answers take, what had to go again (Phase 5
    /// patch 3).
    pub fn ways_reader(&self) -> WaysReader {
        self.link.ways().clone()
    }

    pub fn stat(&self, name: &str) -> u64 {
        self.stats.get(name).copied().unwrap_or(0)
    }

    fn bump(&mut self, name: &'static str) {
        *self.stats.entry(name).or_default() += 1;
    }

    fn bump_wire(&mut self, e: &WireError) {
        let name = match e.category() {
            "cbor" => "wire_cbor",
            "protocol_mismatch" => "protocol_mismatch",
            "unknown_type" => "wire_unknown_type",
            "reserved_type" => "wire_reserved_type",
            "too_long" => "wire_too_long",
            "frame_too_large" => "frame_too_large",
            "fragment" => "wire_fragment",
            _ => "wire_shape",
        };
        self.bump(name);
    }

    /// What the transport must do (ADR-025 A1 … A7), in order.
    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.out)
    }

    /// What happened since the last call, in order.
    pub fn take_events(&mut self) -> Vec<NodeEvent> {
        self.take_numbered_events()
            .into_iter()
            .map(|t| t.event)
            .collect()
    }

    /// As [`Self::take_events`], each with the number of its row in the table
    /// `events`, if it has one ([`NodeOptions::event_row`]). What a message
    /// became is written in one transaction with its event, everything else
    /// right after its state; so after a crash the table has every event of
    /// a message whose state is stored, once.
    pub fn take_numbered_events(&mut self) -> Vec<Told> {
        std::mem::take(&mut self.events)
    }

    /// Nothing outstanding: no frame waiting for an ACK, no fetch, no
    /// pending operation, no engine work scheduled. A message a member holds
    /// unopened until something else reaches it does not count.
    pub fn is_idle(&self) -> bool {
        self.link.is_idle()
            && self.elink.is_idle()
            && self.fetches.is_empty()
            && self.ops.is_empty()
            && self
                .wakes
                .keys()
                .all(|g| self.unsettled.get(g).is_some_and(|n| *n > PATIENT_POLLS))
            && self.out.is_empty()
            && self.offer_queries.is_empty()
            && !self.recovery_busy()
            && self.hello.idle()
            && self.boxes.idle()
            && self.deliveries_idle()
            && !self.lost_waits()
            && !self.syncs.at_door()
    }

    /// When the node next needs [`Self::on_tick`] (absolute ms).
    pub fn next_wake(&self) -> Option<u64> {
        if self.dead {
            return None;
        }
        let mut wake = self.link.next_wake();
        let mut arm = |t: u64| wake = Some(wake.map_or(t, |w: u64| w.min(t)));
        if let Some(t) = self.elink.next_wake() {
            arm(t);
        }
        if let Some(t) = self.enroll_wake {
            arm(t);
        }
        for t in self.wakes.values() {
            arm(*t);
        }
        for q in self.offer_queries.values() {
            arm(q.deadline);
        }
        if let Some(t) = self.recovery_wake() {
            arm(t);
        }
        if let Some(t) = self.lanes_wake() {
            arm(t);
        }
        if let Some(t) = self.hello.wake() {
            arm(t);
        }
        if let Some(t) = self.boxes.wake() {
            arm(t);
        }
        if let Some(t) = self.changes.wake() {
            arm(t);
        }
        if let Some(t) = self.deliveries.wake() {
            arm(t);
        }
        if let Some(t) = self.syncs.wake() {
            arm(t);
        }
        if let Some(t) = self.streams.wake() {
            arm(t);
        }
        if self.link.has_frames()
            || !self.elink.is_idle()
            || self.reasm.in_progress() > 0
            || self.ereasm.in_progress() > 0
            || !self.deliveries_idle()
        {
            arm(self.last_maintain + 60_000);
        }
        wake
    }

    fn alive(&self) -> Result<()> {
        if let Some(e) = self.files.damaged() {
            Err(e)
        } else if self.dead {
            Err(NodeError::Refused("node_crashed"))
        } else {
            Ok(())
        }
    }

    /// The node is asked to do something at `now`.
    fn begin(&self, now: u64) -> Result<()> {
        self.alive()?;
        self.db.time_is(now);
        Ok(())
    }

    /// Tells the application, and keeps the event: its state is stored just
    /// before. (Those of messages are written with it, in one transaction:
    /// `Db::note`.)
    fn tell(&mut self, event: NodeEvent) {
        let seq = self.db.note(&event).unwrap_or_else(|_| {
            self.bump("event_not_kept");
            None
        });
        self.events.push(Told { seq, event });
    }

    /// Arms a crash point (feature `sim`): the next time the node reaches it,
    /// the call returns [`NodeError::Crashed`] and the node must be dropped.
    #[cfg(feature = "sim")]
    pub fn arm_crash(&mut self, point: CrashPoint) {
        self.crash = Some(point);
    }

    fn hit(&mut self, point: CrashPoint) -> Result<()> {
        if self.crash == Some(point) {
            self.crash = None;
            self.dead = true;
            return Err(NodeError::Crashed(point));
        }
        Ok(())
    }

    // ------------------------------------------------------------- peers

    /// Authorizes a peer (Phase 4: Enrollment). Frames from any other
    /// Destination are dropped before parsing.
    pub fn add_peer(&mut self, npub: Npub, dest: Dest, now: u64) -> Result<()> {
        self.begin(now)?;
        self.db.add_peer(&npub, &dest, now / 1000)?;
        let new = match self.dest_of.insert(npub, dest) {
            Some(old) => {
                self.by_dest.remove(&old);
                false
            }
            None => true,
        };
        self.by_dest.insert(dest, npub);
        if new {
            // What waited for this peer's Destination goes out now.
            let mut w = Collect::default();
            self.host.resume_to(Some(&member(&npub)), now, &mut w)?;
            self.dispatch(w, now)?;
            self.pump(now)?;
        }
        Ok(())
    }

    /// A contact made by enrollment is placed in `lane`: frames from its
    /// Destination are taken there, sends to it leave from there, and what
    /// waited for it goes out.
    fn peer_placed(&mut self, npub: Npub, dest: Dest, lane: LocalId, now: u64) -> Result<()> {
        if let Some(old) = self.dest_of.insert(npub, dest) {
            self.by_dest.remove(&old);
        }
        self.by_dest.insert(dest, npub);
        self.lane_of.insert(npub, lane);
        let mut w = Collect::default();
        self.host.resume_to(Some(&member(&npub)), now, &mut w)?;
        self.dispatch(w, now)?;
        if self.refused.contains(&npub) {
            // A revoked contact enrolled again is allowed again (§7.9 B,
            // ADR-021 item 8).
            self.set_access(npub, true, now)?;
        }
        Ok(())
    }

    /// The transport reports that our own router refused a datagram from
    /// `id` to `to` (ADR-025 E2: the allowlist of `id` does not hold `to`'s
    /// key, fork patch 0021). Final for application messages; commits and
    /// Welcomes wait (ADR-021 item 8).
    pub fn on_send_refused(&mut self, id: LocalId, to: Dest, now: u64) -> Result<()> {
        self.begin(now)?;
        let _ = id;
        let Some(peer) = self.by_dest.get(&to).copied() else {
            return Ok(());
        };
        self.refuse_peer(peer, now)?;
        self.pump(now)
    }

    /// The core changed its own allowlist for `peer` (Phase 4:
    /// `revoke_client`, `authorize`; ADR-021 item 8).
    ///
    /// Revoked: as [`Self::on_send_refused`] — nothing more goes out to
    /// `peer`; application messages owed to it end (also those sent before
    /// and not yet acknowledged); commits and Welcomes owed to it wait,
    /// unsent and without spending attempts, and `sync_window` still ends
    /// them. **Warning for the user:** a revoked contact who shares a group
    /// has what is said there, by us too, from its other members (ADR-021
    /// item 14): revoking takes nobody out of a group. Where nobody else
    /// reaches it, it stops at our first change in that group: it cannot
    /// apply anyone's later commits until ours reaches it.
    ///
    /// Allowed again: what waited for `peer` goes out now, in send order (the
    /// commits' frozen bytes, then owed Welcomes); ended application
    /// messages stay ended.
    pub fn set_access(&mut self, peer: Npub, allowed: bool, now: u64) -> Result<()> {
        self.begin(now)?;
        if !allowed {
            self.refuse_peer(peer, now)?;
            return self.pump(now);
        }
        if !self.refused.remove(&peer) {
            return Ok(());
        }
        self.bump("access_allowed");
        let mut fanouts = self.host.engine.outbound_fanouts()?;
        fanouts.sort_by(|a, b| {
            a.created_at_ms()
                .cmp(&b.created_at_ms())
                .then_with(|| a.message_id().as_slice().cmp(b.message_id().as_slice()))
        });
        let to = member(&peer);
        let mut w = Collect::default();
        for mut f in fanouts {
            self.host.transmit_to(&mut f, &to, now, &mut w)?;
        }
        self.host.deliver_owed_welcomes(&mut w)?;
        self.dispatch(w, now)?;
        self.pump(now)
    }

    /// The frames on their way to `peer` go no further.
    fn drop_frames_to(&mut self, peer: &Npub) {
        for (frame, what) in self.link.frames_to(peer) {
            self.link.remove(peer, &frame);
            if let What::KpFetch = what
                && let Some(f) = self.fetches.remove(&frame)
            {
                self.fetch_lost(&f, "access_revoked");
            }
        }
    }

    /// Stops every send to `peer` (ADR-021 item 8).
    fn refuse_peer(&mut self, peer: Npub, now: u64) -> Result<()> {
        if !self.refused.insert(peer) {
            return Ok(());
        }
        self.bump("access_refused");
        self.drop_frames_to(&peer);
        self.link.ways().forget(&peer);
        // Every frozen fanout, not only frames in flight: a target that is
        // not in the link (no Destination yet) must not go out later.
        let to = endpoint_for(&member(&peer));
        for f in self.host.engine.outbound_fanouts()? {
            let owed = f
                .target_index_of(&to)
                .is_some_and(|i| f.outstanding_target_indexes().contains(&i));
            if owed {
                let group = f
                    .group_id()
                    .map(|g| g.as_slice().to_vec())
                    .unwrap_or_default();
                self.refuse_group_target(&peer, f.message_id(), &group, "access_revoked", now)?;
            }
        }
        Ok(())
    }

    /// The group message `id` does not go to `peer`, for `reason`.
    fn refuse_group_target(
        &mut self,
        peer: &Npub,
        id: &MessageId,
        group: &[u8],
        reason: &'static str,
        now: u64,
    ) -> Result<()> {
        match self.host.refuse_target(id, &member(peer))? {
            Refusal::Paused => self.bump("paused_refused"),
            Refusal::Closed { reached_none } => {
                self.bump("closed_refused");
                if let Some(app) = self
                    .db
                    .own_event(id.as_slice())?
                    .and_then(|e| e.app_event_id)
                {
                    let none = reached_none.then(|| NodeEvent::NotDelivered {
                        group: group.to_vec(),
                        app_event_id: app.clone(),
                        message_id: id.as_slice().to_vec(),
                        reason,
                    });
                    self.failed_and(group, &app, peer, reason, none, now)?;
                }
            }
            Refusal::Unknown => {}
        }
        Ok(())
    }

    /// Whether our policy refuses every other member of the group (an empty
    /// roster or no other member: no).
    fn every_other_member_refused(&self, gid: &GroupId) -> Result<bool> {
        if self.refused.is_empty() {
            return Ok(false);
        }
        let Some(roster) = self.host.storage.committed_roster(gid)? else {
            return Ok(false);
        };
        let mut others = roster
            .members
            .ids()
            .iter()
            .filter(|m| **m != self.me)
            .peekable();
        if others.peek().is_none() {
            return Ok(false);
        }
        Ok(others.all(|m| npub_of(m).is_some_and(|p| self.refused.contains(&p))))
    }

    // ------------------------------------------------------------ sending

    /// The last check before the transport: no datagram above the frame
    /// size of record leaves the node (E-10; G0).
    fn emit(&mut self, peer: &Npub, kind: DatagramKind, bytes: Vec<u8>) -> bool {
        if bytes.len() > FRAME_SIZE {
            self.bump("oversize_refused");
            return false;
        }
        let Some(to) = self.dest_of.get(peer).copied() else {
            self.bump("no_destination");
            return false;
        };
        let id = self.lane_of.get(peer).copied().unwrap_or(self.lane1);
        self.out.push(Action::Send {
            id,
            to,
            kind: wire_kind(kind),
            bytes,
        });
        true
    }

    /// Hands a raw unit to the send path's last check (B2).
    #[cfg(feature = "sim")]
    pub fn emit_raw_for_test(&mut self, peer: &Npub, bytes: Vec<u8>) -> bool {
        self.emit(peer, DatagramKind::D3, bytes)
    }

    /// A control frame (`ACK`, `KP_RESP`) to `peer`: through the frame
    /// layer's control queue, before the peer's frame units and, to a cold
    /// peer, under the same gap (patch D3).
    fn send_control(&mut self, peer: &Npub, t: FrameType, body: Vec<u8>) {
        match Frame::new(t, random16(), body).encode() {
            Ok(bytes) => self.link.push_control(*peer, DatagramKind::D3, bytes),
            Err(e) => self.bump_wire(&e),
        }
    }

    /// `entry` is the answer to a frame of `peer`: it goes with the next
    /// `ACK` ([`Self::send_answers`]).
    fn send_ack(&mut self, peer: &Npub, entry: AckEntry, diag: Diag) {
        self.link.answer(*peer, entry, diag);
    }

    /// The `ACK`s that are due (Phase 5 patch 3).
    fn send_answers(&mut self, now: u64) {
        for (peer, entries, diag) in self.link.take_answers(now) {
            match (AckBody { entries, diag }).encode() {
                Ok(body) => self.send_control(&peer, FrameType::Ack, body),
                Err(e) => self.bump_wire(&e),
            }
        }
    }

    fn pump(&mut self, now: u64) -> Result<()> {
        self.look_at_files(now)?;
        self.record_frozen(now)?;
        // what the engine makes again of my changes that lost comes before
        // the messages written after them
        if !self.superseded_due.is_empty() || self.reinvite_due {
            self.reissue_superseded(now, false)?;
        }
        self.changes_pump(now)?;
        self.read_pump(now)?;
        self.streams_pump(now)?;
        self.delivery_pump(now)?;
        self.supply_wanted()?;
        self.record_sent_welcomes(now)?;
        self.start_due_recoveries(now)?;
        for g in std::mem::take(&mut self.branch_changed) {
            self.reconcile_own(&g, now)?;
            self.offers_due.insert(g);
        }
        for g in std::mem::take(&mut self.offers_due) {
            self.update_offers(&g, now)?;
        }
        for g in std::mem::take(&mut self.roster_due) {
            self.offer_scan(&g, now)?;
        }
        if !self.superseded_due.is_empty() || self.reinvite_due {
            self.reissue_superseded(now, false)?;
        }
        // a `HELLO` due goes first in its contact's queue (patch D3)
        self.send_hellos(now)?;
        self.shut_lanes();
        self.send_answers(now);
        let crash_between =
            self.crash == Some(CrashPoint::BetweenFragments) && self.link.fragmented_queued();
        let limit = if crash_between { 1 } else { usize::MAX };
        let mut units: Vec<Unit> = Vec::new();
        self.link.pump(now, limit, &mut units);
        let handed = !units.is_empty();
        for u in units {
            if let Some(id) = u.begins {
                // H1: noted before it leaves
                self.host
                    .note_attempt(&MessageId::new(id.to_vec()), &member(&u.peer), now)?;
                self.log_leaves(&id)?;
            }
            self.emit(&u.peer, u.kind, u.bytes);
        }
        if crash_between && handed {
            self.hit(CrashPoint::BetweenFragments)?;
        }
        self.pump_pairs(now);
        self.boxes.hand_out(now);
        Ok(())
    }

    /// Transport id → group of every owed Welcome.
    fn welcome_groups(&self) -> Result<BTreeMap<Vec<u8>, Vec<u8>>> {
        Ok(self
            .host
            .engine
            .outstanding_sent_welcomes()?
            .into_iter()
            .map(|(g, m)| (m.id.as_slice().to_vec(), g.as_slice().to_vec()))
            .collect())
    }

    /// Puts what the host sent into the frame layer as `EVENT` frames.
    fn dispatch(&mut self, w: Collect, now: u64) -> Result<()> {
        self.record_frozen(now)?;
        let mut welcomes: Option<BTreeMap<Vec<u8>, Vec<u8>>> = None;
        for (to, msg) in w.0 {
            let (Some(peer), Ok(id)) = (npub_of(&to), <[u8; 32]>::try_from(msg.id.as_slice()))
            else {
                self.bump("dispatch_bad_target");
                continue;
            };
            if !self.dest_of.contains_key(&peer) {
                // Not an authorized peer (yet): the engine keeps the target
                // outstanding; `add_peer` resumes it.
                self.bump("no_destination");
                continue;
            }
            if let TransportEnvelope::GroupMessage { transport_group_id } = &msg.envelope
                && self.is_former(transport_group_id)
            {
                let group = transport_group_id.clone();
                self.refuse_group_target(&peer, &msg.id, &group, conversation::CLOSED, now)?;
                continue;
            }
            if self.refused.contains(&peer) {
                // Our policy refuses it: an application message's target
                // ends, a commit or Welcome waits for `set_access`.
                match &msg.envelope {
                    TransportEnvelope::GroupMessage { transport_group_id } => {
                        let group = transport_group_id.clone();
                        self.refuse_group_target(&peer, &msg.id, &group, "access_revoked", now)?;
                    }
                    TransportEnvelope::Welcome { .. } => self.bump("paused_refused"),
                }
                continue;
            }
            let (body, what) = match &msg.envelope {
                TransportEnvelope::GroupMessage { transport_group_id } => (
                    EventBody {
                        kind: EventKind::Group {
                            g: transport_group_id.clone(),
                        },
                        m: msg.payload.clone(),
                    },
                    What::Group {
                        id,
                        group: transport_group_id.clone(),
                    },
                ),
                TransportEnvelope::Welcome { .. } => {
                    if welcomes.is_none() {
                        welcomes = Some(self.welcome_groups()?);
                    }
                    let group = welcomes
                        .as_ref()
                        .and_then(|m| m.get(&id.to_vec()).cloned())
                        .unwrap_or_default();
                    (
                        EventBody {
                            kind: EventKind::Welcome,
                            m: msg.payload.clone(),
                        },
                        What::Welcome { id, group },
                    )
                }
            };
            let encoded = match body.encode() {
                Ok(b) => b,
                Err(e) => {
                    self.bump_wire(&e);
                    continue;
                }
            };
            let order = match &what {
                What::Group { group, .. } if self.has_no_copy(group, &peer) => {
                    self.no_copy_there(&group.clone(), peer, &id, now)?;
                    continue;
                }
                What::Group { .. } => self.order_of(&id)?,
                What::Welcome { group, .. } => {
                    self.gets_copy(&group.clone(), &peer)?;
                    None
                }
                _ => None,
            };
            if let Err(e) = self.link.enqueue_in(
                peer,
                FrameType::Event,
                frame_id_of(&id),
                &encoded,
                what,
                order,
            ) {
                self.bump_wire(&e);
            }
        }
        Ok(())
    }

    /// Messages that waited for older ones leave: their bytes come from the
    /// engine's record.
    fn supply_wanted(&mut self) -> Result<()> {
        for (peer, frame, what) in self.link.take_wanted() {
            let msg = match &what {
                What::Group { id, .. } => self.host.frozen_message(&MessageId::new(id.to_vec()))?,
                _ => None,
            };
            let Some(msg) = msg else {
                // nobody is owed it any more
                self.link.remove(&peer, &frame);
                continue;
            };
            let TransportEnvelope::GroupMessage { transport_group_id } = msg.envelope else {
                continue;
            };
            let body = EventBody {
                kind: EventKind::Group {
                    g: transport_group_id,
                },
                m: msg.payload,
            };
            if let Err(e) = body
                .encode()
                .and_then(|b| self.link.supply(&peer, FrameType::Event, frame, &b))
            {
                self.bump_wire(&e);
                self.link.remove(&peer, &frame);
            }
        }
        Ok(())
    }

    fn wake(&mut self, group: &[u8], now: u64) {
        self.unsettled.remove(group);
        let t = self.wakes.entry(group.to_vec()).or_insert(now);
        *t = (*t).min(now);
    }

    // ---------------------------------------------------- user operations

    fn new_op_id(&mut self) -> OpId {
        self.next_op += 1;
        self.next_op
    }

    fn new_op(&mut self, kind: OpKind, members: &[Npub]) -> OpId {
        let op = self.new_op_id();
        self.ops.insert(
            op,
            Op {
                kind,
                members: members.to_vec(),
                kps: BTreeMap::new(),
            },
        );
        for m in members {
            self.start_fetch(op, *m, 1);
        }
        op
    }

    /// Creates a group with `members` (1:1 = one member): fetches a
    /// KeyPackage from each over `KP_FETCH`, then founds the group and
    /// sends the Welcomes. Completes with [`NodeEvent::GroupCreated`].
    ///
    /// It is founded when all of them have answered, or a minute after the
    /// first did ([`crate::GATHER_MS`]); the others are invited when they are
    /// heard ([`NodeEvent::Change`]). A restart in between changes nothing.
    pub fn create_group(
        &mut self,
        name: &str,
        members: &[Npub],
        admins: &[Npub],
        now: u64,
    ) -> Result<OpId> {
        self.create_group_with(name, members, Vec::new(), admins, now)
    }

    /// [`Self::create_group`] with KeyPackages already in hand for further
    /// members (Phase 4: the KeyPackage an `ENROLL_REQ` carries). Each is
    /// checked as a fetched one is, against the account it names. With
    /// nobody to ask the group is founded at once.
    pub fn create_group_with(
        &mut self,
        name: &str,
        members: &[Npub],
        key_packages: Vec<Vec<u8>>,
        admins: &[Npub],
        now: u64,
    ) -> Result<OpId> {
        self.begin(now)?;
        let extra = self.check_supplied(key_packages, now)?;
        if members.is_empty() {
            let op = self.new_op_id();
            self.found_at_once(op, name, extra, admins, now)?;
            self.pump(now)?;
            return Ok(op);
        }
        let who = self.change_members(members, &extra, admins);
        self.propose_members(None, Some(name), &who, now)
    }

    /// Those a change is about: `members`, to be asked for their
    /// KeyPackages, and the owners of `extra`.
    fn change_members(
        &self,
        members: &[Npub],
        extra: &[KeyPackage],
        admins: &[Npub],
    ) -> Vec<ChangeMember> {
        let mut who: Vec<ChangeMember> = members
            .iter()
            .map(|n| ChangeMember {
                npub: *n,
                admin: admins.contains(n),
                kp: None,
            })
            .collect();
        for kp in extra {
            if let Some(npub) = inim_mls::cgka_engine::key_package_member_id(kp)
                .ok()
                .and_then(|m| npub_of(&m))
            {
                who.retain(|m| m.npub != npub);
                who.push(ChangeMember {
                    npub,
                    admin: admins.contains(&npub),
                    kp: Some(kp.bytes.clone()),
                });
            }
        }
        who
    }

    fn found_group(
        &mut self,
        name: &str,
        members: Vec<KeyPackage>,
        admins: &[Npub],
    ) -> Result<(GroupId, Collect)> {
        let mut w = Collect::default();
        let req = CreateGroupRequest {
            name: name.to_owned(),
            description: String::new(),
            members,
            required_features: vec![],
            app_components: vec![],
            initial_admins: admins.iter().map(member).collect(),
        };
        let gid = self.host.create_group(req, &mut w)?;
        Ok((gid, w))
    }

    fn found_at_once(
        &mut self,
        op: OpId,
        name: &str,
        members: Vec<KeyPackage>,
        admins: &[Npub],
        now: u64,
    ) -> Result<()> {
        match self.found_group(name, members, admins) {
            Ok((gid, w)) => {
                self.dispatch(w, now)?;
                let g = gid.as_slice().to_vec();
                self.wake(&g, now);
                self.tell(NodeEvent::GroupCreated {
                    op,
                    group: g.clone(),
                });
                if let Some(k) = self.enroll_create.take() {
                    self.enroll_group_created(k, &g, now)?;
                }
            }
            Err(_) => {
                self.bump("create_refused");
                self.tell(NodeEvent::OpFailed {
                    op,
                    reason: "engine_refused",
                });
            }
        }
        self.drain_events()
    }

    /// Adds `members` to a group (KeyPackages first; one that is away is
    /// invited when it is heard). Completes with [`NodeEvent::Invited`].
    pub fn invite(&mut self, group: &[u8], members: &[Npub], now: u64) -> Result<OpId> {
        self.invite_with(group, members, Vec::new(), now)
    }

    /// [`Self::invite`] with KeyPackages already in hand for further members.
    pub fn invite_with(
        &mut self,
        group: &[u8],
        members: &[Npub],
        key_packages: Vec<Vec<u8>>,
        now: u64,
    ) -> Result<OpId> {
        self.begin(now)?;
        let extra = self.check_supplied(key_packages, now)?;
        let who = self.change_members(members, &extra, &[]);
        self.propose_members(Some(group), None, &who, now)
    }

    /// Checks KeyPackages supplied by the caller as a fetched one is
    /// checked, against the account each names.
    fn check_supplied(&self, key_packages: Vec<Vec<u8>>, now: u64) -> Result<Vec<KeyPackage>> {
        let mut out = Vec::new();
        for bytes in key_packages {
            let probe =
                KeyPackage::new(bytes.clone()).with_protocol_profile(ProtocolProfile::Current);
            let owner = inim_mls::cgka_engine::key_package_member_id(&probe)
                .ok()
                .and_then(|m| npub_of(&m))
                .ok_or(NodeError::Refused("kp_invalid"))?;
            out.push(
                self.validate_key_package(&owner, bytes, now)
                    .map_err(NodeError::Refused)?,
            );
        }
        Ok(out)
    }

    /// Fetches one KeyPackage from `peer` (K rows). Completes with
    /// [`NodeEvent::KeyPackage`].
    pub fn fetch_key_package(&mut self, peer: Npub, now: u64) -> Result<OpId> {
        self.begin(now)?;
        let op = self.new_op(OpKind::Fetch, &[peer]);
        self.pump(now)?;
        Ok(op)
    }

    /// Removes `members` from a group. A message sent after this returned is
    /// never encrypted for them, also when the change has to wait for its
    /// turn (Phase 5 patch 2).
    pub fn remove(&mut self, group: &[u8], members: &[Npub], now: u64) -> Result<OpId> {
        let who = self.change_members(members, &[], &[]);
        self.propose(group, ChangeKind::Remove, None, &who, now)
    }

    pub fn rename(&mut self, group: &[u8], name: &str, now: u64) -> Result<OpId> {
        self.propose(group, ChangeKind::Rename, Some(name), &[], now)
    }

    /// Sends a chat message (kind 9). `created_at` (seconds) is fixed by the
    /// caller when the user sends, so a re-send of the same logical message
    /// has the same app event id (returned) and is stored once.
    pub fn send_text(
        &mut self,
        group: &[u8],
        text: &str,
        created_at: u64,
        now: u64,
    ) -> Result<String> {
        self.begin(now)?;
        let event = MarmotAppEvent::new(
            hex::encode(self.npub),
            created_at,
            MARMOT_APP_EVENT_KIND_CHAT,
            vec![],
            text.to_owned(),
        );
        self.send_app_event(group, &event, now)?;
        Ok(event.id)
    }

    /// Sends any Marmot app event of this account (INIM's kind-30078
    /// payloads, later the agent API's kinds). The event's pubkey must be
    /// the own npub. Once this returns the message is stored and will go,
    /// now or when the engine can take it, after those before it; the very
    /// same event again changes nothing (Phase 5 patch 1). An answer
    /// ([`crate::reply_tags`]) names a chat message of this conversation that
    /// is here, else it is refused (`no_such_message`) and nothing is written.
    pub fn send_app_event(&mut self, group: &[u8], event: &MarmotAppEvent, now: u64) -> Result<()> {
        self.begin(now)?;
        if event.pubkey != hex::encode(self.npub) || event.validate_id().is_err() {
            return Err(NodeError::Refused("app_event_not_own"));
        }
        self.may_write(group)?;
        let payload = event
            .encode()
            .map_err(|_| NodeError::Refused("app_event_encode"))?;
        if payload.len() > MAX_APP_PAYLOAD {
            self.bump("frame_too_large");
            return Err(NodeError::Refused("frame_too_large"));
        }
        // (one that is written already stays, whatever became of the other)
        if let Some(id) = reply_to(event)
            && self.db.message(group, &event.id)?.is_none()
        {
            let named = self.db.message(group, id)?;
            if named.is_none_or(|(_, m)| m.kind != MARMOT_APP_EVENT_KIND_CHAT) {
                return Err(NodeError::Refused("no_such_message"));
            }
        }
        let own = MessageRow {
            message_id: None,
            group_id: group.to_vec(),
            app_event_id: event.id.clone(),
            author: self.npub,
            direction: Direction::Out,
            kind: event.kind,
            created_at: event.created_at,
            epoch: None,
            payload,
            state: MessageState::Sent,
        };
        self.submit(&own, now)?;
        self.drain_events()?;
        self.pump(now)
    }

    // ----------------------------------------------------------- profiles

    fn send_profile_to(&mut self, group: &[u8], now: u64) -> Result<()> {
        let Some((json, created_at)) = self.db.profile(&self.npub)? else {
            return Ok(());
        };
        let event = MarmotAppEvent::new(
            hex::encode(self.npub),
            created_at,
            INIM_APP_KIND,
            vec![vec!["d".into(), PROFILE_D_TAG.into()]],
            json,
        );
        match self.send_app_event(group, &event, now) {
            Err(NodeError::Crashed(p)) => Err(NodeError::Crashed(p)),
            Err(_) => {
                self.bump("profile_send_failed");
                Ok(())
            }
            Ok(()) => Ok(()),
        }
    }

    fn live_groups(&self) -> Result<Vec<Vec<u8>>> {
        let mut out = Vec::new();
        for g in self.host.storage.list_groups()? {
            if let Ok(a) = self.host.engine.group_authority(&g)
                && !matches!(
                    a.lifecycle,
                    GroupLifecycleState::Unrecoverable
                        | GroupLifecycleState::Disbanded
                        | GroupLifecycleState::Reinitialized
                )
                && self
                    .host
                    .engine
                    .members(&g)
                    .is_ok_and(|ms| ms.iter().any(|m| m.id == self.me))
            {
                out.push(g.as_slice().to_vec());
            }
        }
        Ok(out)
    }

    fn publish_profile(&mut self, now: u64) -> Result<()> {
        for g in self.live_groups()? {
            self.send_profile_to(&g, now)?;
        }
        Ok(())
    }

    /// Signs and stores the own profile (newer than the stored one) and
    /// sends it into every group.
    pub fn set_profile(&mut self, fields: &ProfileFields, now: u64) -> Result<()> {
        self.begin(now)?;
        let prev = self.db.profile(&self.npub)?.map_or(0, |(_, c)| c);
        let created_at = (now / 1000).max(prev + 1);
        let json = profile::sign(&self.signer.0, fields, created_at, &random32())
            .map_err(|r| NodeError::Refused(r.as_str()))?;
        self.db
            .put_profile(&self.npub, &json, created_at, now / 1000)?;
        self.publish_profile(now)
    }

    /// Imports a kind-0 event of the own npub, keeping its signature. One
    /// whose text holds a code point the text rule refuses (ADR-005 "Text
    /// fields") is cleaned and signed again with a fresh `created_at`, so
    /// that INIM receivers do not ignore it.
    pub fn import_profile(&mut self, event_json: &str, now: u64) -> Result<()> {
        self.begin(now)?;
        let (json, created_at) = match profile::verify(event_json, &self.npub) {
            Ok(p) => (p.event_json, p.created_at),
            Err(profile::ProfileRefusal::FieldText) => {
                let p = profile::verify_cleaned(event_json, &self.npub)
                    .map_err(|r| NodeError::Refused(r.as_str()))?;
                let prev = self.db.profile(&self.npub)?.map_or(0, |(_, c)| c);
                let created_at = (now / 1000).max(prev + 1).max(p.created_at + 1);
                let json = profile::sign(&self.signer.0, &p.fields, created_at, &random32())
                    .map_err(|r| NodeError::Refused(r.as_str()))?;
                self.bump("profile_reissued");
                (json, created_at)
            }
            Err(r) => return Err(NodeError::Refused(r.as_str())),
        };
        if !self
            .db
            .put_profile(&self.npub, &json, created_at, now / 1000)?
        {
            return Err(NodeError::Refused("profile_not_newer"));
        }
        self.publish_profile(now)
    }

    pub fn set_petname(&mut self, npub: &Npub, petname: &str, now: u64) -> Result<()> {
        self.db.set_petname(npub, petname, now / 1000)
    }

    /// The verified profile stored for `npub`.
    pub fn profile(&self, npub: &Npub) -> Result<Option<profile::Profile>> {
        Ok(match self.db.profile(npub)? {
            Some((json, _)) => profile::verify(&json, npub).ok(),
            None => None,
        })
    }

    /// How a contact is shown (p3-binding §8).
    pub fn label(&self, npub: &Npub) -> Result<ContactLabel> {
        let fingerprint = profile::fingerprint(npub);
        if let Some(p) = self.db.petname(npub)? {
            return Ok(ContactLabel {
                source: LabelSource::Petname,
                name: Some(p),
                fingerprint,
            });
        }
        let name = self
            .profile(npub)?
            .and_then(|p| p.fields.display_name.or(p.fields.name));
        Ok(ContactLabel {
            source: if name.is_some() {
                LabelSource::SelfDeclared
            } else {
                LabelSource::None
            },
            name,
            fingerprint,
        })
    }

    pub fn group_status(&self, group: &[u8]) -> Result<GroupStatus> {
        if let Some(s) = self.damaged_status(group) {
            return Ok(s);
        }
        let a = self
            .host
            .engine
            .group_authority(&GroupId::new(group.to_vec()))?;
        Ok(match a.lifecycle {
            GroupLifecycleState::Unrecoverable => GroupStatus::Forked,
            GroupLifecycleState::Recovering => GroupStatus::Recovering,
            _ => GroupStatus::Ok,
        })
    }

    // ---------------------------------------------------- KeyPackages

    fn start_fetch(&mut self, op: OpId, peer: Npub, tries: u32) {
        if self.refused.contains(&peer) {
            self.fetch_lost(&Fetch { op, peer, tries }, "access_revoked");
            return;
        }
        let req = random16();
        self.fetches.insert(req, Fetch { op, peer, tries });
        let body = inim_wire::body::empty_body();
        if let Err(e) = self
            .link
            .enqueue(peer, FrameType::KpFetch, req, &body, What::KpFetch)
        {
            self.bump_wire(&e);
        }
    }

    /// Nobody answers `f` any more.
    fn fetch_lost(&mut self, f: &Fetch, reason: &'static str) {
        if f.op >= changes::MEMORY_OPS {
            self.fail_op(f.op, reason);
        } else {
            self.member_lost(f.op, f.peer, reason);
        }
    }

    fn fail_op(&mut self, op: OpId, reason: &'static str) {
        if let Some(o) = self.ops.remove(&op) {
            let stale: Vec<[u8; 16]> = self
                .fetches
                .iter()
                .filter(|(_, f)| f.op == op)
                .map(|(k, _)| *k)
                .collect();
            for k in stale {
                if let Some(f) = self.fetches.remove(&k) {
                    self.link.remove(&f.peer, &k);
                }
            }
            if matches!(o.kind, OpKind::Reinvite { .. }) {
                // The engine's own schedule retries the lookup.
                self.bump("reinvite_lookup_failed");
                self.reinvite_due = true;
                return;
            }
            self.tell(NodeEvent::OpFailed { op, reason });
        }
    }

    /// Responder (p3-binding §5): a fresh KeyPackage per peer, idempotent by
    /// request id, at most two unused per peer, given out in turn.
    fn on_kp_fetch(&mut self, peer: Npub, req: [u8; 16], body: &[u8], now: u64) -> Result<()> {
        if let Err(e) = inim_wire::body::decode_empty(body) {
            self.bump_wire(&e);
            return Ok(());
        }
        let kp = match self.db.kp_for_request(&peer, &req)? {
            Some(kp) => kp,
            None => {
                let unconsumed = self.db.kp_unconsumed(&peer)?;
                if unconsumed.len() >= MAX_UNCONSUMED_KP_PER_PEER {
                    self.bump("kp_reissued");
                    self.db.insert_kp(&peer, &req, &unconsumed[0], now / 1000)?;
                    unconsumed[0].kp.clone()
                } else {
                    match self.host.engine.fresh_key_package() {
                        Ok(kp) => {
                            let not_after = key_package_metadata(&kp).map_or(0, |m| m.not_after);
                            let issued = IssuedKp {
                                kp_ref: Sha256::digest(&kp.bytes).into(),
                                kp: kp.bytes.clone(),
                                not_after,
                            };
                            self.db.insert_kp(&peer, &req, &issued, now / 1000)?;
                            self.bump("kp_issued");
                            issued.kp
                        }
                        Err(_) => {
                            self.send_kp_resp(&peer, req, KpResult::Error("kp_unavailable".into()));
                            return Ok(());
                        }
                    }
                }
            }
        };
        self.send_kp_resp(&peer, req, KpResult::KeyPackage(kp));
        Ok(())
    }

    fn send_kp_resp(&mut self, peer: &Npub, q: [u8; 16], result: KpResult) {
        match (KpResp { q, result }).encode() {
            Ok(body) => self.send_control(peer, FrameType::KpResp, body),
            Err(e) => self.bump_wire(&e),
        }
    }

    /// Requester-side checks of a KeyPackage before it is used (K1, K3,
    /// X4); the engine re-validates everything when it is used.
    pub fn validate_key_package(
        &self,
        peer: &Npub,
        bytes: Vec<u8>,
        now: u64,
    ) -> std::result::Result<KeyPackage, &'static str> {
        let kp = KeyPackage::new(bytes).with_protocol_profile(ProtocolProfile::Current);
        let meta = key_package_metadata(&kp).map_err(|_| "kp_invalid")?;
        if meta.credential_identity_hex != hex::encode(peer) {
            return Err("kp_invalid");
        }
        if meta.protocol_profile != ProtocolProfile::Current {
            return Err("kp_invalid");
        }
        if meta.app_components.contains(&NOSTR_ROUTING_COMPONENT_ID) {
            return Err("relay_list_not_inim");
        }
        let secs = now / 1000;
        if secs < meta.not_before || secs >= meta.not_after {
            return Err("kp_expired");
        }
        match self
            .host
            .engine
            .key_package_advertises_current_capabilities(&kp)
        {
            Ok(true) => Ok(kp),
            _ => Err("kp_invalid"),
        }
    }

    fn on_kp_resp(&mut self, peer: Npub, body: &[u8], now: u64) -> Result<()> {
        let r = match KpResp::decode(body) {
            Ok(r) => r,
            Err(e) => {
                self.bump_wire(&e);
                return Ok(());
            }
        };
        let Some(f) = self.fetches.get(&r.q).cloned() else {
            self.bump("kp_resp_unexpected");
            return Ok(());
        };
        if f.peer != peer {
            self.bump("kp_resp_wrong_peer");
            return Ok(());
        }
        self.fetches.remove(&r.q);
        self.link.remove(&peer, &r.q);
        match r.result {
            KpResult::KeyPackage(bytes) => match self.validate_key_package(&peer, bytes, now) {
                Ok(kp) => self.kp_arrived(f.op, peer, kp, now)?,
                Err(why) => {
                    self.bump(why);
                    self.fetch_again(&f, why);
                }
            },
            KpResult::Error(_) if f.op >= changes::MEMORY_OPS => {
                self.fail_op(f.op, "kp_unavailable");
            }
            // it has none just now: it is asked again in a minute
            KpResult::Error(_) => self.bump("kp_unavailable"),
        }
        Ok(())
    }

    fn kp_arrived(&mut self, op: OpId, peer: Npub, kp: KeyPackage, now: u64) -> Result<()> {
        if op < changes::MEMORY_OPS {
            return self.member_ready(op, peer, &kp, now);
        }
        let Some(o) = self.ops.get_mut(&op) else {
            return Ok(());
        };
        if matches!(o.kind, OpKind::Fetch) {
            self.ops.remove(&op);
            self.tell(NodeEvent::KeyPackage {
                op,
                peer,
                key_package: kp.bytes,
            });
            return Ok(());
        }
        o.kps.insert(peer, kp);
        self.execute_if_ready(op, now)
    }

    /// Runs an operation once every KeyPackage it waits for arrived.
    fn execute_if_ready(&mut self, op: OpId, now: u64) -> Result<()> {
        match self.ops.get(&op) {
            Some(o) if o.kps.len() >= o.members.len() => {}
            _ => return Ok(()),
        }
        let Some(o) = self.ops.remove(&op) else {
            return Ok(());
        };
        let kps: Vec<KeyPackage> = o
            .members
            .iter()
            .filter_map(|m| o.kps.get(m).cloned())
            .collect();
        match o.kind {
            OpKind::Reinvite { group, commit } => {
                match self
                    .host
                    .engine
                    .reissue_invite_with_key_packages(&commit, kps)
                {
                    Ok(Some(report)) => self.on_superseded(report, now)?,
                    Ok(None) => {}
                    Err(_) => self.bump("reinvite_refused"),
                }
                self.reinvite_due = true;
                self.wake(&group, now);
            }
            OpKind::Fetch => {}
        }
        self.drain_events()?;
        Ok(())
    }

    /// After a join: the issued KeyPackage the Welcome was made from (its
    /// KeyPackageRef appears in the Welcome's group secrets) is consumed.
    /// The engine's KeyPackages are last-resort ones, which OpenMLS keeps
    /// after a join, so INIM deletes the private material itself: each one
    /// was issued to one peer for one use (p3-binding §5).
    fn consume_used_kp(&mut self, welcome: &[u8], now: u64) -> Result<()> {
        for (k, kp) in self.kps_of_welcome(welcome)? {
            if self.host.engine.delete_key_package(&kp).is_err() {
                self.bump("kp_delete_failed");
            }
            self.db.kp_mark_consumed(&k.kp_ref, now / 1000)?;
            self.bump("kp_consumed");
        }
        Ok(())
    }

    /// A Welcome this device did not join by, an offer to join anew or one of
    /// no use: whoever made it asks for another KeyPackage if it invites
    /// again, and the engine there takes none twice (Phase 5 patch 2: before,
    /// it got the same one until it gave up).
    fn spend_kp(&mut self, welcome: &[u8], now: u64) -> Result<()> {
        for (k, _) in self.kps_of_welcome(welcome)? {
            if self.db.kp_mark_offered(&k.kp_ref, now / 1000)? {
                self.bump("kp_spent");
            }
        }
        Ok(())
    }

    /// The issued KeyPackages, not consumed yet, that `welcome` names.
    fn kps_of_welcome(&self, welcome: &[u8]) -> Result<Vec<(IssuedKp, KeyPackage)>> {
        let mut out = Vec::new();
        for k in self.db.kp_unconsumed_all()? {
            let kp = KeyPackage::new(k.kp.clone()).with_protocol_profile(ProtocolProfile::Current);
            let Some(kref) = key_package_metadata(&kp)
                .ok()
                .and_then(|m| hex::decode(m.key_package_ref_hex).ok())
            else {
                continue;
            };
            if !kref.is_empty() && welcome.windows(kref.len()).any(|w| w == kref.as_slice()) {
                out.push((k, kp));
            }
        }
        Ok(out)
    }

    // ------------------------------------------------------------ inbound

    /// One datagram from the transport (ADR-025 E1): it arrived at the
    /// local Destination `id` from the router-proven sender `from`. A
    /// contact's frames are taken only at the lane it is placed in
    /// (ADR-023); at the enrollment Destination only `ENROLL_REQ` and the
    /// `ACK`s of its own responses; from any other sender nothing.
    pub fn on_datagram(&mut self, id: LocalId, from: Dest, bytes: &[u8], now: u64) -> Result<()> {
        self.begin(now)?;
        match self.role_of(id) {
            Some(inim_transport_api::Role::Lane { .. }) => {}
            Some(inim_transport_api::Role::Enrollment | inim_transport_api::Role::Link { .. }) => {
                self.on_enroll_datagram(id, from, bytes, now, true)?;
                return self.pump(now);
            }
            _ => {
                self.bump("dropped_unknown_local");
                return Ok(());
            }
        }
        let Some(peer) = self.by_dest.get(&from).copied() else {
            if self.is_counterpart(id, &from)? {
                self.on_enroll_datagram(id, from, bytes, now, false)?;
                return self.pump(now);
            }
            // A contact's new Destination (patch C2): only an EVENT, until a
            // card.update binds it, and only at a lane the router admits by
            // its contacts' static keys (F-4); at any other lane nothing.
            if self.lane_of.values().any(|l| *l == id) {
                self.on_unknown_sender(id, from, bytes, now)?;
                return self.pump(now);
            }
            self.bump("dropped_not_peer");
            return Ok(());
        };
        if self.lane_of.get(&peer).copied().unwrap_or(self.lane1) != id {
            self.bump("dropped_wrong_lane");
            return Ok(());
        }
        self.link.heard(&peer, now);
        self.sync_heard(&peer, now);
        self.stream_heard(&peer, self.hello.quiet.contains(&peer), now);
        // its router reaches our lane: no `HELLO` needed (patch D3)
        self.hello_peer_heard(&peer);
        let frame = match Frame::decode(bytes) {
            Ok(f) => f,
            Err(e) => {
                self.bump_wire(&e);
                if let WireError::ProtocolMismatch(v) = e {
                    self.frame_of_another_version(peer, v, now);
                    return self.pump(now);
                }
                return Ok(());
            }
        };
        if frame.t != FrameType::Hello {
            // (a `HELLO` says itself what its sender speaks)
            self.understood(&peer, protocol::Of::Frames);
        }
        if frame.frag.is_some() {
            if let Some(d) = self.done.get(&(peer, frame.id)) {
                let (level, diag) = (d.level, d.diag);
                self.bump("late_fragment");
                self.send_ack(&peer, delivery::ack_of(frame.id, level), diag);
                return self.pump(now);
            }
            if frame.t == FrameType::Event && self.held_again(peer, frame.id, now)? {
                return self.pump(now);
            }
            match self.reasm.insert(&peer, &frame, now) {
                Insert::Partial(have) => {
                    let e = AckEntry {
                        id: frame.id,
                        level: AckLevel::Received,
                        frags: Some(have),
                    };
                    self.send_ack(&peer, e, None);
                }
                Insert::Complete(body) => self.handle_frame(peer, frame.t, frame.id, &body, now)?,
                Insert::Refused(_) => self.bump("reassembly_refused"),
            }
        } else {
            self.handle_frame(peer, frame.t, frame.id, &frame.body, now)?;
        }
        self.pump(now)
    }

    fn handle_frame(
        &mut self,
        peer: Npub,
        t: FrameType,
        id: [u8; 16],
        body: &[u8],
        now: u64,
    ) -> Result<()> {
        match t {
            FrameType::Event => self.on_event(peer, id, body, now),
            FrameType::Ack => self.on_ack_frame(peer, body, now),
            FrameType::KpFetch => self.on_kp_fetch(peer, id, body, now),
            FrameType::KpResp => self.on_kp_resp(peer, body, now),
            FrameType::OfferState => self.on_offer_state(peer, id, body, now),
            FrameType::Recovery => self.on_recovery(peer, id, body, now),
            FrameType::SyncReq => self.on_sync_req(peer, id, body, now),
            FrameType::SyncResp => self.on_sync_resp(peer, body, now),
            FrameType::Ping => {
                let e = AckEntry {
                    id,
                    level: AckLevel::Received,
                    frags: None,
                };
                self.send_ack(&peer, e, None);
                Ok(())
            }
            FrameType::Hello => self.on_hello(peer, id, body, now),
            _ => {
                self.bump("unsupported_type");
                Ok(())
            }
        }
    }

    fn diag(&self, group: &[u8]) -> Option<(u64, [u8; 8])> {
        let gid = GroupId::new(group.to_vec());
        let epoch = self.host.engine.epoch(&gid).ok()?.0;
        let x = self.host.exporter(&gid).ok()?;
        Some((epoch, inim_mls::state_name(&x)))
    }

    /// H3 for one `EVENT`: recompute the transport id, hand the MLS bytes
    /// to the engine, project, then ACK DELIVERED.
    fn on_event(&mut self, peer: Npub, id: [u8; 16], body: &[u8], now: u64) -> Result<()> {
        let ev = match EventBody::decode(body) {
            Ok(e) => e,
            Err(e) => {
                self.bump_wire(&e);
                return Ok(());
            }
        };
        if let Some(d) = self.done.get(&(peer, id)) {
            let (level, diag) = (d.level, d.diag);
            self.bump("duplicate_event");
            self.send_ack(&peer, delivery::ack_of(id, level), diag);
            return Ok(());
        }
        if self.held_again(peer, id, now)? {
            return Ok(());
        }
        let (tid, envelope) = match &ev.kind {
            EventKind::Group { g } => (
                group_message_id(&ev.m),
                TransportEnvelope::GroupMessage {
                    transport_group_id: g.clone(),
                },
            ),
            EventKind::Welcome => (
                welcome_id(&self.npub, &ev.m),
                TransportEnvelope::Welcome {
                    recipient: self.me.clone(),
                },
            ),
        };
        if frame_id_of(&tid) != id {
            self.bump("id_mismatch");
            return Ok(());
        }
        let msg = TransportMessage {
            id: MessageId::new(tid.to_vec()),
            payload: ev.m.clone(),
            timestamp: Timestamp(0),
            causal_deps: vec![],
            source: TransportSource(inim_mls::SOURCE.into()),
            envelope,
        };
        if let EventKind::Group { .. } = &ev.kind {
            self.remember_event(tid, id, body, Some(peer), now);
        }
        #[cfg(feature = "sim")]
        if self.fail_ingest > 0 {
            self.fail_ingest -= 1;
            self.bump("ingest_error");
            let e = inim_mls::host::HostError::Contract("a test".into());
            return self.not_taken(peer, id, &tid, &ev, &e, now);
        }
        // (whether others may need it: by who is in the group before it)
        let keep = match &ev.kind {
            EventKind::Group { g } => self.keeps_log(g),
            EventKind::Welcome => false,
        };
        let received = match self.host.receive(msg) {
            Ok(r) => r,
            Err(e) => {
                self.bump("ingest_error");
                self.engine_failed(&e);
                return self.not_taken(peer, id, &tid, &ev, &e, now);
            }
        };
        self.untaken.remove(&id);
        self.bump(ingest_name(&received));
        self.hit(CrashPoint::AfterIngestBeforeStored)?;
        self.drain_events()?;
        self.project(now)?;
        if let inim_mls::host::Received::Joined(gid) = &received
            && self.asks.contains_key(gid.as_slice())
        {
            self.recovered(gid.as_slice());
        }
        if let inim_mls::host::Received::RejoinOffered(gid) = &received {
            self.spend_kp(&ev.m, now)?;
            let welcome_id = tid.to_vec();
            if let Some(offer) = self
                .rejoin_offers(gid.as_slice())?
                .into_iter()
                .find(|o| o.welcome_id == welcome_id)
            {
                self.tell(NodeEvent::RejoinOffered {
                    group: gid.as_slice().to_vec(),
                    welcome_id,
                    welcomer: offer.welcomer,
                    epoch: offer.epoch,
                });
            }
        }
        let group = match (&ev.kind, &received) {
            (EventKind::Group { g }, _) => Some(g.clone()),
            (EventKind::Welcome, inim_mls::host::Received::Joined(gid)) => {
                Some(gid.as_slice().to_vec())
            }
            _ => None,
        };
        if let Some(g) = &group {
            self.wake(g, now);
            self.look_at_held(g);
            self.look_at_outbox(g);
        }
        if matches!(ev.kind, EventKind::Welcome)
            && matches!(
                received,
                inim_mls::host::Received::Joined(_) | inim_mls::host::Received::DuplicateWelcome
            )
        {
            self.consume_used_kp(&ev.m, now)?;
        }
        if !received.ackable() {
            self.bump("not_ackable");
            self.not_yet(&peer, id);
            return Ok(());
        }
        if before_join(&received) {
            // The Welcome for this group is still on its way (reordering):
            // not taken, so the sender retries until the join has happened.
            self.bump("before_join");
            self.not_yet(&peer, id);
            return Ok(());
        }
        self.hit(CrashPoint::AfterIngestBeforeAck)?;
        match &ev.kind {
            EventKind::Group { g } => {
                let log = keep.then_some(&ev.m[..]);
                self.answer(peer, id, tid, g, log, &received, now)?;
                self.sync_got(g, &id, now);
            }
            EventKind::Welcome => {
                self.remember_done(peer, id, AckLevel::Delivered, None, now);
                self.bump("delivered");
                self.send_ack(&peer, delivered(id), None);
            }
        }
        Ok(())
    }

    /// Tells `peer` that this device is here and has nothing of its frame yet
    /// (RECEIVED, with no fragment): it tries again, and sends the others,
    /// which it would keep from a peer that is away (Phase 5 patch 2).
    fn not_yet(&mut self, peer: &Npub, id: [u8; 16]) {
        let nothing = AckEntry {
            id,
            level: AckLevel::Received,
            frags: Some(Vec::new()),
        };
        self.send_ack(peer, nothing, None);
    }

    /// The engine fails at what `peer` sent. For a moment that is the
    /// device's trouble and the sender tries again; after
    /// [`INGEST_TRIES`] times the sender is told that it is of no use, or
    /// what the engine's record says of it.
    fn not_taken(
        &mut self,
        peer: Npub,
        id: [u8; 16],
        tid: &[u8; 32],
        ev: &EventBody,
        e: &inim_mls::host::HostError,
        now: u64,
    ) -> Result<()> {
        if self.untaken.len() >= 4_096 {
            self.untaken.clear();
        }
        if let EventKind::Welcome = &ev.kind {
            self.make_room_for_copy(&peer, e)?;
        }
        let n = self.untaken.entry(id).or_default();
        *n += 1;
        if *n < INGEST_TRIES || matches!(e, inim_mls::host::HostError::Storage(_)) {
            self.not_yet(&peer, id);
            return Ok(());
        }
        self.untaken.remove(&id);
        let reason = match e {
            inim_mls::host::HostError::Engine(e) => e.privacy_safe_kind().to_owned(),
            _ => "contract".to_owned(),
        };
        match &ev.kind {
            EventKind::Welcome => {
                self.bump("welcome_unusable");
                self.spend_kp(&ev.m, now)?;
                self.remember_done(peer, id, AckLevel::Unreadable, None, now);
                self.send_ack(&peer, delivery::ack_of(id, AckLevel::Unreadable), None);
                self.tell(NodeEvent::WelcomeUnusable { from: peer, reason });
            }
            EventKind::Group { g } => {
                self.trouble(g, "message", reason);
                self.answer_untaken(peer, id, *tid, g, now)?;
            }
        }
        self.pump(now)
    }

    /// For a test: the engine fails at the next `n` frames.
    #[cfg(feature = "sim")]
    pub fn fail_ingest_for_test(&mut self, n: u32) {
        self.fail_ingest = n;
    }

    /// For a test: the engine always has something left to settle.
    #[cfg(feature = "sim")]
    pub fn never_settles_for_test(&mut self, on: bool) {
        self.never_settles = on;
    }

    /// The engine has trouble with `group`: said once per run.
    fn trouble(&mut self, group: &[u8], what: &'static str, reason: String) {
        if self.troubled.insert((group.to_vec(), what)) {
            self.tell(NodeEvent::EngineTrouble {
                group: group.to_vec(),
                what,
                reason,
            });
        }
    }

    fn remember_done(
        &mut self,
        peer: Npub,
        id: [u8; 16],
        level: AckLevel,
        diag: Option<(u64, [u8; 8])>,
        now: u64,
    ) {
        if self.done.len() >= 4096
            && let Some(oldest) = self.done.iter().min_by_key(|(_, d)| d.at).map(|(k, _)| *k)
        {
            self.done.remove(&oldest);
        }
        self.done.insert(
            (peer, id),
            Done {
                level,
                diag,
                at: now,
            },
        );
    }

    fn on_ack_frame(&mut self, peer: Npub, body: &[u8], now: u64) -> Result<()> {
        let ack = match AckBody::decode(body) {
            Ok(a) => a,
            Err(e) => {
                self.bump_wire(&e);
                return Ok(());
            }
        };
        for (i, e) in ack.entries.iter().enumerate() {
            let Some(answer) = self.link.on_ack(&peer, e, i == 0, now) else {
                if e.level == AckLevel::Delivered {
                    self.late_word(peer, &e.id, now)?;
                }
                continue;
            };
            let (level, what) = match answer {
                Answer::Delivered(w) => (AckLevel::Delivered, w),
                Answer::Unreadable(w) => (AckLevel::Unreadable, w),
                Answer::Held(w) => (AckLevel::Received, w),
            };
            match what {
                What::Group { id, group } => {
                    if let Some(diag) = ack.diag {
                        self.note_epoch(peer, &group, diag, now);
                        self.sync_state(peer, &group, diag, now)?;
                    }
                    let own = self.db.own_event(&id)?;
                    let message = own.as_ref().filter(|o| o.app_event_id.is_some());
                    match (level, message) {
                        (AckLevel::Received, Some(m)) => {
                            self.held_by(peer, m, ack.diag, now)?;
                            continue;
                        }
                        (AckLevel::Unreadable, Some(m)) => {
                            self.unreadable_at(peer, m, now)?;
                            self.look_at_outbox(&group);
                            continue;
                        }
                        // A commit or a proposal is taken as soon as it is
                        // outside this device, read or not (H2).
                        (AckLevel::Received, None) => {
                            self.link.remove(&peer, &e.id);
                        }
                        _ => {}
                    }
                    self.hit(CrashPoint::AfterDeliveredBeforeConfirm)?;
                    if let Some(m) = message {
                        self.delivered_to(peer, m, now)?;
                    }
                    let acked = self
                        .host
                        .ack_target(&MessageId::new(id.to_vec()), &member(&peer))?;
                    if acked == Acked::Confirmed {
                        self.bump("confirmed");
                        self.change_applied(&id, now)?;
                        self.hit(CrashPoint::AfterConfirmBeforeWelcome)?;
                        let mut w = Collect::default();
                        self.host.deliver_owed_welcomes(&mut w)?;
                        self.dispatch(w, now)?;
                    }
                    if let (Some((ep, x)), Some((mine, d))) = (ack.diag, self.diag(&group)) {
                        if ep == mine && x != d {
                            self.bump("epoch_mismatch");
                        } else if ep == mine {
                            self.bump("epoch_match");
                        }
                    }
                    self.drain_events()?;
                    self.look_at_outbox(&group);
                    self.wake(&group, now);
                }
                // nobody holds a Welcome unopened: it goes on being sent
                What::Welcome { .. } if level == AckLevel::Received => {}
                What::Welcome { id, group } if level == AckLevel::Unreadable => {
                    self.cannot_join(&group, peer, &id, now)?;
                }
                What::Welcome { id, group } => {
                    if !self.host.on_welcome_ack(&MessageId::new(id.to_vec()))? {
                        // Its invite lost to another branch: not owed now.
                        self.bump("welcome_ack_not_owed");
                        continue;
                    }
                    self.has_joined(&group, &peer, now)?;
                    self.tell(NodeEvent::WelcomeDelivered {
                        group: group.clone(),
                        to: peer,
                    });
                    self.enroll_welcome_delivered(&group, &peer, now)?;
                    if !group.is_empty() {
                        self.send_profile_to(&group, now)?;
                    }
                }
                What::KpFetch
                | What::Offer { .. }
                | What::OfferQuery { .. }
                | What::Recovery { .. }
                | What::EnrollReq { .. }
                | What::EnrollResp { .. } => {}
                What::Relay { .. } => {
                    // it has it, read or not: that is all a relay is for
                    self.link.remove(&peer, &e.id);
                    self.bump("relay_acked");
                }
                // it sends them; the answer to a comparison is a `SYNC_RESP`
                What::Sync { group } => {
                    self.link.remove(&peer, &e.id);
                    match level {
                        AckLevel::Unreadable => self.sync_refused(&group, peer, &e.id, now),
                        AckLevel::Received => self.sync_cannot_tell(&group, peer, &e.id, now),
                        AckLevel::Delivered => {}
                    }
                }
                What::Hello { .. } => self.bump("hello_answered"),
            }
        }
        Ok(())
    }

    // --------------------------------------------------------- projection

    /// Engine events that are not in its durable outbox.
    fn drain_events(&mut self) -> Result<()> {
        for ev in self.host.engine.drain_events() {
            match ev {
                GroupEvent::AppMessageInvalidated { message_id, .. } => {
                    self.invalidated(message_id.as_slice())?;
                }
                GroupEvent::CommitRolledBack { group_id, .. } => {
                    self.bump("commit_rolled_back");
                    self.group_moved(group_id.as_slice());
                    self.branch_changed.insert(group_id.as_slice().to_vec());
                }
                GroupEvent::GroupStateRevalidated { group_id, .. } => {
                    self.group_moved(group_id.as_slice());
                    self.branch_changed.insert(group_id.as_slice().to_vec());
                }
                GroupEvent::GroupUnrecoverable { group_id } => {
                    self.forked_due.insert(group_id.as_slice().to_vec());
                }
                GroupEvent::EpochChanged { group_id, .. } => {
                    self.bump("epoch_changed");
                    self.group_moved(group_id.as_slice());
                    self.offers_due.insert(group_id.as_slice().to_vec());
                    self.roster_due.insert(group_id.as_slice().to_vec());
                }
                // A commit this device applied lost to another branch; if it
                // was its own, the engine decides what becomes of the
                // intent (handled in `pump`, which has the time).
                GroupEvent::GroupStateInvalidated {
                    group_id,
                    invalidated_commit_id,
                    ..
                } => {
                    self.branch_changed.insert(group_id.as_slice().to_vec());
                    self.superseded_due.push(invalidated_commit_id);
                }
                GroupEvent::QueuedIntentRefused {
                    group_id,
                    intent_id,
                    ..
                } => self.given_back(group_id.as_slice(), intent_id.as_slice())?,
                GroupEvent::GroupStateChanged {
                    group_id,
                    epoch,
                    change,
                    ..
                } => {
                    self.syncs.moved(group_id.as_slice());
                    self.note_members(group_id.as_slice(), epoch.0, &change)?;
                }
                GroupEvent::LocalGroupCopyTerminated { group_id, .. } => {
                    self.group_moved(group_id.as_slice());
                    self.tell(NodeEvent::GroupEnded {
                        group: group_id.as_slice().to_vec(),
                    });
                }
                GroupEvent::LocalGroupCopyRestored { group_id, .. } => {
                    self.group_moved(group_id.as_slice());
                    self.tell(NodeEvent::GroupReturned {
                        group: group_id.as_slice().to_vec(),
                    });
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// An own change superseded by branch selection: tell the user what the
    /// engine decided, and do what it needs (p3-binding §12).
    fn on_superseded(&mut self, report: SupersededIntentReport, now: u64) -> Result<()> {
        let group = report.group_id.as_slice().to_vec();
        self.bump("change_superseded");
        self.change_superseded(&report, now)?;
        match report.outcome {
            SupersededIntentOutcome::Reissued => self.wake(&group, now),
            SupersededIntentOutcome::ReinviteRequired => self.reinvite_due = true,
            _ => {}
        }
        self.tell(NodeEvent::ChangeSuperseded {
            group,
            kind: format!("{:?}", report.kind),
            outcome: format!("{:?}", report.outcome),
        });
        Ok(())
    }

    /// Own changes whose supersession arrived as events, and, from stored
    /// state, any whose event was missed (a crash in between).
    fn reissue_superseded(&mut self, now: u64, from_state: bool) -> Result<()> {
        for id in std::mem::take(&mut self.superseded_due) {
            if let Some(report) = self.host.engine.reissue_superseded_own_commit(&id)? {
                self.on_superseded(report, now)?;
            }
        }
        if from_state {
            for report in self
                .host
                .engine
                .reissue_superseded_own_commits_from_state()?
            {
                self.on_superseded(report, now)?;
            }
        }
        if std::mem::take(&mut self.reinvite_due) || from_state {
            self.recover_reinvites(now)?;
            // nothing else may wake this node until then (one whose
            // KeyPackages are being asked for is looked at when that ends)
            let busy = self.reinvites_under_way();
            let next = self
                .host
                .engine
                .pending_reinvites()?
                .iter()
                .filter(|r| !busy.contains(r.commit_id.as_slice()))
                .filter_map(|r| r.reinvite.as_ref().map(|x| x.next_attempt_at_ms))
                .min();
            self.reinvite_at(next.map(|t| t.max(now + 1_000)));
        }
        Ok(())
    }

    /// Lost invites waiting for fresh KeyPackages (MDK invitation recovery):
    /// one bounded lookup each on the engine's schedule (5 s … 24 h, 8
    /// attempts), over `KP_FETCH` to the recipients not on the canonical
    /// roster; the engine re-queues the invite with them.
    fn recover_reinvites(&mut self, now: u64) -> Result<()> {
        let busy = self.reinvites_under_way();
        for record in self.host.engine.pending_reinvites()? {
            if busy.contains(record.commit_id.as_slice())
                || record
                    .reinvite
                    .as_ref()
                    .is_some_and(|r| r.next_attempt_at_ms > now)
            {
                continue;
            }
            let group = record.group_id.as_slice().to_vec();
            if !self
                .host
                .engine
                .reserve_reinvite_lookup(&record.commit_id, now)?
            {
                if record
                    .reinvite
                    .as_ref()
                    .is_some_and(|r| r.lookup_attempts >= 8)
                {
                    self.change_abandoned(record.commit_id.as_slice(), now)?;
                    self.tell(NodeEvent::ChangeSuperseded {
                        group,
                        kind: "Invite".into(),
                        outcome: "Abandoned".into(),
                    });
                }
                continue;
            }
            let SendIntent::Invite { key_packages, .. } = &record.intent else {
                continue;
            };
            let roster: Vec<MemberId> = self
                .host
                .engine
                .group_record(&record.group_id)
                .map(|g| g.members.iter().map(|m| m.id.clone()).collect())
                .unwrap_or_default();
            let mut members: Vec<Npub> = Vec::new();
            for kp in key_packages {
                let Some(owner) = inim_mls::cgka_engine::key_package_member_id(kp)
                    .ok()
                    .filter(|m| !roster.contains(m))
                    .and_then(|m| npub_of(&m))
                else {
                    continue;
                };
                if self.dest_of.contains_key(&owner) && !members.contains(&owner) {
                    members.push(owner);
                }
            }
            if members.is_empty() {
                // Nobody to fetch from: the engine settles it (already in
                // the group, or a conflict that needs a new invite).
                if let Some(report) = self
                    .host
                    .engine
                    .reissue_invite_with_key_packages(&record.commit_id, Vec::new())?
                {
                    self.on_superseded(report, now)?;
                }
                continue;
            }
            self.new_op(
                OpKind::Reinvite {
                    group,
                    commit: record.commit_id.clone(),
                },
                &members,
            );
        }
        Ok(())
    }

    /// The invitations KeyPackages are being asked for, by their commit.
    fn reinvites_under_way(&self) -> BTreeSet<Vec<u8>> {
        self.ops
            .values()
            .filter_map(|o| match &o.kind {
                OpKind::Reinvite { commit, .. } => Some(commit.as_slice().to_vec()),
                _ => None,
            })
            .collect()
    }

    /// The message the engine calls `id` is on a branch that lost.
    fn invalidated(&mut self, id: &[u8]) -> Result<()> {
        if let Some(m) = self.db.mark_invalidated(id)? {
            self.bump("invalidated");
            self.messages_lost(&m.group);
            self.events.extend(m.told);
        }
        Ok(())
    }

    /// After a branch change in `group`: own messages the engine now holds
    /// off the selected branch (`ConvergenceDeferred`, or `EpochInvalidated`
    /// when terminal) are marked invalidated, and ones back on it restored.
    /// The engine reports an own message's loss only when it is terminal,
    /// so the node reads the engine's record (by transport id) instead.
    fn reconcile_own(&mut self, group: &[u8], now: u64) -> Result<()> {
        let gid = GroupId::new(group.to_vec());
        let Ok(epoch) = self.host.engine.epoch(&gid) else {
            return Ok(());
        };
        // Past the rewind horizon (6) nothing changes branch any more.
        let min = epoch.0.saturating_sub(CHECK_EPOCHS);
        for (wire, invalidated) in self.db.own_rows_since(group, min)? {
            let Ok(rec) = self.host.storage.get_message(&MessageId::new(wire.clone())) else {
                continue;
            };
            let off_branch = matches!(
                rec.state,
                EngineMessageState::ConvergenceDeferred | EngineMessageState::EpochInvalidated
            );
            if off_branch && !invalidated {
                self.invalidated(&wire)?;
            } else if !off_branch
                && invalidated
                && let Some(m) = self.db.restore_own(&wire)?
            {
                self.bump("restored");
                self.branch_back(group, &wire, now)?;
                self.events.extend(m.told);
            }
        }
        Ok(())
    }

    // --------------------------------------------------- rejoin offers

    /// The rejoin offers stored for `group` (see [`NodeEvent::RejoinOffered`]),
    /// without those their author has withdrawn (ADR-021 item 9).
    pub fn rejoin_offers(&self, group: &[u8]) -> Result<Vec<RejoinOffer>> {
        let mut out = Vec::new();
        for offer in self.held_rejoin_offers(group)? {
            if !self.offer_withdrawn(&offer)? {
                out.push(offer);
            }
        }
        Ok(out)
    }

    /// Every stored rejoin offer of `group`, withdrawn ones included.
    fn held_rejoin_offers(&self, group: &[u8]) -> Result<Vec<RejoinOffer>> {
        Ok(self
            .host
            .rejoin_offers(&GroupId::new(group.to_vec()))?
            .into_iter()
            .filter_map(|w| {
                let r = w.rejoin?;
                Some(RejoinOffer {
                    welcome_id: w.message_id.as_slice().to_vec(),
                    welcomer: npub_of(&r.welcomer),
                    epoch: r.epoch.0,
                })
            })
            .collect())
    }

    /// Whether the offer's own author last said it is withdrawn.
    fn offer_withdrawn(&self, offer: &RejoinOffer) -> Result<bool> {
        let Ok(id) = <[u8; 32]>::try_from(offer.welcome_id.as_slice()) else {
            return Ok(false);
        };
        Ok(self
            .db
            .seen_offer(&id)?
            .is_some_and(|s| s.withdrawn && Some(s.author) == offer.welcomer))
    }

    /// Asks the author of the rejoin offer `welcome_id` whether it still
    /// stands, before the user consents (ADR-021 item 9). The answer comes as
    /// [`NodeEvent::OfferChecked`]: `Current`, `Withdrawn`, or after
    /// [`crate::OFFER_QUERY_MS`] without an answer `Unconfirmed` — the user
    /// may still consent then (a copy that is really dead must not wait for
    /// an author who is offline).
    pub fn check_rejoin_offer(&mut self, group: &[u8], welcome_id: &[u8], now: u64) -> Result<()> {
        self.begin(now)?;
        let offer = self
            .held_rejoin_offers(group)?
            .into_iter()
            .find(|o| o.welcome_id == welcome_id)
            .ok_or(NodeError::Refused("no_such_offer"))?;
        let welcome: [u8; 32] = welcome_id
            .try_into()
            .map_err(|_| NodeError::Refused("no_such_offer"))?;
        let Some(author) = offer.welcomer else {
            self.offer_checked(group, welcome, OfferCheck::Unconfirmed, offer.epoch);
            return Ok(());
        };
        if let Some(old) = self.offer_queries.remove(&welcome) {
            self.link.remove(&old.peer, &old.frame);
        }
        let body = OfferStateBody {
            welcome,
            state: None,
        }
        .encode()
        .map_err(|_| NodeError::Refused("offer_state_encode"))?;
        let frame = random16();
        if let Err(e) = self.link.enqueue(
            author,
            FrameType::OfferState,
            frame,
            &body,
            What::OfferQuery { welcome },
        ) {
            self.bump_wire(&e);
        }
        self.offer_queries.insert(
            welcome,
            OfferQuery {
                group: group.to_vec(),
                peer: author,
                frame,
                deadline: now + crate::OFFER_QUERY_MS,
            },
        );
        self.bump("offer_query_sent");
        self.pump(now)
    }

    fn offer_checked(&mut self, group: &[u8], welcome: [u8; 32], state: OfferCheck, epoch: u64) {
        let copy_ahead = self
            .host
            .engine
            .epoch(&GroupId::new(group.to_vec()))
            .is_ok_and(|e| e.0 > epoch);
        self.tell(NodeEvent::OfferChecked {
            group: group.to_vec(),
            welcome_id: welcome.to_vec(),
            state,
            copy_ahead,
        });
    }

    /// Open queries past their deadline: the author did not answer.
    fn expire_offer_queries(&mut self, now: u64) {
        let expired: Vec<[u8; 32]> = self
            .offer_queries
            .iter()
            .filter(|(_, q)| q.deadline <= now)
            .map(|(w, _)| *w)
            .collect();
        for welcome in expired {
            if let Some(q) = self.offer_queries.remove(&welcome) {
                self.link.remove(&q.peer, &q.frame);
                self.bump("offer_query_unanswered");
                let epoch = self
                    .held_rejoin_offers(&q.group)
                    .ok()
                    .and_then(|os| os.into_iter().find(|o| o.welcome_id == welcome))
                    .map_or(u64::MAX, |o| o.epoch);
                self.offer_checked(&q.group, welcome, OfferCheck::Unconfirmed, epoch);
            }
        }
    }

    /// An `OFFER_STATE` frame: a query from an invitee (answered with the
    /// state of the offer this device issued to it) or an author's state of
    /// an offer this device holds (kept when newer, ADR-021 item 9).
    fn on_offer_state(&mut self, peer: Npub, id: [u8; 16], body: &[u8], now: u64) -> Result<()> {
        let b = match OfferStateBody::decode(body) {
            Ok(b) => b,
            Err(e) => {
                self.bump_wire(&e);
                return Ok(());
            }
        };
        self.send_ack(&peer, delivered(id), None);
        let Some((seq, state)) = b.state else {
            match self.db.issued_offer(&b.welcome)? {
                Some(o) if o.invitee == peer => {
                    self.bump("offer_query_answered");
                    self.send_offer_state(&o);
                }
                _ => self.bump("offer_query_unknown"),
            }
            return Ok(());
        };
        let withdrawn = state == OfferState::Withdrawn;
        let kept = self.db.record_seen_offer(
            &b.welcome,
            SeenOffer {
                author: peer,
                seq,
                withdrawn,
            },
            now / 1000,
        )?;
        self.bump(if kept {
            "offer_state_kept"
        } else {
            "offer_state_stale"
        });
        let newest = self.db.seen_offer(&b.welcome)?;
        let held_withdrawn = newest.is_some_and(|s| s.author == peer && s.withdrawn);
        if let Some(q) = self.offer_queries.get(&b.welcome)
            && q.peer == peer
            && let Some(q) = self.offer_queries.remove(&b.welcome)
        {
            self.link.remove(&q.peer, &q.frame);
            let epoch = self
                .held_rejoin_offers(&q.group)?
                .into_iter()
                .find(|o| o.welcome_id == b.welcome)
                .map_or(u64::MAX, |o| o.epoch);
            let state = if held_withdrawn {
                OfferCheck::Withdrawn
            } else {
                OfferCheck::Current
            };
            self.offer_checked(&q.group, b.welcome, state, epoch);
        }
        if kept {
            let held = self.host.engine.stored_rejoin_welcomes()?;
            for w in held
                .into_iter()
                .filter(|w| w.message_id.as_slice() == b.welcome)
            {
                let group = w.group_id.as_slice().to_vec();
                if self
                    .held_rejoin_offers(&group)?
                    .iter()
                    .any(|o| o.welcome_id == b.welcome && o.welcomer == Some(peer))
                {
                    self.wake(&group, now);
                    self.tell(NodeEvent::RejoinOfferChanged {
                        group,
                        welcome_id: b.welcome.to_vec(),
                        current: !withdrawn,
                    });
                }
            }
        }
        Ok(())
    }

    /// Welcomes of own invites frozen since the last pump: tracked as
    /// possible rejoin offers (ADR-021 item 9).
    fn record_sent_welcomes(&mut self, now: u64) -> Result<()> {
        for w in self.host.take_sent_welcomes() {
            let (Some(invitee), Ok(welcome_id), Ok(commit_id)) = (
                npub_of(&w.invitee),
                <[u8; 32]>::try_from(w.welcome_id.as_slice()),
                <[u8; 32]>::try_from(w.commit_id.as_slice()),
            ) else {
                continue;
            };
            self.db.insert_issued_offer(
                &IssuedOffer {
                    welcome_id,
                    group_id: w.group_id.as_slice().to_vec(),
                    invitee,
                    commit_id,
                    seq: 0,
                    withdrawn: false,
                },
                now / 1000,
            )?;
        }
        Ok(())
    }

    /// Own Welcomes of `group` whose commit moved on or off the selected
    /// branch: the new state goes to the invitee, retried until its ACK
    /// (ADR-021 item 9). A commit not confirmed yet (`Sent`) changes nothing.
    fn update_offers(&mut self, group: &[u8], now: u64) -> Result<()> {
        for o in self.db.issued_offers(group)? {
            let withdrawn = match self
                .host
                .commit_state(&MessageId::new(o.commit_id.to_vec()))?
            {
                Some(EngineMessageState::Processed) => false,
                // A confirmed own commit off the selected branch is held as
                // a candidate (`ConvergenceDeferred`) inside the rewind
                // horizon, and ends `EpochInvalidated` or released beyond it.
                Some(
                    EngineMessageState::ConvergenceDeferred
                    | EngineMessageState::EpochInvalidated
                    | EngineMessageState::Failed,
                )
                | None => true,
                Some(_) => continue,
            };
            if withdrawn == o.withdrawn {
                continue;
            }
            let seq = self
                .db
                .set_issued_offer_state(&o.welcome_id, withdrawn, now / 1000)?;
            self.bump(if withdrawn {
                "offer_withdrawn"
            } else {
                "offer_current_again"
            });
            self.send_offer_state(&IssuedOffer {
                seq,
                withdrawn,
                ..o
            });
        }
        Ok(())
    }

    /// Sends the state of an own offer to its invitee, replacing an older
    /// state of it still waiting for an ACK.
    fn send_offer_state(&mut self, o: &IssuedOffer) {
        let older: Vec<[u8; 16]> = self
            .link
            .outbound()
            .filter(|((p, _), ob)| {
                *p == o.invitee
                    && ob.what
                        == (What::Offer {
                            welcome: o.welcome_id,
                        })
            })
            .map(|((_, f), _)| *f)
            .collect();
        for f in older {
            self.link.remove(&o.invitee, &f);
        }
        let state = if o.withdrawn {
            OfferState::Withdrawn
        } else {
            OfferState::Current
        };
        let body = match (OfferStateBody {
            welcome: o.welcome_id,
            state: Some((o.seq, state)),
        })
        .encode()
        {
            Ok(b) => b,
            Err(e) => {
                self.bump_wire(&e);
                return;
            }
        };
        if let Err(e) = self.link.enqueue(
            o.invitee,
            FrameType::OfferState,
            random16(),
            &body,
            What::Offer {
                welcome: o.welcome_id,
            },
        ) {
            self.bump_wire(&e);
        }
    }

    /// The user's consent to the rejoin offer `welcome_id`: the group's
    /// local copy is replaced by the one its Welcome installs (history
    /// stays; MDK invitation recovery).
    ///
    /// A rejoin offer arises for a copy that came from an invite that lost
    /// to another branch (the inviter re-issued it), so that copy never was
    /// on the selected branch: what was sent and received on it is marked
    /// invalidated (rows from the copy's install epoch on, stored before
    /// the consent). After a split ([`RiftKind::Split`]) the copy was on it
    /// until both sides parted: only what came after that is. My own of
    /// these go again by themselves, as after any branch that lost.
    pub fn confirm_rejoin(&mut self, group: &[u8], welcome_id: &[u8], now: u64) -> Result<()> {
        self.begin(now)?;
        if let Some(offer) = self
            .held_rejoin_offers(group)?
            .into_iter()
            .find(|o| o.welcome_id == welcome_id)
            && self.offer_withdrawn(&offer)?
        {
            return Err(NodeError::Refused("offer_withdrawn"));
        }
        let gid = GroupId::new(group.to_vec());
        let copy_start = self
            .host
            .engine
            .group_record(&gid)
            .map(|g| g.local_copy_install_epoch.0)
            .unwrap_or(0)
            .max(self.parted_at(group)?.map_or(0, |e| e + 1));
        let last = self.db.last_seq()?;
        let welcome = self
            .host
            .confirm_rejoin(&gid, &MessageId::new(welcome_id.to_vec()))?;
        self.bump("rejoined");
        for id in self.db.rows_of_copy(group, copy_start, last)? {
            if let Some(m) = self.db.mark_invalidated(&id)? {
                self.bump("invalidated");
                self.events.extend(m.told);
            }
        }
        self.messages_lost(group);
        self.group_moved(group);
        self.consume_used_kp(&welcome, now)?;
        self.drain_events()?;
        self.project(now)?;
        self.wake(group, now);
        self.pump(now)
    }

    /// Joins from the rejoin offers of groups that by now say themselves that
    /// this device was removed. A Welcome that comes after that change is
    /// joined at once; the two travel by different ways, and may come in
    /// either order.
    fn rejoin_removed(&mut self, now: u64) -> Result<()> {
        if !self.host.engine.has_retryable_rejoin_offers()? {
            return Ok(());
        }
        // (one that its author took back leads nowhere, until it is said to
        // stand again)
        let held = self.host.engine.stored_rejoin_welcomes()?;
        let groups: BTreeSet<Vec<u8>> = held
            .into_iter()
            .map(|w| w.group_id.as_slice().to_vec())
            .collect();
        let mut withdrawn = HashSet::new();
        for g in &groups {
            for offer in self.held_rejoin_offers(g)? {
                if self.offer_withdrawn(&offer)? {
                    withdrawn.insert(MessageId::new(offer.welcome_id));
                }
            }
        }
        for (gid, welcome) in self.host.rejoin_removed(&withdrawn)? {
            self.bump("rejoined_removed");
            self.group_moved(gid.as_slice());
            self.consume_used_kp(&welcome, now)?;
            self.wake(gid.as_slice(), now);
        }
        Ok(())
    }

    /// Refuses the rejoin offer `welcome_id`; redelivery does not reopen it.
    pub fn decline_rejoin(&mut self, welcome_id: &[u8]) -> Result<()> {
        self.alive()?;
        self.host
            .engine
            .decline_group_rejoin(&MessageId::new(welcome_id.to_vec()))?;
        Ok(())
    }

    /// At open: what came whose engine record lost its epoch, and own
    /// messages that left the selected branch or are back on it, before a
    /// crash and not stored.
    fn check_branches(&mut self, now: u64) -> Result<()> {
        let mut ids = Vec::new();
        for g in self.host.storage.list_groups()? {
            // past the rewind horizon nothing changes branch any more
            let epoch = self.host.engine.epoch(&g).map_or(0, |e| e.0);
            let min = epoch.saturating_sub(CHECK_EPOCHS);
            ids.extend(self.db.received_since(g.as_slice(), min)?);
            self.reconcile_own(g.as_slice(), now)?;
        }
        for id in ids {
            if let Ok(rec) = self.host.storage.get_message(&MessageId::new(id.clone()))
                && matches!(
                    rec.state,
                    EngineMessageState::EpochInvalidated | EngineMessageState::ConvergenceDeferred
                )
            {
                self.invalidated(&id)?;
            }
        }
        Ok(())
    }

    /// H3: the engine's durable events into the INIM database (idempotent
    /// by message id and app event id), then deleted from the engine.
    fn project(&mut self, now: u64) -> Result<()> {
        let now_s = now / 1000;
        let db = &self.db;
        let mut joined: Vec<(Vec<u8>, Option<Npub>)> = Vec::new();
        let mut events: Vec<Told> = Vec::new();
        let mut counts: Vec<&'static str> = Vec::new();
        let mut relays: Vec<(Npub, Npub)> = Vec::new();
        let me = self.npub;
        let opened = self.host.opened_log();
        let mut bad: Vec<Vec<u8>> = Vec::new();
        let mut touched: BTreeSet<Vec<u8>> = BTreeSet::new();
        self.host.project(|ev| {
            match ev {
                GroupEvent::MessageReceived {
                    group_id,
                    message_id,
                    sender,
                    epoch,
                    payload,
                    ..
                } => {
                    touched.insert(group_id.as_slice().to_vec());
                    let Some(author) = npub_of(sender) else {
                        bad.push(message_id.as_slice().to_vec());
                        counts.push("app_event_bad_sender");
                        return Ok(());
                    };
                    let app = match MarmotAppEvent::decode(payload) {
                        Ok(a) if a.validate_id().is_ok() && a.pubkey == hex::encode(author) => a,
                        _ => {
                            bad.push(message_id.as_slice().to_vec());
                            counts.push("app_event_invalid");
                            return Ok(());
                        }
                    };
                    let row = MessageRow {
                        message_id: message_id.as_slice().try_into().ok(),
                        group_id: group_id.as_slice().to_vec(),
                        app_event_id: app.id.clone(),
                        author,
                        direction: Direction::In,
                        kind: app.kind,
                        created_at: app.created_at,
                        epoch: Some(epoch.0),
                        payload: payload.clone(),
                        state: MessageState::Delivered,
                    };
                    let wire = opened.id_of(message_id.as_slice());
                    let (stored, told) = db
                        .store_received(&row, wire.as_deref(), now_s)
                        .map_err(|e| e.to_string())?;
                    events.extend(told);
                    let d_tag = app.first_tag_value("d").unwrap_or_default();
                    if app.kind == INIM_APP_KIND
                        && d_tag == inim_wire::contact::D_TAG_OFFER
                        && let Ok(o) = inim_wire::contact::Offer::from_content(&app.content)
                        && o.to != me
                    {
                        // another member's offer: relayed if I reach the
                        // target (offer.rs)
                        relays.push((author, o.to));
                    }
                    if app.kind == INIM_APP_KIND
                        && (d_tag == inim_wire::read::D_TAG_READ
                            || d_tag == inim_wire::contact::D_TAG_ROTATE
                            || d_tag == inim_wire::contact::D_TAG_CARD_UPDATE
                            || (d_tag == inim_wire::stream::D_TAG_STREAM_KEY
                                && inim_wire::stream::StreamKeyMsg::from_content(&app.content)
                                    .map_or(true, |k| k.to.is_none_or(|to| to == me)))
                            || (d_tag == inim_wire::contact::D_TAG_OFFER
                                && inim_wire::contact::Offer::from_content(&app.content)
                                    .map_or(true, |o| o.to == me)))
                    {
                        // Handled after the projection (rotation.rs), kept
                        // until handled. Queued even when the message row
                        // was already stored: a projection replayed after a
                        // crash between the two still queues it (the handler
                        // is idempotent by `seq`).
                        db.inbox_put(
                            &InboxRow {
                                group_id: group_id.as_slice().to_vec(),
                                app_event_id: app.id.clone(),
                                author,
                                d_tag: d_tag.to_owned(),
                                content: app.content.clone(),
                            },
                            now_s,
                        )
                        .map_err(|e| e.to_string())?;
                    }
                    if app.kind == INIM_APP_KIND && app.first_tag_value("d") == Some(PROFILE_D_TAG)
                    {
                        match profile::verify(&app.content, &author) {
                            Ok(p) => {
                                if db
                                    .put_profile(&author, &p.event_json, p.created_at, now_s)
                                    .map_err(|e| e.to_string())?
                                {
                                    let event = NodeEvent::ProfileUpdated { npub: author };
                                    let seq = db.note(&event).map_err(|e| e.to_string())?;
                                    events.push(Told { seq, event });
                                } else {
                                    counts.push("profile_not_newer");
                                }
                            }
                            Err(r) => counts.push(r.as_str()),
                        }
                    }
                    if app.kind == INIM_APP_KIND && d_tag == BLANK_D_TAG {
                        for w in app.content.lines().filter_map(|l| hex::decode(l).ok()) {
                            db.withdrawn_by(&author, &w).map_err(|e| e.to_string())?;
                        }
                    }
                    match stored {
                        Stored::New => {}
                        Stored::Revived => counts.push("message_revived"),
                        Stored::Known => counts.push("message_duplicate"),
                    }
                }
                GroupEvent::GroupJoined {
                    group_id, welcomer, ..
                } => {
                    joined.push((
                        group_id.as_slice().to_vec(),
                        welcomer.as_ref().and_then(npub_of),
                    ));
                }
                _ => {}
            }
            Ok(())
        })?;
        for c in counts {
            self.bump(c);
        }
        self.deliveries.bad.extend(bad);
        for g in touched {
            self.look_at_held(&g);
        }
        self.events.extend(events);
        for (group, welcomer) in joined {
            self.tell(NodeEvent::Joined {
                group: group.clone(),
                welcomer,
            });
            self.wake(&group, now);
            self.send_profile_to(&group, now)?;
            self.enroll_joined(welcomer, &group, now)?;
            self.sync_begin(&group, now)?;
            self.roster_due.insert(group);
        }
        self.relay_candidates.extend(relays);
        self.relay_offers()?;
        self.process_app_inbox(now)
    }

    // --------------------------------------------------------------- tick

    fn welcome_owed(&self, id: &[u8; 32]) -> Result<bool> {
        Ok(self
            .host
            .engine
            .outstanding_sent_welcomes()?
            .iter()
            .any(|(_, m)| m.id.as_slice() == id))
    }

    /// Timers: retries, the engine's scheduler per group (H5), reassembly
    /// expiry, and once a minute the fanout and KeyPackage maintenance.
    pub fn on_tick(&mut self, now: u64) -> Result<()> {
        self.begin(now)?;
        self.streams_tick(now);
        if now >= self.lanes_check_at || self.lanes_wake().is_some_and(|t| t <= now) {
            self.sync_lanes(now)?;
        }
        for (peer, frame) in self.link.due(now) {
            let Some((what, tries)) = self.link.frame(&peer, &frame) else {
                continue;
            };
            let what = what.clone();
            let keep = match &what {
                // an invitation waits as long as it takes (Phase 5 patch 2)
                What::KpFetch => match self.fetches.get(&frame).map(|f| f.op) {
                    Some(op) if op < changes::MEMORY_OPS => true,
                    Some(op) if tries.enough(KP_FETCH_ATTEMPTS, now) => {
                        self.fetches.remove(&frame);
                        self.fail_op(op, "kp_unavailable");
                        false
                    }
                    Some(_) => true,
                    None => false,
                },
                What::Group { id, .. } => {
                    self.host
                        .note_attempt(&MessageId::new(id.to_vec()), &member(&peer), now)?
                }
                What::Welcome { id, .. } => self.welcome_owed(id)?,
                What::Offer { .. } => true,
                What::OfferQuery { welcome } => self.offer_queries.contains_key(welcome),
                What::Recovery { group, request } => self.recovery_live(group, request),
                // Enrollment frames travel in their own frame layer.
                What::EnrollReq { .. } | What::EnrollResp { .. } => false,
                // A relay is tried a while; the sender's own resend covers
                // a longer silence (patch C2).
                What::Relay { .. } => !tries.enough(RELAY_ATTEMPTS, now),
                What::Sync { group } => self.sync_live(group, &frame),
                // A `HELLO` until its contact takes it or is heard (patch D3).
                What::Hello { since } => {
                    let heard = self.link.heard_after(&peer, *since);
                    self.hello_keep(heard, tries, now)
                }
            };
            if keep {
                self.bump("retry");
                self.link.retry(&peer, &frame, now);
            } else {
                self.link.remove(&peer, &frame);
            }
        }
        for (pk, frame) in self.elink.due(now) {
            let Some((what, tries)) = self.elink.frame(&pk, &frame) else {
                continue;
            };
            let what = what.clone();
            let keep = match what {
                What::Hello { since } => {
                    let heard = self.elink.heard_after(&pk, since);
                    self.hello_keep(heard, tries, now)
                }
                _ => self.enroll_keep(&what, tries, now)?,
            };
            if keep {
                self.bump("enroll_retry");
                self.elink.retry(&pk, &frame, now);
            } else {
                self.elink.remove(&pk, &frame);
            }
        }
        self.enroll_tick(now)?;
        self.box_tick(now)?;
        self.ereasm.expire(now);
        let due: Vec<Vec<u8>> = self
            .wakes
            .iter()
            .filter(|(_, t)| **t <= now)
            .map(|(g, _)| g.clone())
            .collect();
        let moved = !due.is_empty();
        for g in due {
            self.wakes.remove(&g);
            let gid = GroupId::new(g.clone());
            if self.host.engine.epoch(&gid).is_err() {
                continue;
            }
            let mut w = Collect::default();
            let turn = self.host.advance(&gid, now, &mut w);
            let polls = self.host.only_polls();
            #[cfg(feature = "sim")]
            let (turn, polls) = if self.never_settles {
                (turn.map(|_| Some(inim_mls::host::QUEUE_POLL_MS)), true)
            } else {
                (turn, polls)
            };
            match turn {
                Ok(Some(d)) if polls && w.0.is_empty() => {
                    // Something is left that the engine cannot settle: by
                    // and by it is asked more seldom, until something new
                    // comes ([`Self::wake`]).
                    let n = self.unsettled.entry(g.clone()).or_default();
                    *n += 1;
                    let more = n.saturating_sub(PATIENT_POLLS).min(12);
                    let d = (d.max(1) << more).min(POLL_CAP_MS);
                    self.wakes.insert(g, now + d);
                }
                Ok(Some(d)) => {
                    self.wakes.insert(g, now + d.max(1));
                }
                Ok(None) => {
                    self.unsettled.remove(&g);
                }
                Err(e) => {
                    self.bump("advance_error");
                    self.engine_failed(&e);
                    let reason = match e {
                        inim_mls::host::HostError::Engine(e) => e.privacy_safe_kind().to_owned(),
                        _ => "storage".to_owned(),
                    };
                    self.trouble(gid.as_slice(), "group", reason);
                }
            }
            self.dispatch(w, now)?;
            for other in self.host.take_pending_groups() {
                self.wake(other.as_slice(), now);
            }
            self.look_at_held(gid.as_slice());
            self.look_at_outbox(gid.as_slice());
        }
        if moved {
            self.rejoin_removed(now)?;
        }
        self.expire_offer_queries(now);
        self.changes_tick(now)?;
        self.drain_events()?;
        self.project(now)?;
        self.recovery_tick(now)?;
        self.sync_tick(now)?;
        self.reasm.expire(now);
        self.done
            .retain(|_, d| now.saturating_sub(d.at) < DONE_MEMORY_MS);
        if now >= self.last_maintain + 60_000 {
            self.last_maintain = now;
            self.maintain(now)?;
        }
        self.pump(now)
    }

    /// Once a minute: the engine's own changes that lost, what waited too
    /// long ([`Self::sweep`]), KeyPackages asked for in vain; expired issued
    /// KeyPackages are deleted.
    fn maintain(&mut self, now: u64) -> Result<()> {
        self.reissue_superseded(now, true)?;
        self.sweep(now)?;
        self.sync_sweep(now)?;
        self.maintain_changes(now)?;
        for k in self.db.kp_unconsumed_all()? {
            if k.not_after.saturating_mul(1000) <= now {
                let kp =
                    KeyPackage::new(k.kp.clone()).with_protocol_profile(ProtocolProfile::Current);
                let _ = self.host.engine.delete_key_package(&kp);
                self.db.kp_delete(&k.kp_ref)?;
                self.bump("kp_expired_deleted");
            }
        }
        Ok(())
    }
}

/// A group message for a group this device has not joined (yet).
fn before_join(r: &inim_mls::host::Received) -> bool {
    use inim_mls::cgka_traits::ingest::{IngestOutcome, InputRejectionCategory};
    matches!(
        r,
        inim_mls::host::Received::Ingested(IngestOutcome::Ignored {
            category: InputRejectionCategory::UnknownGroup
        })
    )
}

/// Counter name of an ingest outcome.
fn ingest_name(r: &inim_mls::host::Received) -> &'static str {
    use inim_mls::cgka_traits::ingest::IngestOutcome as O;
    use inim_mls::host::Received as R;
    match r {
        R::Joined(_) => "in_joined",
        R::DuplicateWelcome => "in_duplicate_welcome",
        R::RejoinOffered(_) => "in_rejoin_offered",
        R::Ingested(o) => match o {
            O::Processed => "in_processed",
            O::GroupRecovery { .. } => "in_group_recovery",
            O::Buffered { .. } => "in_buffered",
            O::Ignored { .. } => "in_ignored",
            O::LocalState { .. } => "in_local_state",
            O::TransportDeferred { .. } => "in_transport_deferred",
            O::ResourceRefused { .. } => "in_resource_refused",
            O::Stale { .. } => "in_stale",
            O::Rejected { .. } => "in_rejected",
            _ => "in_other",
        },
    }
}

fn delivered(id: [u8; 16]) -> AckEntry {
    AckEntry {
        id,
        level: AckLevel::Delivered,
        frags: None,
    }
}

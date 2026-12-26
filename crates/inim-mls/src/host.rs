//! INIM's side of the engine contract (e0-test-matrix.md H1–H5, ADR-007;
//! Phase 3 additions in docs/plans/p3-binding.md §4, §6, §7).
//!
//! H1 freeze before the first send · H2 confirm on the first recipient's
//! ACK · H3 ACK after `ingest`, project durable events idempotently ·
//! H4 restart: hydrate, resume frozen fanouts, deliver owed Welcomes ·
//! H5 scheduler: tick while the engine says work remains; publish what it
//! produces by itself.
//!
//! The wire is abstract ([`Wire`]): `inim-node` puts INIM frames behind it
//! (fragmentation, retry, ACK levels). A fanout endpoint is the member id
//! (`inim-member:<hex>`); the node resolves the member's I2P Destination when
//! it sends, so a Destination can change without touching frozen fanouts.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use cgka_engine::{ConvergenceClock, Engine};
use cgka_traits::engine::{
    CgkaEngine, CreateGroupRequest, GroupEvent, OutboundWelcome, SendIntent, SendResult,
};
use cgka_traits::engine_state::PendingStateRef;
use cgka_traits::error::EngineError;
use cgka_traits::ingest::IngestOutcome;
use cgka_traits::storage::{
    CommittedRosterStorage, MessageStorage, OpenMlsContentFilter, OutboundFanoutStorage,
    OutboundIntentStorage,
};
use cgka_traits::transport::{TransportEnvelope, TransportMessage};
use cgka_traits::types::{EpochId, GroupId, MemberId, MessageId};
use cgka_traits::{
    FanoutMlsState, FanoutTargetStatus, OutboundApplicationMessage, OutboundFanout,
    TransportEndpoint, TransportPublishRequest, TransportPublishTarget,
};
use inim_core::Key32;
use storage_sqlite::SqliteAccountStorage;

/// Errors of the host layer. Messages carry no key material or content.
#[derive(Debug)]
pub enum HostError {
    Engine(EngineError),
    Storage(String),
    Contract(String),
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HostError::Engine(e) => write!(f, "engine: {e}"),
            HostError::Storage(e) => write!(f, "storage: {e}"),
            HostError::Contract(e) => write!(f, "contract: {e}"),
        }
    }
}

impl std::error::Error for HostError {}

impl From<EngineError> for HostError {
    fn from(e: EngineError) -> Self {
        HostError::Engine(e)
    }
}

impl From<cgka_traits::storage::StorageError> for HostError {
    fn from(e: cgka_traits::storage::StorageError) -> Self {
        HostError::Storage(e.to_string())
    }
}

impl From<cgka_traits::TransportAdapterError> for HostError {
    fn from(e: cgka_traits::TransportAdapterError) -> Self {
        HostError::Contract(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, HostError>;

/// Transmission of one frame to one recipient. Returns without waiting for
/// the recipient: its ACK comes back through [`Host::on_ack`] /
/// [`Host::on_welcome_ack`].
pub trait Wire {
    fn send(&mut self, from: &MemberId, to: &MemberId, msg: &TransportMessage);
}

const ENDPOINT_PREFIX: &str = "inim-member:";

pub fn endpoint_for(member: &MemberId) -> TransportEndpoint {
    TransportEndpoint(format!(
        "{ENDPOINT_PREFIX}{}",
        hex::encode(member.as_slice())
    ))
}

pub fn member_of(endpoint: &TransportEndpoint) -> Result<MemberId> {
    let hex_id = endpoint
        .0
        .strip_prefix(ENDPOINT_PREFIX)
        .ok_or_else(|| HostError::Contract("foreign endpoint".into()))?;
    hex::decode(hex_id)
        .map(MemberId::new)
        .map_err(|_| HostError::Contract("bad endpoint".into()))
}

/// What [`Host::receive`] did with a frame.
#[derive(Debug)]
pub enum Received {
    /// Joined a group from a Welcome.
    Joined(GroupId),
    /// A Welcome for a group this device already joined from it.
    DuplicateWelcome,
    /// A replacement Welcome for a group this device holds a copy of: the
    /// engine stored it as a rejoin offer, which replaces the copy only on
    /// the recipient's explicit consent ([`Host::confirm_rejoin`]).
    RejoinOffered(GroupId),
    /// A group message, with the engine's outcome.
    Ingested(IngestOutcome),
}

impl Received {
    /// H3: whether the frame may be ACKed to its sender. Everything the
    /// engine durably took (or durably knows it does not want) is ACKed: a
    /// `TransportDeferred` message is retained (a `PeelDeferred` row, up to
    /// 32 epochs or 30 days) and processed once the engine can open it, as
    /// a relay holds what it cannot read. Not ACKed, so the sender retries:
    /// a transient engine error, and `ResourceRefused` (dropped unpersisted
    /// at a retention cap; redelivery is the recovery path).
    pub fn ackable(&self) -> bool {
        match self {
            Received::Joined(_) | Received::DuplicateWelcome | Received::RejoinOffered(_) => true,
            Received::Ingested(o) => !matches!(o, IngestOutcome::ResourceRefused { .. }),
        }
    }
}

pub struct Host {
    pub engine: Engine<SqliteAccountStorage>,
    pub storage: SqliteAccountStorage,
    pub id: MemberId,
    pending_groups: Vec<GroupId>,
    frozen: Vec<Frozen>,
    /// Queued intents whose message is frozen and on its way: the engine
    /// keeps them until somebody took it, and has nothing to do for them.
    frozen_intents: HashSet<MessageId>,
    opened: crate::OpenedLog,
    sent_welcomes: Vec<SentWelcome>,
    /// The change of the host's being frozen ([`Host::freeze_change`]).
    change: Option<u64>,
    /// See [`Host::wire_notes_attempts`].
    wire_notes: bool,
    /// See [`Host::only_polls`].
    only_polls: bool,
    /// What [`Self::weigh_again`] had weighed again already.
    weighed: HashSet<[u8; 32]>,
}

/// A Welcome of an own invite, frozen with its commit (ADR-021 item 9: the
/// node tracks whether that commit stays on the selected branch).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentWelcome {
    pub group_id: GroupId,
    /// Transport id of the Welcome.
    pub welcome_id: MessageId,
    pub invitee: MemberId,
    /// Transport id of the commit it came from.
    pub commit_id: MessageId,
}

/// A message this device made for a group and the host froze (H1), in the
/// order they were made: the application messages of an epoch use the
/// generations of the device's sender ratchet in this order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frozen {
    pub group_id: GroupId,
    /// Its transport id.
    pub wire_id: MessageId,
    /// The epoch it was made in.
    pub epoch: u64,
    /// The Marmot app event it carries; `None`: a commit or a proposal.
    pub app_event_id: Option<String>,
    pub recipients: Vec<MemberId>,
    /// The entry of the engine's queue it was made from, if it waited there.
    pub intent: Option<MessageId>,
    /// The change of the host's it carries ([`Host::freeze_change`]).
    pub change: Option<u64>,
}

/// Names a change of the host's in the fanout of its commit.
const CHANGE_PREFIX: &str = "inim-change/";

/// What an ACK did ([`Host::ack_target`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acked {
    /// No outstanding fanout target matches (finished or foreign).
    Unknown,
    /// Recorded; nothing to confirm.
    Recorded,
    /// The first ACK of a pending commit: confirmed (H2).
    Confirmed,
}

/// What a transport refusal by our own policy did to one target
/// ([`Host::refuse_target`]; ADR-021 item 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// No outstanding fanout target matches.
    Unknown,
    /// A commit's target: it stays owed, unsent, until the member is allowed
    /// again or `sync_window` ends it.
    Paused,
    /// An application message's target: ended for good. `reached_none`: no
    /// member received the message and no target is left.
    Closed { reached_none: bool },
}

/// Re-check interval while queued intents or backlog remain.
pub const QUEUE_POLL_MS: u64 = 200;

/// The group a group message is addressed to. INIM never installs a Nostr
/// routing component, so the transport group id is the MLS group id.
fn group_of(msg: &TransportMessage) -> Result<GroupId> {
    match &msg.envelope {
        TransportEnvelope::GroupMessage { transport_group_id } => {
            Ok(GroupId::new(transport_group_id.clone()))
        }
        TransportEnvelope::Welcome { .. } => {
            Err(HostError::Contract("Welcome is not a group message".into()))
        }
    }
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host")
            .field("id", &hex::encode(self.id.as_slice()))
            .finish_non_exhaustive()
    }
}

impl Host {
    /// H4, first half: open the encrypted engine database and hydrate every
    /// stored group. Events produced by hydration (e.g.
    /// `PendingCommitRecovered`) are left for the caller to drain.
    pub fn open(
        path: &Path,
        root: &Key32,
        nostr_secret: &Key32,
        clock: Option<Arc<dyn ConvergenceClock>>,
    ) -> Result<Host> {
        Self::open_with(path, root, nostr_secret, clock, None)
    }

    /// [`Self::open`] with the engine's monotonic clock replaced
    /// ([`crate::build_engine_with`]).
    pub fn open_with(
        path: &Path,
        root: &Key32,
        nostr_secret: &Key32,
        clock: Option<Arc<dyn ConvergenceClock>>,
        monotonic: Option<Arc<dyn cgka_traits::maintenance::MonotonicClock>>,
    ) -> Result<Host> {
        let storage = crate::open_engine_storage(path, root).map_err(HostError::Storage)?;
        let opened = crate::OpenedLog::default();
        let mut engine = crate::build_engine_noting(
            storage.clone(),
            nostr_secret,
            clock,
            monotonic,
            opened.clone(),
        )?;
        engine.hydrate_all_stored_groups()?;
        let id = engine.self_id();
        let frozen_intents = engine
            .outbound_fanouts()?
            .iter()
            .filter_map(|f| f.queued_intent_id().cloned())
            .collect();
        Ok(Host {
            engine,
            storage,
            id,
            pending_groups: Vec::new(),
            frozen: Vec::new(),
            frozen_intents,
            opened,
            sent_welcomes: Vec::new(),
            change: None,
            wire_notes: false,
            only_polls: false,
            weighed: HashSet::new(),
        })
    }

    /// The wire queues what it is handed, perhaps for days, and notes each
    /// attempt itself when it is made, before a unit leaves
    /// ([`Self::note_attempt`]): a target without one certainly has nothing
    /// (Phase 5 patch 2; H1 holds as before).
    pub fn wire_notes_attempts(&mut self) {
        self.wire_notes = true;
    }

    /// Founds a group (production profile: `FoundingGroupCreated`, no commit
    /// to publish). The Welcomes are sealed and bound, then sent as owed.
    pub fn create_group(
        &mut self,
        request: CreateGroupRequest,
        wire: &mut dyn Wire,
    ) -> Result<GroupId> {
        let (gid, result) = self.engine.create_group(request)?;
        let SendResult::FoundingGroupCreated { welcomes } = result else {
            return Err(HostError::Contract(format!("create_group gave {result:?}")));
        };
        let sealed: Vec<_> = welcomes.iter().map(crate::seal_welcome).collect();
        self.engine.bind_sealed_welcomes(&sealed, None)?;
        self.deliver_owed_welcomes(wire)?;
        Ok(gid)
    }

    /// Recipients of a group message: the **committed** roster (the epoch
    /// the message is built on) without this device. Not the engine's
    /// projected roster: right after `send(RemoveMembers)` the projection
    /// already lacks the removed member, who must still receive the commit
    /// that removes them; a projected invitee gets a Welcome, not the commit.
    pub fn recipients(&self, gid: &GroupId) -> Result<Vec<MemberId>> {
        let ids: Vec<MemberId> = match self.storage.committed_roster(gid)? {
            Some(roster) => roster.members.ids().to_vec(),
            None => self
                .engine
                .members(gid)?
                .into_iter()
                .map(|m| m.id)
                .collect(),
        };
        Ok(ids.into_iter().filter(|m| m != &self.id).collect())
    }

    fn group_request(
        &self,
        gid: &GroupId,
        msg: TransportMessage,
    ) -> Result<TransportPublishRequest> {
        let transport_group_id = match &msg.envelope {
            TransportEnvelope::GroupMessage { transport_group_id } => transport_group_id.clone(),
            TransportEnvelope::Welcome { .. } => {
                return Err(HostError::Contract("Welcome is not a group message".into()));
            }
        };
        let mut endpoints: Vec<TransportEndpoint> =
            self.recipients(gid)?.iter().map(endpoint_for).collect();
        if endpoints.is_empty() {
            // Nobody else is in the group: this device stands in, and has it
            // ([`Self::settle_unowed`]). The engine confirms no commit without
            // an accepted target; without one it stayed pending for ever, and
            // every later change was refused (Phase 5 patch 2).
            endpoints.push(endpoint_for(&self.id));
        }
        Ok(TransportPublishRequest {
            account_id: self.id.clone(),
            message: msg,
            target: TransportPublishTarget::Group {
                group_id: gid.clone(),
                transport_group_id,
                endpoints,
            },
            required_acks: 1,
        })
    }

    /// H1 for a commit or an app message: the frozen fanout is written to
    /// the engine database before anything is sent.
    pub fn freeze_group(
        &mut self,
        gid: &GroupId,
        msg: TransportMessage,
        pending: Option<PendingStateRef>,
        app: Option<OutboundApplicationMessage>,
        now_ms: u64,
    ) -> Result<OutboundFanout> {
        let request = self.group_request(gid, msg)?;
        let mut fanout = OutboundFanout::stage(request, pending, Some(gid.clone()), now_ms)?;
        if let Some(app) = app {
            fanout.set_application_message(app)?;
        }
        self.name_origin(&mut fanout, pending)?;
        self.engine.put_outbound_fanout(&fanout)?;
        let frozen = self.describe(&fanout)?;
        self.frozen.extend(frozen);
        Ok(fanout)
    }

    /// Writes into the fanout of a commit where it came from: the entry of
    /// the engine's queue it was made from, which its confirmation retires
    /// after a restart too (as MDK's own session does, mdk#2332; without it
    /// the same change was made a second time), and the host's change.
    fn name_origin(
        &mut self,
        fanout: &mut OutboundFanout,
        pending: Option<PendingStateRef>,
    ) -> Result<()> {
        let Some(pending) = pending else {
            return Ok(());
        };
        if let Some(intent) = self.engine.drained_queued_intent_id(pending) {
            fanout.set_queued_intent(intent)?;
        } else if let Some(change) = self.change {
            fanout.set_host_change(&format!("{CHANGE_PREFIX}{change}"))?;
        }
        Ok(())
    }

    /// [`Self::freeze_result`] for the host's change `change`: the commit's
    /// fanout names it, so it is known after a crash too.
    pub fn freeze_change(
        &mut self,
        gid: &GroupId,
        change: u64,
        result: SendResult,
        now_ms: u64,
    ) -> Result<Option<OutboundFanout>> {
        self.change = Some(change);
        let r = self.freeze_result(gid, result, now_ms);
        self.change = None;
        r
    }

    /// What `fanout` is, for [`Self::take_frozen`]; `None` for one of no
    /// group.
    pub fn describe(&self, fanout: &OutboundFanout) -> Result<Option<Frozen>> {
        let Some(group_id) = fanout.group_id().cloned() else {
            return Ok(None);
        };
        let wire_id = fanout.message_id().clone();
        let app = fanout.application_message();
        let epoch = match app {
            Some(a) => a.source_epoch.0,
            // the engine's record of an own commit or proposal names the
            // epoch it was made in
            None => match self.storage.get_message(&wire_id) {
                Ok(r) => r.epoch.0,
                Err(cgka_traits::storage::StorageError::NotFound) => {
                    self.engine.epoch(&group_id)?.0
                }
                Err(e) => return Err(e.into()),
            },
        };
        let mut recipients = Vec::new();
        for e in fanout.request().target.endpoints() {
            let to = member_of(e)?;
            if to != self.id {
                recipients.push(to);
            }
        }
        Ok(Some(Frozen {
            group_id,
            wire_id,
            epoch,
            app_event_id: app.map(|a| a.app_event_id.clone()),
            recipients,
            intent: fanout.queued_intent_id().cloned(),
            change: fanout
                .host_change_kind()
                .and_then(|k| k.strip_prefix(CHANGE_PREFIX))
                .and_then(|n| n.parse().ok()),
        }))
    }

    /// The group messages frozen since the last call, in order.
    pub fn take_frozen(&mut self) -> Vec<Frozen> {
        std::mem::take(&mut self.frozen)
    }

    /// What the group message with this transport id was opened to in this
    /// process, if it was.
    pub fn opened(&self, wire_id: &[u8]) -> Option<crate::Opened> {
        self.opened.get(wire_id)
    }

    /// The log of what was opened (a handle to it).
    pub fn opened_log(&self) -> crate::OpenedLog {
        self.opened.clone()
    }

    pub fn forget_opened(&self, wire_id: &[u8]) {
        self.opened.forget(wire_id);
    }

    /// H1 for an invite: seal the Welcomes and freeze the commit in one
    /// transaction. Welcomes are owed only after the commit confirms
    /// (`outstanding_sent_welcomes`).
    pub fn freeze_invite(
        &mut self,
        gid: &GroupId,
        msg: TransportMessage,
        pending: PendingStateRef,
        welcomes: &[OutboundWelcome],
        now_ms: u64,
    ) -> Result<OutboundFanout> {
        let commit_id = msg.id.clone();
        let request = self.group_request(gid, msg)?;
        let mut fanout = OutboundFanout::stage(request, Some(pending), Some(gid.clone()), now_ms)?;
        self.name_origin(&mut fanout, Some(pending))?;
        let sealed: Vec<_> = welcomes.iter().map(crate::seal_welcome).collect();
        self.engine.bind_sealed_welcomes(&sealed, Some(&fanout))?;
        for (welcome, sealed) in welcomes.iter().zip(&sealed) {
            self.sent_welcomes.push(SentWelcome {
                group_id: gid.clone(),
                welcome_id: sealed.message.id.clone(),
                invitee: welcome.recipient.clone(),
                commit_id: commit_id.clone(),
            });
        }
        let frozen = self.describe(&fanout)?;
        self.frozen.extend(frozen);
        Ok(fanout)
    }

    /// Sends the frozen bytes to every outstanding target, persisting
    /// `Attempting` before each send (a restart then knows the target may
    /// hold the event), or leaving that to the wire
    /// ([`Self::wire_notes_attempts`]).
    pub fn transmit(
        &mut self,
        fanout: &mut OutboundFanout,
        now_ms: u64,
        wire: &mut dyn Wire,
    ) -> Result<usize> {
        let mut sent = 0;
        for index in fanout.outstanding_target_indexes() {
            let endpoint = fanout
                .target_endpoint(index)
                .cloned()
                .ok_or_else(|| HostError::Contract("target index".into()))?;
            let to = member_of(&endpoint)?;
            if !self.wire_notes {
                fanout.mark_attempt_started_at(index, now_ms)?;
                self.engine.put_outbound_fanout(fanout)?;
            }
            if to == self.id {
                continue;
            }
            wire.send(&self.id, &to, &fanout.request().message);
            sent += 1;
        }
        Ok(sent)
    }

    /// The group message `id` is owed to nobody who could take it: it counts
    /// as taken. For a commit that means it is confirmed: there is nobody who
    /// could have chosen another branch.
    pub fn settle_unowed(&mut self, id: &MessageId, now_ms: u64) -> Result<Acked> {
        let Some(fanout) = self.storage.outbound_fanout(id)? else {
            return Ok(Acked::Unknown);
        };
        let Some(to) = fanout
            .outstanding_target_indexes()
            .first()
            .and_then(|i| fanout.target_endpoint(*i))
            .cloned()
        else {
            return Ok(Acked::Unknown);
        };
        let to = member_of(&to)?;
        // the engine accepts no target that was never attempted
        self.note_attempt(id, &to, now_ms)?;
        self.ack_target(id, &to)
    }

    /// The group messages only this device itself stands in for.
    pub fn unowed(&self) -> Result<Vec<MessageId>> {
        let me = endpoint_for(&self.id);
        Ok(self
            .engine
            .outbound_fanouts()?
            .iter()
            .filter(|f| f.target_index_of(&me).is_some())
            .map(|f| f.message_id().clone())
            .collect())
    }

    /// H2: `from` ACKed the frame `id`. The first ACK of a commit confirms
    /// it; then the Welcomes it owes are delivered.
    pub fn on_ack(&mut self, id: &MessageId, from: &MemberId, wire: &mut dyn Wire) -> Result<()> {
        if self.ack_target(id, from)? == Acked::Confirmed {
            self.deliver_owed_welcomes(wire)?;
        }
        Ok(())
    }

    /// H2 without the Welcome delivery: records `from`'s ACK (DELIVERED) of
    /// `id` and confirms a pending commit on its first ACK. The caller then
    /// delivers the owed Welcomes ([`Self::deliver_owed_welcomes`]); a crash
    /// in between leaves them owed, and H4 delivers them at restart.
    pub fn ack_target(&mut self, id: &MessageId, from: &MemberId) -> Result<Acked> {
        let Some(mut fanout) = self.storage.outbound_fanout(id)? else {
            return Ok(Acked::Unknown); // already finished: a duplicate ACK
        };
        let Some(index) = fanout.target_index_of(&endpoint_for(from)) else {
            return Ok(Acked::Unknown);
        };
        fanout.mark_target_accepted(index)?;
        if fanout.queued_intent_id().is_some()
            && matches!(fanout.mls_state(), FanoutMlsState::NotApplicable)
        {
            // Standalone regenerated message: the ACK is saved before its
            // queued intent is retired (group evolutions are retired by the
            // confirmation below).
            self.engine.put_outbound_fanout(&fanout)?;
            self.retire_intent_if_resolved(&fanout)?;
        }
        let mut acked = Acked::Recorded;
        match fanout.mls_state() {
            FanoutMlsState::Pending(pending) => {
                self.engine.confirm_published_fanout(pending, &mut fanout)?;
                acked = Acked::Confirmed;
            }
            _ => self.engine.put_outbound_fanout(&fanout)?,
        }
        self.finish_if_done(&fanout)?;
        Ok(acked)
    }

    /// Retires the queued intent a regenerated message's fanout names once
    /// the message is resolved: a recipient accepted it, or no target is
    /// left (every one refused for good). As MDK's own session does
    /// (`retire_drained_queued_intent`, mdk#2332), this is idempotent: the
    /// engine may have deleted the intent already -- applying the local
    /// member's removal deletes every queued intent of the group but keeps
    /// the fanouts (V9, V1 run 13) -- and a restart after the ACK was saved
    /// but before the intent was retired retires it in [`Self::resume`].
    fn retire_intent_if_resolved(&mut self, fanout: &OutboundFanout) -> Result<()> {
        let (Some(gid), Some(intent)) = (fanout.group_id(), fanout.queued_intent_id()) else {
            return Ok(());
        };
        if !matches!(fanout.mls_state(), FanoutMlsState::NotApplicable) {
            return Ok(());
        }
        let accepted = fanout
            .target_statuses()
            .iter()
            .any(|s| matches!(s, FanoutTargetStatus::Accepted));
        if !accepted && !fanout.outstanding_target_indexes().is_empty() {
            return Ok(());
        }
        let (gid, intent) = (gid.clone(), intent.clone());
        self.engine.retire_drained_queued_intent(&gid, &intent)?;
        self.frozen_intents.remove(&intent);
        Ok(())
    }

    fn finish_if_done(&mut self, fanout: &OutboundFanout) -> Result<()> {
        if fanout.outstanding_target_indexes().is_empty()
            && !matches!(fanout.mls_state(), FanoutMlsState::Pending(_))
        {
            self.engine.delete_outbound_fanout(fanout.message_id())?;
        }
        Ok(())
    }

    /// Sends the frozen bytes to `to` alone, if it is an outstanding target
    /// (a member allowed again, ADR-021 item 8). `false` when it is not.
    pub fn transmit_to(
        &mut self,
        fanout: &mut OutboundFanout,
        to: &MemberId,
        now_ms: u64,
        wire: &mut dyn Wire,
    ) -> Result<bool> {
        let Some(index) = fanout.target_index_of(&endpoint_for(to)) else {
            return Ok(false);
        };
        if !fanout.outstanding_target_indexes().contains(&index) {
            return Ok(false);
        }
        if !self.wire_notes {
            fanout.mark_attempt_started_at(index, now_ms)?;
            self.engine.put_outbound_fanout(fanout)?;
        }
        wire.send(&self.id, to, &fanout.request().message);
        Ok(true)
    }

    /// Our own transport policy refuses `to` (I2CP `MessageStatus` 5): a
    /// commit's target is paused, an application message's target ends
    /// (ADR-021 item 8).
    pub fn refuse_target(&mut self, id: &MessageId, to: &MemberId) -> Result<Refusal> {
        let Some(mut fanout) = self.storage.outbound_fanout(id)? else {
            return Ok(Refusal::Unknown);
        };
        let Some(index) = fanout.target_index_of(&endpoint_for(to)) else {
            return Ok(Refusal::Unknown);
        };
        if !fanout.outstanding_target_indexes().contains(&index) {
            return Ok(Refusal::Unknown);
        }
        if fanout.pending_kind().is_some() {
            return Ok(Refusal::Paused);
        }
        fanout.mark_target_failed(index)?;
        self.engine.put_outbound_fanout(&fanout)?;
        self.retire_intent_if_resolved(&fanout)?;
        let reached_none = fanout.outstanding_target_indexes().is_empty()
            && !fanout
                .target_statuses()
                .iter()
                .any(|s| matches!(s, FanoutTargetStatus::Accepted));
        self.finish_if_done(&fanout)?;
        Ok(Refusal::Closed { reached_none })
    }

    /// An application message's target ends without an acceptance: the
    /// member will never read this copy of it, left the group, or was
    /// passed over for good. `false` when it is not outstanding, or not an
    /// application message's (a commit stays owed).
    pub fn fail_target(&mut self, id: &MessageId, to: &MemberId) -> Result<bool> {
        let Some(mut fanout) = self.storage.outbound_fanout(id)? else {
            return Ok(false);
        };
        let Some(index) = fanout.target_index_of(&endpoint_for(to)) else {
            return Ok(false);
        };
        if fanout.application_message().is_none()
            || !fanout.outstanding_target_indexes().contains(&index)
        {
            return Ok(false);
        }
        fanout.mark_target_failed(index)?;
        self.engine.put_outbound_fanout(&fanout)?;
        self.retire_intent_if_resolved(&fanout)?;
        self.finish_if_done(&fanout)?;
        Ok(true)
    }

    /// The own application message `id` left for nobody and never will: the
    /// engine counts it no more when it compares branches of the group, as no
    /// other member can (Phase 5 patch 2). Its place in this device's sender
    /// ratchet stays used.
    pub fn forget_unsent(&mut self, id: &MessageId) -> Result<()> {
        if self.storage.get_message(id).is_ok() {
            self.storage
                .update_message_state(id, cgka_traits::message::MessageState::Failed)?;
        }
        Ok(())
    }

    /// Persists one more attempt to `to` (a retry; the first attempt is
    /// recorded by [`Self::transmit`]). `false` when the fanout or the target
    /// no longer waits for it.
    pub fn note_attempt(&mut self, id: &MessageId, to: &MemberId, now_ms: u64) -> Result<bool> {
        let Some(mut fanout) = self.storage.outbound_fanout(id)? else {
            return Ok(false);
        };
        let Some(index) = fanout.target_index_of(&endpoint_for(to)) else {
            return Ok(false);
        };
        if !fanout.outstanding_target_indexes().contains(&index) {
            return Ok(false);
        }
        fanout.mark_attempt_started_at(index, now_ms)?;
        self.engine.put_outbound_fanout(&fanout)?;
        Ok(true)
    }

    /// Gives up the secondary targets `members` of a fanout that already
    /// met its quorum (p3-binding §6: after `sync_window`, or when the
    /// member left the group). Returns how many were abandoned; a fanout
    /// still pending or below quorum is left alone (engine invariant).
    pub fn abandon_targets(&mut self, id: &MessageId, members: &[MemberId]) -> Result<usize> {
        let Some(mut fanout) = self.storage.outbound_fanout(id)? else {
            return Ok(0);
        };
        let indices: Vec<usize> = members
            .iter()
            .filter_map(|m| fanout.target_index_of(&endpoint_for(m)))
            .collect();
        if indices.is_empty() || fanout.abandon_secondary_targets(&indices).is_err() {
            return Ok(0);
        }
        let n = indices.len();
        self.engine.put_outbound_fanout(&fanout)?;
        self.finish_if_done(&fanout)?;
        Ok(n)
    }

    /// Sends every Welcome the engine says is owed (confirmed founding or
    /// invite). Idempotent: the invitee treats a repeat as a duplicate.
    pub fn deliver_owed_welcomes(&mut self, wire: &mut dyn Wire) -> Result<usize> {
        let owed = self.engine.outstanding_sent_welcomes()?;
        for (_, msg) in &owed {
            let TransportEnvelope::Welcome { recipient } = &msg.envelope else {
                return Err(HostError::Contract("owed Welcome without recipient".into()));
            };
            wire.send(&self.id, recipient, msg);
        }
        Ok(owed.len())
    }

    /// The invitee persisted the Welcome `id`. `false` when the engine owes
    /// it no longer: its invite commit lost to another branch (the engine
    /// holds the Welcome and owes it again if that branch is selected
    /// again), or it was withdrawn or already marked.
    pub fn on_welcome_ack(&mut self, id: &MessageId) -> Result<bool> {
        match self.engine.mark_sent_welcome_delivered(id) {
            Ok(()) => Ok(true),
            Err(e) => {
                let owed = self
                    .engine
                    .outstanding_sent_welcomes()?
                    .iter()
                    .any(|(_, m)| &m.id == id);
                if owed { Err(e.into()) } else { Ok(false) }
            }
        }
    }

    /// H3: hand one received frame to the engine.
    pub fn receive(&mut self, msg: TransportMessage) -> Result<Received> {
        match &msg.envelope {
            TransportEnvelope::Welcome { recipient } => {
                if recipient != &self.id {
                    return Ok(Received::Ingested(IngestOutcome::Ignored {
                        category: cgka_traits::ingest::InputRejectionCategory::WrongRecipient,
                    }));
                }
                let peeled = crate::unseal_welcome(&msg);
                let id = msg.id.clone();
                match self.engine.join_welcome(msg, peeled) {
                    Ok(gid) => Ok(Received::Joined(gid)),
                    Err(e) => {
                        // A replacement Welcome for a held copy is kept as
                        // a rejoin offer (and refused to the caller); a
                        // repeat of a Welcome this device already joined
                        // from is a duplicate; anything else is an error.
                        if let Some(offer) = self
                            .engine
                            .stored_rejoin_welcomes()?
                            .into_iter()
                            .find(|w| w.message_id == id)
                        {
                            Ok(Received::RejoinOffered(offer.group_id))
                        } else if self.storage.get_message(&id).is_ok() {
                            Ok(Received::DuplicateWelcome)
                        } else {
                            Err(e.into())
                        }
                    }
                }
            }
            TransportEnvelope::GroupMessage { .. } => {
                Ok(Received::Ingested(self.engine.ingest(msg)?))
            }
        }
    }

    /// H3: project the engine's durable pending application events through
    /// `sink` (which must be idempotent by message id and commit before it
    /// returns), then delete them from the engine outbox.
    pub fn project(
        &mut self,
        mut sink: impl FnMut(&GroupEvent) -> std::result::Result<(), String>,
    ) -> Result<usize> {
        let events = self.storage.list_pending_application_events()?;
        let mut ids = Vec::with_capacity(events.len());
        for event in &events {
            sink(event).map_err(HostError::Storage)?;
            // The engine's durable outbox holds these two kinds, keyed by the
            // message id and the Welcome id.
            match event {
                GroupEvent::MessageReceived { message_id, .. } => ids.push(message_id.clone()),
                GroupEvent::GroupJoined { via_welcome, .. } => ids.push(via_welcome.clone()),
                _ => {}
            }
        }
        if !ids.is_empty() {
            self.storage.delete_pending_application_events(&ids)?;
        }
        Ok(events.len())
    }

    /// H4, second half: re-send every frozen fanout's outstanding targets
    /// with its frozen bytes, then the owed Welcomes. A target that was
    /// attempted before is not marked again: the attempt is noted when it is
    /// made ([`Self::note_attempt`]).
    pub fn resume(&mut self, now_ms: u64, wire: &mut dyn Wire) -> Result<usize> {
        self.resume_to(None, now_ms, wire)
    }

    /// [`Self::resume`] for what `only` waits for, or everybody.
    pub fn resume_to(
        &mut self,
        only: Option<&MemberId>,
        now_ms: u64,
        wire: &mut dyn Wire,
    ) -> Result<usize> {
        let mut sent = 0;
        for mut fanout in self.engine.outbound_fanouts()? {
            if only.is_none() {
                self.retire_intent_if_resolved(&fanout)?;
            }
            let mut marked = false;
            for index in fanout.outstanding_target_indexes() {
                let Some(endpoint) = fanout.target_endpoint(index).cloned() else {
                    continue;
                };
                let to = member_of(&endpoint)?;
                if only.is_some_and(|m| m != &to) {
                    continue;
                }
                if !self.wire_notes && fanout.target_attempt_count(index) == 0 {
                    fanout.mark_attempt_started_at(index, now_ms)?;
                    marked = true;
                }
            }
            if marked {
                self.engine.put_outbound_fanout(&fanout)?;
            }
            for index in fanout.outstanding_target_indexes() {
                let Some(endpoint) = fanout.target_endpoint(index) else {
                    continue;
                };
                let to = member_of(endpoint)?;
                if to != self.id && only.is_none_or(|m| m == &to) {
                    wire.send(&self.id, &to, &fanout.request().message);
                    sent += 1;
                }
            }
        }
        for (_, msg) in self.engine.outstanding_sent_welcomes()? {
            let TransportEnvelope::Welcome { recipient } = &msg.envelope else {
                return Err(HostError::Contract("owed Welcome without recipient".into()));
            };
            if only.is_none_or(|m| m == recipient) {
                wire.send(&self.id, recipient, &msg);
                sent += 1;
            }
        }
        Ok(sent)
    }

    /// The frozen bytes of the group message `id`, while somebody is owed it.
    pub fn frozen_message(&self, id: &MessageId) -> Result<Option<TransportMessage>> {
        Ok(self
            .storage
            .outbound_fanout(id)?
            .map(|f| f.request().message.clone()))
    }

    /// Takes the entry `intent` out of the engine's queue: nothing was made
    /// of it. `false`: something was, or it is not there.
    pub fn withdraw_intent(&mut self, gid: &GroupId, intent: &MessageId) -> Result<bool> {
        if self.frozen_intents.contains(intent)
            || !self.engine.is_queued_outbound_intent(gid, intent)?
            || self
                .engine
                .outbound_fanouts_for_group(gid)?
                .iter()
                .any(|f| f.queued_intent_id() == Some(intent))
        {
            return Ok(false);
        }
        self.engine.retire_drained_queued_intent(gid, intent)?;
        Ok(true)
    }

    /// The invitee will never join from the Welcome `id`: it is not owed any
    /// more.
    pub fn withdraw_welcome(&mut self, id: &MessageId) -> Result<()> {
        self.engine.withdraw_sent_welcome(id)?;
        Ok(())
    }

    /// Prepares and freezes an app message (H1) without sending it.
    /// `created_at` is fixed by the caller when the user sends, so a re-send
    /// of the same logical message has the same app event id (returned).
    /// The fanout is `None` when the engine queued the message behind a
    /// pending convergence: the engine keeps the intent durably and
    /// releases it from [`Self::advance`], which freezes and sends it.
    pub fn stage_app(
        &mut self,
        gid: &GroupId,
        created_at: u64,
        content: &str,
        now_ms: u64,
    ) -> Result<(Option<OutboundFanout>, String)> {
        let event = cgka_traits::app_event::MarmotAppEvent::new(
            hex::encode(self.id.as_slice()),
            created_at,
            cgka_traits::app_event::MARMOT_APP_EVENT_KIND_CHAT,
            vec![],
            content.to_owned(),
        );
        self.stage_app_event(gid, &event, now_ms)
    }

    /// [`Self::stage_app`] for any Marmot app event of this account (chat,
    /// profile update, INIM's kind-30078 payloads).
    pub fn stage_app_event(
        &mut self,
        gid: &GroupId,
        event: &cgka_traits::app_event::MarmotAppEvent,
        now_ms: u64,
    ) -> Result<(Option<OutboundFanout>, String)> {
        let app_event_id = event.id.clone();
        let payload = event
            .encode()
            .map_err(|e| HostError::Contract(e.to_string()))?;
        let result = self.engine.send(SendIntent::AppMessage {
            group_id: gid.clone(),
            payload,
            expected_epoch: None,
            only_to_members: None,
        })?;
        let fanout = self.freeze_result(gid, result, now_ms)?;
        Ok((fanout, app_event_id))
    }

    /// Sends an app message: [`Self::stage_app`] then transmit. Returns the
    /// transport id (`None` while queued) and the app event id.
    pub fn send_app(
        &mut self,
        gid: &GroupId,
        created_at: u64,
        content: &str,
        now_ms: u64,
        wire: &mut dyn Wire,
    ) -> Result<(Option<MessageId>, String)> {
        let (fanout, app_event_id) = self.stage_app(gid, created_at, content, now_ms)?;
        let id = match fanout {
            Some(mut fanout) => {
                self.transmit(&mut fanout, now_ms, wire)?;
                Some(fanout.message_id().clone())
            }
            None => None,
        };
        Ok((id, app_event_id))
    }

    /// Prepares and freezes one group-evolution intent (H1) without
    /// sending it. Returns the frozen fanout, or `None` when the engine
    /// queued the intent (it is released by [`Self::advance`]).
    pub fn stage_commit(
        &mut self,
        gid: &GroupId,
        intent: SendIntent,
        now_ms: u64,
    ) -> Result<Option<OutboundFanout>> {
        let result = self.engine.send(intent)?;
        self.freeze_result(gid, result, now_ms)
    }

    /// H1 for what `engine.send` returned: freezes a commit (with its
    /// Welcomes) or an app message; `None` when the engine queued it.
    pub fn freeze_result(
        &mut self,
        gid: &GroupId,
        result: SendResult,
        now_ms: u64,
    ) -> Result<Option<OutboundFanout>> {
        match result {
            SendResult::GroupEvolution {
                msg,
                welcomes,
                pending,
            } => {
                let fanout = if welcomes.is_empty() {
                    self.freeze_group(gid, msg, Some(pending), None, now_ms)?
                } else {
                    self.freeze_invite(gid, msg, pending, &welcomes, now_ms)?
                };
                Ok(Some(fanout))
            }
            SendResult::ApplicationMessage {
                msg,
                group_id,
                app_event_id,
                source_epoch,
                retention,
                authority,
            } => {
                let app = OutboundApplicationMessage {
                    group_id,
                    app_event_id,
                    source_epoch,
                    retention,
                    authority,
                };
                // A message regenerated from a queued intent names that
                // intent in its fanout; the first ACK retires the intent.
                let intent = self
                    .engine
                    .regenerated_queued_intent_for_message(&msg.id)
                    .map(|(_, intent)| intent);
                let request = self.group_request(gid, msg)?;
                let mut fanout = OutboundFanout::stage(request, None, Some(gid.clone()), now_ms)?;
                fanout.set_application_message(app)?;
                if let Some(intent) = intent.clone() {
                    fanout.set_queued_intent(intent)?;
                }
                self.engine.put_outbound_fanout(&fanout)?;
                self.settle_own(fanout.message_id())?;
                self.frozen_intents.extend(intent);
                let frozen = self.describe(&fanout)?;
                self.frozen.extend(frozen);
                Ok(Some(fanout))
            }
            SendResult::Queued { .. } | SendResult::NoChange { .. } => Ok(None),
            other => Err(HostError::Contract(format!(
                "unexpected send result {other:?}"
            ))),
        }
    }

    /// An own application message is done with as soon as it is frozen: the
    /// engine keeps it as it keeps one of another member that was read. It
    /// weighs as much when branches are compared, and its place in the sender
    /// ratchet stays used. As `Sent`, the state it is made in, it makes the
    /// engine read through every own message of the last epochs at each step
    /// ("something may have to be settled"), so a long conversation gets
    /// slower with each message (Phase 5 patch 2).
    fn settle_own(&mut self, id: &MessageId) -> Result<()> {
        use cgka_traits::message::MessageState;
        if self.storage.get_message(id)?.state == MessageState::Sent {
            self.storage
                .update_message_state(id, MessageState::Processed)?;
        }
        Ok(())
    }

    /// Commit = stage (H1) + transmit.
    pub fn commit(
        &mut self,
        gid: &GroupId,
        intent: SendIntent,
        now_ms: u64,
        wire: &mut dyn Wire,
    ) -> Result<Option<MessageId>> {
        match self.stage_commit(gid, intent, now_ms)? {
            Some(mut fanout) => {
                self.transmit(&mut fanout, now_ms, wire)?;
                Ok(Some(fanout.message_id().clone()))
            }
            None => Ok(None),
        }
    }

    /// One scheduler tick for `gid` (H5): advance convergence, freeze and
    /// send what the engine releases (queued intents, automatic commits and
    /// proposals), and return when the engine needs the next tick.
    ///
    /// `None` means idle. The engine bounds each call's background work
    /// (500 ms of the monotonic clock), so a call can return before the work
    /// is done: the wakeup stays armed while a convergence cutoff is pending,
    /// queued intents remain, a SelfRemove auto-commit is scheduled, a leave
    /// step is owed, or the engine scheduled the group again during this call
    /// (a slice that ran out of its budget, for example over retained
    /// deferred rows after a rejoin; p3-results finding 14) — the engine's own
    /// scheduler duties.
    pub fn advance(
        &mut self,
        gid: &GroupId,
        now_ms: u64,
        wire: &mut dyn Wire,
    ) -> Result<Option<u64>> {
        self.collect_pending_groups(gid);
        for result in self.engine.advance_convergence(gid)? {
            if let Some(mut fanout) = self.freeze_result(gid, result, now_ms)? {
                self.transmit(&mut fanout, now_ms, wire)?;
            }
        }
        self.publish_automatic(now_ms, wire)?;
        // Drained before the call, the engine's pending set may hold `gid`
        // again now: left there, nothing would wake it.
        let again = self.collect_pending_groups(gid);
        let mut wake = self.next_wake(gid)?;
        if (wake.is_none() || self.only_polls) && !again && self.weigh_again(gid)? {
            wake = self.next_wake(gid)?;
        }
        // a slice that ran out of its budget gets on
        self.only_polls &= !again;
        Ok(if again {
            Some(wake.map_or(QUEUE_POLL_MS, |w| w.min(QUEUE_POLL_MS)))
        } else {
            wake
        })
    }

    /// Has the engine weigh the branches of `gid` once more, if one it parked
    /// goes further than the one it is on. Returns whether it is to.
    ///
    /// A device that is some changes behind weighs them all in one go, from
    /// the oldest rival it still keeps on: messages of the past the branches
    /// have in common count too, but only while they are within five epochs
    /// of a branch's tip. So the shorter branch can win by messages both
    /// have, while everybody who weighs from nearby is on the longer; and
    /// nothing opens the question again until somebody changes the group.
    /// From the tip it is on now there are no such messages: each fork is
    /// decided by what came after it (p5-results, finding 13 of patch 2).
    ///
    /// Once for each state of affairs: a branch that is longer and lost for a
    /// good reason stays lost.
    fn weigh_again(&mut self, gid: &GroupId) -> Result<bool> {
        use cgka_engine::convergence::V1_MAX_REWIND_COMMITS;
        use cgka_traits::message::{MessageState, StoredMessagePayload};
        use sha2::{Digest, Sha256};
        let Ok(tip) = self.engine.epoch(gid) else {
            return Ok(false);
        };
        let parked = self.storage.list_openmls_messages_in_states(
            gid,
            &[MessageState::ConvergenceDeferred],
            EpochId(tip.0.saturating_sub(V1_MAX_REWIND_COMMITS)),
            OpenMlsContentFilter::Commits,
        )?;
        if !parked.iter().any(|r| r.epoch >= tip) {
            return Ok(false);
        }
        let mut state = Sha256::new();
        state.update(gid.as_slice());
        state.update(tip.0.to_be_bytes());
        for r in &parked {
            state.update(Sha256::digest(r.id.as_slice()));
        }
        if !self.weighed.insert(state.finalize().into()) {
            return Ok(false);
        }
        // One commit that is to be tried again opens the question; the engine
        // takes the others in by itself. Not one of my own: the engine knows
        // those by the state it put them in.
        for r in parked.iter().rev() {
            let own = StoredMessagePayload::decode(&r.payload)
                .map_or(true, |p| p.own_commit_stamp().is_some());
            if !own {
                self.storage
                    .update_message_state(&r.id, MessageState::Retryable)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// How often the branches of a group were weighed once more, since the
    /// host was opened ([`Self::advance`] does it by itself).
    pub fn weighed_again(&self) -> usize {
        self.weighed.len()
    }

    /// Moves the engine's pending groups into [`Self::take_pending_groups`],
    /// except `gid`; returns whether the engine had `gid` among them.
    fn collect_pending_groups(&mut self, gid: &GroupId) -> bool {
        let mut own = false;
        for other in self.engine.drain_pending_convergence_groups() {
            if &other == gid {
                own = true;
            } else if !self.pending_groups.contains(&other) {
                self.pending_groups.push(other);
            }
        }
        self.pending_groups.retain(|g| g != gid);
        own
    }

    /// Commits and proposals the engine produced by itself (lifecycle
    /// repair, SelfRemove auto-commits): frozen and sent like the host's own.
    fn publish_automatic(&mut self, now_ms: u64, wire: &mut dyn Wire) -> Result<()> {
        for auto in self.engine.drain_auto_publish() {
            let gid = group_of(&auto.msg)?;
            let mut fanout = if auto.welcomes.is_empty() {
                self.freeze_group(&gid, auto.msg, Some(auto.pending), None, now_ms)?
            } else {
                self.freeze_invite(&gid, auto.msg, auto.pending, &auto.welcomes, now_ms)?
            };
            self.transmit(&mut fanout, now_ms, wire)?;
        }
        for msg in self.engine.drain_auto_proposals() {
            let gid = group_of(&msg)?;
            let mut fanout = self.freeze_group(&gid, msg, None, None, now_ms)?;
            self.transmit(&mut fanout, now_ms, wire)?;
        }
        Ok(())
    }

    /// Milliseconds until `gid` needs the next [`Self::advance`]; `None` when
    /// idle.
    pub fn next_wake(&mut self, gid: &GroupId) -> Result<Option<u64>> {
        let mut wake = self
            .engine
            .prepare_convergence_cutoff_delay_ms(gid)
            .map_err(|e| HostError::Contract(format!("convergence: {e}")))?;
        // The engine drains its queue only while the group is stable; a
        // change of mine that nobody took yet ends with an `ACK`, and the
        // node wakes the group then (Phase 5 patch 1: before, a node whose
        // contact was away woke five times a second for days).
        let to_drain = self
            .engine
            .epoch_state(gid)
            .is_none_or(|s| !s.is_resolving_local_publish())
            && self
                .storage
                .list_queued_outbound_intents(gid)?
                .iter()
                .any(|q| !self.frozen_intents.contains(&q.id));
        let polls = to_drain || self.engine.has_pending_convergence_inputs(gid)?;
        let before = wake;
        let mut arm = |ms: u64| wake = Some(wake.map_or(ms, |w| w.min(ms)));
        if polls {
            arm(QUEUE_POLL_MS);
        }
        if let Some(ms) = self
            .engine
            .scheduled_self_remove_auto_commit_delay_ms(gid)?
        {
            arm(ms);
        }
        if self.engine.leave_redrive_owed(gid)? {
            arm(0);
        }
        self.only_polls = polls && before.is_none() && wake == Some(QUEUE_POLL_MS);
        Ok(wake)
    }

    /// Whether the last [`Self::advance`] asked for the next one for no other
    /// reason than that something is left which the engine did not settle: it
    /// may never, without something that is still to come (Phase 5 patch 2).
    pub fn only_polls(&self) -> bool {
        self.only_polls
    }

    /// Welcomes of own invites frozen since the last call.
    pub fn take_sent_welcomes(&mut self) -> Vec<SentWelcome> {
        std::mem::take(&mut self.sent_welcomes)
    }

    /// The engine's state of the stored message `id` (`Processed`: a commit
    /// on the selected branch); `None` when no row is retained.
    pub fn commit_state(
        &self,
        id: &MessageId,
    ) -> Result<Option<cgka_traits::message::MessageState>> {
        match self.storage.get_message(id) {
            Ok(record) => Ok(Some(record.state)),
            Err(cgka_traits::storage::StorageError::NotFound) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// The rejoin offers stored for `gid` (each with the token naming the
    /// local copy it would replace).
    pub fn rejoin_offers(
        &self,
        gid: &GroupId,
    ) -> Result<Vec<cgka_traits::welcome::PendingWelcome>> {
        Ok(self.engine.pending_group_rejoins_for(Some(gid))?)
    }

    /// The recipient's explicit consent to the rejoin offer `welcome_id`:
    /// the engine replaces the group's local copy with the one the offer's
    /// Welcome installs (history stays). Returns the Welcome bytes (for the
    /// caller's KeyPackage bookkeeping).
    pub fn confirm_rejoin(&mut self, gid: &GroupId, welcome_id: &MessageId) -> Result<Vec<u8>> {
        let offer = self
            .rejoin_offers(gid)?
            .into_iter()
            .find(|o| &o.message_id == welcome_id)
            .ok_or_else(|| HostError::Contract("no such rejoin offer".into()))?;
        let token = offer
            .rejoin
            .as_ref()
            .map(|r| r.local_state_token.clone())
            .ok_or_else(|| HostError::Contract("not a rejoin offer".into()))?;
        let stored = self.engine.stored_welcome(welcome_id, &token)?;
        let peeled = crate::unseal_welcome(&stored);
        self.engine
            .confirm_group_rejoin(welcome_id, &token, peeled)?;
        Ok(stored.payload)
    }

    /// Takes up the rejoin offers of groups whose copy says by now that this
    /// device was removed: the Welcome came before that change, and is joined
    /// as it would have been after it. Those that are `not_now` stay as they
    /// are. Returns each group with its Welcome's bytes, as
    /// [`Self::confirm_rejoin`] does.
    pub fn rejoin_removed(
        &mut self,
        not_now: &HashSet<MessageId>,
    ) -> Result<Vec<(GroupId, Vec<u8>)>> {
        let groups: HashMap<MessageId, GroupId> = self
            .engine
            .stored_rejoin_welcomes()?
            .into_iter()
            .map(|w| (w.message_id, w.group_id))
            .collect();
        let mut out = Vec::new();
        let mut retry = self.engine.rejoin_retry()?;
        while let Some(offer) = retry.next_offer()? {
            if not_now.contains(offer.message_id()) {
                offer.keep_pending();
                continue;
            }
            let gid = groups.get(offer.message_id()).cloned();
            let welcome = offer.welcome().payload.clone();
            let peeled = crate::unseal_welcome(offer.welcome());
            if offer.apply(Ok(peeled))?
                && let Some(gid) = gid
            {
                out.push((gid, welcome));
            }
        }
        Ok(out)
    }

    /// The engine tries what it cannot open once for each state of the group
    /// and of its branches. The message `wire_id` it is to try again the next
    /// time it works on its group, as if it had not. `false`: it does not
    /// keep it.
    pub fn try_again(&mut self, wire_id: &[u8]) -> Result<bool> {
        use cgka_traits::message::MessageState;
        match self.storage.get_message(&MessageId::new(wire_id.to_vec())) {
            Ok(mut record) if record.state == MessageState::PeelDeferred => {
                if let Some(tried) = record.deferred_peel.as_mut()
                    && tried.last_context_fingerprint.take().is_some()
                {
                    self.storage.put_message(&record)?;
                }
                Ok(true)
            }
            Ok(_) | Err(cgka_traits::storage::StorageError::NotFound) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Groups the engine asked to be scheduled (besides the one advanced).
    pub fn take_pending_groups(&mut self) -> Vec<GroupId> {
        std::mem::take(&mut self.pending_groups)
    }

    pub fn exporter(&self, gid: &GroupId) -> Result<Vec<u8>> {
        let ctx = self.engine.group_context(gid)?;
        ctx.exporter_secret("marmot/group-event", 32)
            .map(|s| s.as_slice().to_vec())
            .ok_or_else(|| HostError::Contract("no exporter secret".into()))
    }
}

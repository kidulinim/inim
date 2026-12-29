//! What became of every message (Phase 5 patch 1; ADR-021 items 3, 5 and
//! 11, `docs/plans/p5-plan.md`).
//!
//! **"Delivered" is said by whoever stored the message.** The receiver of an
//! `EVENT` answers with what it did with it ([`Node::verdict`]): stored, held
//! unopened, or never to be read. Until this patch it said "delivered" of
//! everything its engine had taken in, also of what the engine could not
//! read any more.
//!
//! **What a member could not read is encrypted again**, the same message
//! (its app event id) in the group's present epoch, for the whole group: the
//! others know it already, and members that hold different messages may
//! choose different branches (ADR-022). After [`MAX_ENCRYPTIONS`] it has
//! failed, and the user is told why.
//!
//! **A message is stored before the engine gets it.** One the engine cannot
//! take yet waits in its row (`messages.pending`) and goes in order, among
//! the changes of its group (patch 2, `changes.rs`). So does one that could
//! not leave for anybody now: it is not encrypted yet, and can be withdrawn.
//!
//! **A message of a branch that lost** goes again by itself (patch 2).

use inim_mls::cgka_traits::engine::{SendIntent, SendResult};
use inim_mls::cgka_traits::error::EngineError;
use inim_mls::cgka_traits::ingest::IngestOutcome;
use inim_mls::cgka_traits::message::MessageState as EngineMessageState;
use inim_mls::cgka_traits::storage::{
    CommittedRosterStorage, OutboundFanoutStorage, OutboundIntentStorage, QueuedOutboundIntent,
};
use inim_mls::cgka_traits::types::{GroupId, MessageId};
use inim_mls::cgka_traits::{FanoutTargetStatus, app_event::MarmotAppEvent};
use inim_mls::host::{HostError, Received};
use inim_wire::contact::{D_TAG_CARD_UPDATE, D_TAG_ROTATE};
use inim_wire::read::D_TAG_READ;
use inim_wire::stream::D_TAG_STREAM_KEY;
use inim_wire::{AckEntry, AckLevel, frame_id_of};

use super::*;
use crate::db::{Fate, OwnEvent, PendingRow};
use crate::link::Order;
use crate::{HELD_GRACE_MS, MAX_ENCRYPTIONS, PAST_EPOCHS, RESEND_LOST_MS, SWEEP_MS};

/// Frames of peers held unopened that this node keeps in mind; beyond them
/// a peer's next question is answered from the engine's record.
const MAX_HELD: usize = 4_096;

/// How far a message got at one recipient (spec §8.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DeliveryState {
    /// Stored here, not sent yet.
    Queued,
    /// It left, and nothing came back so far.
    Sent,
    /// The recipient holds it and cannot read it yet (it lacks a change of
    /// the group).
    Received,
    /// The recipient stored it.
    Delivered,
    /// The recipient says that it was read (Phase 5 patch P5.5): only one that
    /// tells it, and only while I tell it too.
    Read,
    /// It will not get there; see the reason.
    Failed,
}

/// A message at one recipient ([`Node::deliveries`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub npub: Npub,
    pub state: DeliveryState,
    /// For [`DeliveryState::Failed`]: `unreadable` (encrypted
    /// [`MAX_ENCRYPTIONS`] times in vain), `left` (the recipient is no longer
    /// in the group), `not_a_member` (I am not, or this one says so:
    /// [`crate::RiftKind::Removed`]), `expired` (14 days after the
    /// first member had it, or after it was to be encrypted again),
    /// `access_revoked` (I revoked the contact), `superseded` (it was sent on
    /// a branch of the group that lost), `new_members` (it was to be
    /// encrypted again, and the group has members it was not written for),
    /// `not_joined` (the recipient could not join from its invitation),
    /// `not_removed` (I wrote it after I asked to remove somebody who is
    /// still in the group: the removal failed),
    /// `cancelled` (I withdrew it), `engine_refused`, `conversation_closed`
    /// (the contact was added again, and this was its conversation before).
    pub reason: Option<String>,
    /// When it got there, or was said to be read, in seconds.
    pub at: u64,
}

/// What [`Node::cancel_message`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Withdrawn {
    /// Nobody has it, and nobody will: it is forgotten.
    pub gone: bool,
    /// It had left for them: they may have it.
    pub maybe: Vec<Npub>,
    /// They have it.
    pub has: Vec<Npub>,
}

/// A peer's frame held unopened.
struct HeldIn {
    wire: [u8; 32],
    group: Vec<u8>,
    /// Who sent it, and is to be told.
    peers: BTreeSet<Npub>,
}

/// What the node keeps in memory for this module.
#[derive(Default)]
pub(super) struct Deliveries {
    /// Groups with own messages the engine has yet to get.
    outbox: BTreeSet<Vec<u8>>,
    /// Groups to look at now: what they have there, and what the engine
    /// queued.
    outbox_go: BTreeSet<Vec<u8>>,
    /// Frames held unopened, by their id.
    held: BTreeMap<[u8; 16], HeldIn>,
    /// Groups whose held frames may have been opened.
    held_due: BTreeSet<Vec<u8>>,
    /// Groups whose epoch or branch changed here.
    moved: BTreeSet<Vec<u8>>,
    /// MLS ids of application messages that opened to nothing a message can
    /// be (since the last look).
    pub(super) bad: BTreeSet<Vec<u8>>,
    /// A recipient on my branch and epoch holds a message of mine: the epoch
    /// and since when.
    holding: BTreeMap<(Npub, [u8; 32]), (u64, u64)>,
    /// Groups with own messages of a branch that lost, just marked so.
    lost: BTreeSet<Vec<u8>>,
    /// When they go again.
    lost_at: BTreeMap<Vec<u8>, u64>,
    /// Groups whose members may have changed: whom nothing is owed any more.
    left_due: BTreeSet<Vec<u8>>,
    /// The next look for what waited too long.
    sweep_at: u64,
    /// For a test: messages of a lost branch stay where they are.
    #[cfg(feature = "sim")]
    keep_lost: bool,
}

impl Deliveries {
    pub(super) fn wake(&self) -> Option<u64> {
        self.lost_at.values().min().copied()
    }
}

/// What became of handing a stored message or change to the engine.
pub(super) enum Handed {
    /// The engine has it.
    Over,
    /// Not now: it stays stored, in its place, and so do those behind it.
    Later,
    Refused(NodeError),
}

impl Node {
    // ------------------------------------------------------- the receiver

    /// What this device did with the group message `wire`; `received`: what
    /// the engine said of it just now, if it was asked.
    fn verdict(&self, wire: &[u8; 32], received: Option<&Received>) -> Result<AckLevel> {
        let outcome = match received {
            Some(Received::Ingested(o)) => Some(o),
            // Welcomes: taken, known, or kept as an offer
            Some(_) => return Ok(AckLevel::Delivered),
            None => None,
        };
        if self.db.received_under(wire)? {
            return Ok(AckLevel::Delivered);
        }
        let waits = |s: Option<EngineMessageState>| {
            matches!(
                s,
                Some(
                    EngineMessageState::Created
                        | EngineMessageState::Retryable
                        | EngineMessageState::PeelDeferred
                        | EngineMessageState::ConvergenceDeferred
                )
            )
        };
        if let Some(o) = self.host.opened(wire) {
            if !o.app {
                // a commit or a proposal: the engine has it, whatever comes
                // of it; its sender owes nothing more
                return Ok(AckLevel::Delivered);
            }
            if self.db.received_content(&o.content)? {
                return Ok(AckLevel::Delivered);
            }
            if self.deliveries.bad.contains(&o.content[..]) {
                return Ok(AckLevel::Unreadable);
            }
            let state = self
                .host
                .commit_state(&MessageId::new(o.content.to_vec()))?;
            return Ok(match state {
                // read, and on its way to the database
                Some(EngineMessageState::Processed) => AckLevel::Received,
                s if waits(s) => AckLevel::Received,
                Some(_) => AckLevel::Unreadable,
                None if matches!(outcome, Some(IngestOutcome::Buffered { .. })) => {
                    AckLevel::Received
                }
                None => AckLevel::Unreadable,
            });
        }
        if waits(self.host.commit_state(&MessageId::new(wire.to_vec()))?) {
            return Ok(AckLevel::Received);
        }
        Ok(match outcome {
            Some(
                IngestOutcome::TransportDeferred { .. }
                | IngestOutcome::Buffered { .. }
                // kept for when the copy is repaired or replaced
                | IngestOutcome::LocalState { .. },
            ) => AckLevel::Received,
            // Taken in by an earlier run that ended before it noted what
            // became of it: the sender encrypts it again, and a message
            // stored already is stored once.
            _ => AckLevel::Unreadable,
        })
    }

    /// Answers `peer`'s frame `id`, the group message `wire` of `group`.
    /// `log`: its bytes, if they are to be kept for others.
    #[expect(clippy::too_many_arguments, reason = "one frame, all of it")]
    pub(super) fn answer(
        &mut self,
        peer: Npub,
        id: [u8; 16],
        wire: [u8; 32],
        group: &[u8],
        log: Option<&[u8]>,
        received: &Received,
        now: u64,
    ) -> Result<()> {
        let level = self.verdict(&wire, Some(received))?;
        if let Some(body) = log {
            self.log_came(peer, &wire, group, body, level, now)?;
        }
        self.sync_knocks(Some(peer), now)?;
        let diag = self.diag(group);
        self.answered(peer, id, wire, group, level, diag, now);
        Ok(())
    }

    /// Answers a frame the engine fails at, by what it has on record.
    pub(super) fn answer_untaken(
        &mut self,
        peer: Npub,
        id: [u8; 16],
        wire: [u8; 32],
        group: &[u8],
        now: u64,
    ) -> Result<()> {
        let level = self.verdict(&wire, None)?;
        let diag = self.diag(group);
        self.answered(peer, id, wire, group, level, diag, now);
        Ok(())
    }

    #[expect(clippy::too_many_arguments, reason = "one ACK, all of it")]
    fn answered(
        &mut self,
        peer: Npub,
        id: [u8; 16],
        wire: [u8; 32],
        group: &[u8],
        level: AckLevel,
        diag: Option<(u64, [u8; 8])>,
        now: u64,
    ) {
        match level {
            AckLevel::Received => {
                self.bump("held");
                if self.deliveries.held.len() < MAX_HELD || self.deliveries.held.contains_key(&id) {
                    self.deliveries
                        .held
                        .entry(id)
                        .or_insert_with(|| HeldIn {
                            wire,
                            group: group.to_vec(),
                            peers: BTreeSet::new(),
                        })
                        .peers
                        .insert(peer);
                }
            }
            AckLevel::Delivered | AckLevel::Unreadable => {
                self.bump(if level == AckLevel::Delivered {
                    "delivered"
                } else {
                    "unreadable"
                });
                if self.log_settled(&wire, Some(level), now).is_err() {
                    // it is not passed on, no more
                    self.bump("log_failed");
                }
                self.host.forget_opened(&wire);
                self.remember_done(peer, id, level, diag, now);
            }
        }
        self.send_ack(&peer, ack_of(id, level), diag);
    }

    /// A unit of a frame this node holds unopened came again: its sender
    /// asks. `false`: no such frame is held.
    pub(super) fn held_again(&mut self, peer: Npub, id: [u8; 16], now: u64) -> Result<bool> {
        let Some(h) = self.deliveries.held.get_mut(&id) else {
            return Ok(false);
        };
        h.peers.insert(peer);
        let (wire, group) = (h.wire, h.group.clone());
        self.bump("held_asked");
        let level = self.verdict(&wire, None)?;
        if level == AckLevel::Received {
            let diag = self.diag(&group);
            self.send_ack(&peer, ack_of(id, level), diag);
        } else {
            self.settle_one(id, level, now);
        }
        Ok(true)
    }

    /// Who brought the frame `wire`, which is held.
    pub(super) fn has_brought(&self, wire: &[u8]) -> Option<Npub> {
        let id = wire.get(..16)?.try_into().ok()?;
        let h = self.deliveries.held.get::<[u8; 16]>(&id)?;
        h.peers.first().copied()
    }

    fn settle_one(&mut self, id: [u8; 16], level: AckLevel, now: u64) {
        if let Some(h) = self.deliveries.held.remove(&id) {
            let diag = self.diag(&h.group);
            for p in h.peers {
                self.answered(p, id, h.wire, &h.group, level, diag, now);
            }
        }
    }

    /// The engine worked on `group`: frames held for it may be read now.
    pub(super) fn look_at_held(&mut self, group: &[u8]) {
        if !self.deliveries.held.is_empty() || self.syncs.waits(group) {
            self.deliveries.held_due.insert(group.to_vec());
        }
    }

    /// Tells the senders of held frames what became of them.
    fn settle_held(&mut self, now: u64) -> Result<()> {
        let due = std::mem::take(&mut self.deliveries.held_due);
        if due.is_empty() {
            return Ok(());
        }
        self.log_look(&due, now)?;
        let ids: Vec<([u8; 16], [u8; 32])> = self
            .deliveries
            .held
            .iter()
            .filter(|(_, h)| due.contains(&h.group))
            .map(|(id, h)| (*id, h.wire))
            .collect();
        for (id, wire) in ids {
            let level = self.verdict(&wire, None)?;
            if level != AckLevel::Received {
                self.bump("held_settled");
                self.settle_one(id, level, now);
            }
        }
        Ok(())
    }

    // --------------------------------------------------------- the sender

    /// Stores the places of what the host froze, before any of it leaves.
    pub(super) fn record_frozen(&mut self, now: u64) -> Result<()> {
        for f in self.host.take_frozen() {
            let Ok(wire) = <[u8; 32]>::try_from(f.wire_id.as_slice()) else {
                continue;
            };
            let to: Vec<(Npub, bool)> = f
                .recipients
                .iter()
                .filter_map(npub_of)
                .map(|n| (n, false))
                .collect();
            let told = self.db.record_own_event(
                &wire,
                f.group_id.as_slice(),
                f.epoch,
                f.app_event_id.as_deref(),
                &to,
                now / 1000,
            )?;
            self.events.extend(told);
            let group = f.group_id.as_slice();
            self.log_made(
                &wire,
                group,
                f.epoch,
                f.app_event_id.is_some(),
                to.len(),
                false,
                now,
            )?;
            if f.app_event_id.is_some() {
                self.group_used(group);
            } else {
                self.change_made(f.change, f.intent.as_ref(), group, &wire, now)?;
            }
            if f.recipients.is_empty() {
                self.owed_to_nobody(f.wire_id.clone());
            }
        }
        Ok(())
    }

    /// At open: what the engine froze or queued before a crash and this
    /// database does not know of, and the messages the engine never got.
    pub(super) fn delivery_resume(&mut self, now: u64) -> Result<()> {
        for f in self.host.engine.outbound_fanouts()? {
            let known = self.db.own_event(f.message_id().as_slice())?.is_some();
            if known && f.application_message().is_some() {
                continue;
            }
            let Some(d) = self.host.describe(&f)? else {
                continue;
            };
            let Ok(wire) = <[u8; 32]>::try_from(d.wire_id.as_slice()) else {
                continue;
            };
            if d.app_event_id.is_none() {
                self.change_made(
                    d.change,
                    d.intent.as_ref(),
                    d.group_id.as_slice(),
                    &wire,
                    now,
                )?;
            }
            if known {
                continue;
            }
            let to: Vec<(Npub, bool)> = d
                .recipients
                .iter()
                .enumerate()
                .filter_map(|(i, m)| {
                    let has = f.target_status(i) == Some(FanoutTargetStatus::Accepted);
                    npub_of(m).map(|n| (n, has))
                })
                .collect();
            self.bump("event_adopted");
            let told = self.db.record_own_event(
                &wire,
                d.group_id.as_slice(),
                d.epoch,
                d.app_event_id.as_deref(),
                &to,
                now / 1000,
            )?;
            self.events.extend(told);
            let left = (0..to.len()).any(|i| f.target_attempt_count(i) > 0);
            self.log_made(
                &wire,
                d.group_id.as_slice(),
                d.epoch,
                d.app_event_id.is_some(),
                to.len(),
                left,
                now,
            )?;
        }
        for g in self.db.pending_groups()? {
            let mut queued: BTreeMap<String, MessageId> = BTreeMap::new();
            for q in self.queued_by_engine(&g)? {
                if let SendIntent::AppMessage { payload, .. } = &q.intent
                    && let Ok(ev) = MarmotAppEvent::decode(payload)
                {
                    queued.insert(ev.id, q.id);
                }
            }
            for app in self.db.all_pending(&g)? {
                if let Some(intent) = queued.get(&app) {
                    self.bump("intent_adopted");
                    self.db.set_own_queued(&g, &app, intent.as_slice())?;
                }
            }
        }
        for g in self.db.queued_groups()? {
            self.reconcile_queue(&g)?;
        }
        for g in self.db.pending_groups()? {
            self.outbox_add(&g);
        }
        self.deliveries.lost = self.db.lost_groups()?.into_iter().collect();
        self.deliveries.left_due = self.db.open_groups()?.into_iter().collect();
        Ok(())
    }

    fn queued_by_engine(&self, group: &[u8]) -> Result<Vec<QueuedOutboundIntent>> {
        Ok(self
            .host
            .storage
            .list_queued_outbound_intents(&GroupId::new(group.to_vec()))?)
    }

    /// What of `group` the engine queued and has no more, without a word
    /// (it drops the queue of a member that is removed and of a group copy
    /// that is replaced, and what it does say a crash can lose): they are
    /// handed over again.
    fn reconcile_queue(&mut self, group: &[u8]) -> Result<()> {
        let mut said = self.db.own_queued(group)?;
        said.extend(self.db.change_intents(group)?);
        if said.is_empty() {
            return Ok(());
        }
        let has = self.queued_by_engine(group)?;
        for intent in said {
            if !has.iter().any(|q| q.id.as_slice() == intent) {
                self.given_back(group, &intent)?;
            }
        }
        Ok(())
    }

    /// The engine dropped the queued `intent`: if it was a message or a
    /// change of mine, it is handed over again, and the engine then says what
    /// is wrong with it.
    pub(super) fn given_back(&mut self, group: &[u8], intent: &[u8]) -> Result<()> {
        if self.db.give_back(group, intent)? {
            self.bump("message_given_back");
            self.outbox_add(group);
        } else if !self.change_given_back(group, intent)? {
            self.bump("queued_change_refused");
        }
        Ok(())
    }

    /// Something of `group` is stored for the engine: it is looked at now.
    pub(super) fn outbox_add(&mut self, group: &[u8]) {
        self.deliveries.outbox.insert(group.to_vec());
        self.deliveries.outbox_go.insert(group.to_vec());
    }

    /// Something of `group` waits until the group changes.
    pub(super) fn wait_in_outbox(&mut self, group: &[u8]) {
        self.deliveries.outbox.insert(group.to_vec());
    }

    /// Whether anything of `group` waits for the engine.
    pub(super) fn outbox_waits(&self, group: &[u8]) -> bool {
        self.deliveries.outbox.contains(group)
    }

    /// Whether a message of `group` could not leave for anybody now: every
    /// member this device reaches has yet to take [`crate::ORDER_WINDOW`]
    /// others. It is not encrypted then: it costs nothing while it waits,
    /// however many there are, and the epoch it goes in is that of the day.
    fn held_back(&self, group: &[u8]) -> Result<bool> {
        let gid = GroupId::new(group.to_vec());
        let mut any = false;
        for n in self.host.recipients(&gid)?.iter().filter_map(npub_of) {
            if !self.dest_of.contains_key(&n)
                || self.refused.contains(&n)
                || self.has_no_copy(group, &n)
            {
                continue;
            }
            if self.link.has_room(&n, group) {
                return Ok(false);
            }
            any = true;
        }
        Ok(any)
    }

    /// The place of an own group message, for the frame layer.
    pub(super) fn order_of(&self, wire: &[u8; 32]) -> Result<Option<Order>> {
        let Some(e) = self.db.own_event(wire)? else {
            return Ok(None);
        };
        let way = match &e.app_event_id {
            Some(app) => (self.db.own_payload(&e.group_id, app, INIM_APP_KIND)?)
                .is_some_and(|p| of_the_way(&p)),
            None => false,
        };
        Ok(Some(Order {
            group: e.group_id,
            no: e.no,
            epoch: e.epoch,
            app: e.app_event_id.is_some(),
            way,
        }))
    }

    /// Stores an own message and hands it to the engine, or leaves it
    /// waiting behind those before it. The same message (its app event id)
    /// again is the same message: nothing happens. INIM's own payloads (a
    /// profile, a card) go again when asked: the group may have members that
    /// never got them.
    pub(super) fn submit(&mut self, own: &MessageRow, now: u64) -> Result<()> {
        let group = own.group_id.clone();
        // for a group that is none nothing is kept
        self.group_status(&group)?;
        let told = self.db.insert_own_pending(own, now / 1000)?;
        if told.is_none() {
            if own.kind != INIM_APP_KIND {
                self.bump("message_repeated");
                return Ok(());
            }
            self.db.set_pending(&group, &own.app_event_id, true)?;
        }
        let told = told.unwrap_or_default();
        self.events.extend(told.iter().cloned());
        self.hit(CrashPoint::MessageAfterStored)?;
        // One that says how to reach a device waits behind nobody: the
        // others may wait for the answers it makes possible.
        let way = own.kind == INIM_APP_KIND && of_the_way(&own.payload);
        if !way && self.deliveries.outbox.contains(&group) {
            // others wait before it
            self.bump("message_waits");
            return Ok(());
        }
        if !way && self.held_back(&group)? {
            self.bump("message_waits");
            self.deliveries.outbox.insert(group);
            return Ok(());
        }
        let row = self
            .db
            .pending_row(&group, &own.app_event_id)?
            .ok_or(NodeError::Refused("no_such_message"))?;
        match self.hand_over(&group, &row, now)? {
            Handed::Over => Ok(()),
            Handed::Later => {
                self.bump("message_waits");
                self.deliveries.outbox.insert(group);
                Ok(())
            }
            Handed::Refused(e) => {
                // as if it had never been written
                self.db.drop_own_pending(&group, &own.app_event_id, &told)?;
                self.events.retain(|t| !told.contains(t));
                self.db.set_pending(&group, &own.app_event_id, false)?;
                Err(e)
            }
        }
    }

    /// Gives one stored message to the engine: encrypted and frozen, or
    /// queued by the engine, then sent.
    fn hand_over(&mut self, group: &[u8], row: &PendingRow, now: u64) -> Result<Handed> {
        let gid = GroupId::new(group.to_vec());
        if let Err(e) = self.may_write(group) {
            return Ok(Handed::Refused(e));
        }
        if self.group_status(group)? == GroupStatus::Forked {
            self.bump("send_refused_forked");
            return Ok(Handed::Refused(NodeError::Refused("group_forked")));
        }
        if self.every_other_member_refused(&gid)? {
            self.bump("access_revoked_refused");
            return Ok(Handed::Refused(NodeError::AccessRevoked));
        }
        let mut only = None;
        let rows = self.db.deliveries(group, &row.app_event_id)?;
        if !rows.is_empty() && row.kind != INIM_APP_KIND {
            // Encrypted again for the recipients that could not read it.
            let roster = self.host.recipients(&gid)?;
            let mut again = false;
            for d in rows.iter().filter(|d| d.fate == Fate::Again) {
                if !roster.contains(&member(&d.npub)) {
                    self.failed(group, &row.app_event_id, &d.npub, "left", now)?;
                    continue;
                }
                again = true;
            }
            if !again {
                self.db.set_pending(group, &row.app_event_id, false)?;
                return Ok(Handed::Over);
            }
            // for those it was written for, nobody else
            only = Some(
                rows.iter()
                    .map(|d| member(&d.npub))
                    .chain([self.me.clone()])
                    .collect(),
            );
            self.bump("encrypted_again");
        }
        // Written for the first time: for who is in the group, and nobody I
        // have asked to remove before I wrote it.
        let first = only.is_none() && row.kind != INIM_APP_KIND;
        let mut tries = 0;
        let result = loop {
            if first {
                let (to, unwanted) = self.readers(group, row)?;
                if unwanted {
                    self.bump("not_removed");
                    return Ok(Handed::Refused(NodeError::Refused("not_removed")));
                }
                only = Some(to);
            }
            let intent = SendIntent::AppMessage {
                group_id: gid.clone(),
                payload: row.payload.clone(),
                expected_epoch: None,
                only_to_members: only.clone(),
            };
            match self.host.engine.send(intent) {
                Ok(r) => break r,
                Err(EngineError::QueuedOutboundAtCapacity { .. }) => return Ok(Handed::Later),
                // the group changed while the engine settled it
                Err(EngineError::AppMessageNewMembers) if first && tries < 3 => tries += 1,
                Err(e) => return Ok(Handed::Refused(e.into())),
            }
        };
        let queued = match &result {
            SendResult::Queued { intent_id, .. } => Some(intent_id.clone()),
            _ => None,
        };
        self.hit(CrashPoint::AfterSendBeforeFreeze)?;
        let fanout = self.host.freeze_result(&gid, result, now)?;
        self.hit(CrashPoint::AfterFreezeBeforeTransmit)?;
        self.record_frozen(now)?;
        if let Some(intent) = &queued {
            self.db
                .set_own_queued(group, &row.app_event_id, intent.as_slice())?;
        }
        let mut w = Collect::default();
        if let Some(mut f) = fanout {
            self.host.transmit(&mut f, now, &mut w)?;
        }
        self.dispatch(w, now)?;
        self.wake(group, now);
        Ok(Handed::Over)
    }

    /// Whom a message of mine that was never encrypted may reach: the members
    /// of the group and those I am just inviting, but nobody I asked to
    /// remove before I wrote it. The engine holds it to that, also when it
    /// keeps the message for a while and the removal is lost or refused in
    /// between. `true`: a removal failed, and that member is still in the
    /// group.
    fn readers(&self, group: &[u8], row: &PendingRow) -> Result<(Vec<MemberId>, bool)> {
        let mut to = self.host.recipients(&GroupId::new(group.to_vec()))?;
        to.push(self.me.clone());
        for n in self.db.members_under_way(group)? {
            let m = member(&n);
            if !to.contains(&m) {
                to.push(m);
            }
        }
        let mut unwanted = false;
        for (n, failed) in self.db.removed_before(group, row.seq, row.stored_at)? {
            let before = to.len();
            to.retain(|m| *m != member(&n));
            unwanted |= failed && to.len() < before;
        }
        Ok((to, unwanted))
    }

    /// Something changed for `group`: what waits for its engine, or was
    /// queued by it, is looked at.
    pub(super) fn look_at_outbox(&mut self, group: &[u8]) {
        self.deliveries.outbox_go.insert(group.to_vec());
    }

    /// Hands over what waits, messages and changes in the order they were
    /// written, until the engine takes no more.
    fn drain_outbox(&mut self, now: u64) -> Result<()> {
        for group in std::mem::take(&mut self.deliveries.outbox_go) {
            self.reconcile_queue(&group)?;
            while self.deliveries.outbox.contains(&group) {
                let message = self.db.next_pending(&group)?;
                let change = self.db.next_change(&group)?;
                let more = match (message, change) {
                    (None, None) => {
                        self.deliveries.outbox.remove(&group);
                        false
                    }
                    (Some(m), c) if c.as_ref().is_none_or(|c| c.after_seq >= Some(m.seq)) => {
                        if self.held_back(&group)? {
                            break;
                        }
                        let handed = self.hand_over(&group, &m, now)?;
                        self.goes_on(&handed)
                            && match handed {
                                Handed::Refused(e) => {
                                    self.refused_later(&group, &m, &e, now)?;
                                    true
                                }
                                _ => true,
                            }
                    }
                    (_, Some(c)) => {
                        let handed = self.hand_change(&group, &c, now)?;
                        self.goes_on(&handed)
                            && match handed {
                                Handed::Refused(e) => {
                                    self.change_refused(&c, &e, now)?;
                                    true
                                }
                                _ => true,
                            }
                    }
                    (Some(_), None) => false,
                };
                if !more {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Whether what stands behind the one just handed over has its turn.
    fn goes_on(&self, handed: &Handed) -> bool {
        match handed {
            Handed::Over => true,
            Handed::Later => false,
            // repaired by an admin, or left: the recovery wakes it
            Handed::Refused(NodeError::Refused("group_forked")) => false,
            // the engine is in the middle of something
            Handed::Refused(e) => !passing(e),
        }
    }

    /// The engine refused for good a message the user was told is accepted:
    /// it failed at everybody who has not got it.
    fn refused_later(
        &mut self,
        group: &[u8],
        row: &PendingRow,
        e: &NodeError,
        now: u64,
    ) -> Result<()> {
        let reason = match e {
            NodeError::AccessRevoked => "access_revoked",
            NodeError::Refused(why @ ("not_removed" | super::conversation::CLOSED)) => why,
            NodeError::Host(HostError::Engine(EngineError::AppMessageNewMembers)) => "new_members",
            NodeError::Host(HostError::Engine(e)) if out_of_group(e) => "not_a_member",
            _ => "engine_refused",
        };
        self.bump("message_refused_later");
        let mut rows = self.db.deliveries(group, &row.app_event_id)?;
        if rows.is_empty() {
            // never encrypted: written for those who are in the group now
            let gid = GroupId::new(group.to_vec());
            let to = self.host.recipients(&gid).unwrap_or_default();
            for n in to.iter().filter_map(npub_of) {
                self.db
                    .add_recipient(group, &row.app_event_id, &n, now / 1000)?;
            }
            rows = self.db.deliveries(group, &row.app_event_id)?;
        }
        for d in rows {
            if matches!(d.fate, Fate::Waiting | Fate::Again) {
                self.failed(group, &row.app_event_id, &d.npub, reason, now)?;
            }
        }
        self.db.set_pending(group, &row.app_event_id, false)
    }

    /// Runs what this module has to do before units leave.
    pub(super) fn delivery_pump(&mut self, now: u64) -> Result<()> {
        self.settle_held(now)?;
        for g in std::mem::take(&mut self.deliveries.moved) {
            self.link.unpark(None, &g, now);
        }
        self.deliveries.bad.clear();
        for g in std::mem::take(&mut self.deliveries.lost) {
            self.deliveries
                .lost_at
                .entry(g)
                .or_insert(now + RESEND_LOST_MS);
        }
        self.owe_who_left_nothing(now)?;
        self.resend_lost(now)?;
        self.drain_outbox(now)
    }

    /// Own messages of `group` were marked as sent on a branch that lost.
    pub(super) fn messages_lost(&mut self, group: &[u8]) {
        self.deliveries.lost.insert(group.to_vec());
    }

    /// Messages of a branch that lost are encrypted again on the one that
    /// won, for those they were written for: once the group has settled, and
    /// behind what the engine makes again of my changes.
    fn resend_lost(&mut self, now: u64) -> Result<()> {
        #[cfg(feature = "sim")]
        if self.deliveries.keep_lost {
            self.deliveries.lost_at.clear();
        }
        let due: Vec<Vec<u8>> = self
            .deliveries
            .lost_at
            .iter()
            .filter(|(_, t)| **t <= now)
            .map(|(g, _)| g.clone())
            .collect();
        for group in due {
            self.deliveries.lost_at.remove(&group);
            let gid = GroupId::new(group.clone());
            if self.out_of(&group) {
                continue;
            }
            if self.group_status(&group)? != GroupStatus::Ok
                || self.host.engine.has_pending_convergence_inputs(&gid)?
            {
                self.deliveries.lost_at.insert(group, now + RESEND_LOST_MS);
                continue;
            }
            let since = (now / 1000).saturating_sub(SYNC_WINDOW_MS / 1000);
            for m in self.db.lost_own(&group, since)? {
                let again = if m.kind == INIM_APP_KIND {
                    // of INIM's own payloads only a profile, a receipt and a
                    // stream key have nobody else who sends them again
                    let alone = MarmotAppEvent::decode(&m.payload).is_ok_and(|e| {
                        (e.first_tag_value("d")).is_some_and(|d| {
                            [PROFILE_D_TAG, D_TAG_READ, D_TAG_STREAM_KEY].contains(&d)
                        })
                    });
                    if alone {
                        self.db.set_pending(&group, &m.app_event_id, true)?;
                    }
                    alone
                } else {
                    self.db.again_after_loss(
                        &group,
                        &m.app_event_id,
                        MAX_ENCRYPTIONS,
                        now / 1000,
                    )? > 0
                };
                if again {
                    self.bump("lost_sent_again");
                    self.outbox_add(&group);
                }
            }
        }
        Ok(())
    }

    /// For a test: messages of a branch that lost stay where they are, for
    /// the user to send again.
    #[cfg(feature = "sim")]
    pub fn keep_lost_for_test(&mut self) {
        self.deliveries.keep_lost = true;
    }

    /// Whether anything waits for the engine or for a member to read it.
    pub(super) fn deliveries_idle(&self) -> bool {
        self.deliveries.outbox.is_empty()
    }

    /// Whether messages of a branch that lost are about to be sent again: in
    /// half a minute, if their group is one where they can be.
    pub(super) fn lost_waits(&self) -> bool {
        (self.deliveries.lost.iter())
            .chain(self.deliveries.lost_at.keys())
            .any(|g| {
                self.group_status(g).is_ok_and(|s| s == GroupStatus::Ok)
                    && (self.unsettled.get(g)).is_none_or(|n| *n <= PATIENT_POLLS)
            })
    }

    // -------------------------------------------- what the recipients say

    /// `peer` named its epoch and branch of `group` in an `ACK`: what it held
    /// for want of something it should be able to read now.
    pub(super) fn note_epoch(&mut self, peer: Npub, group: &[u8], diag: (u64, [u8; 8]), now: u64) {
        if self.link.has_parked(&peer, group) && self.diag(group) == Some(diag) {
            self.link.unpark(Some(&peer), group, now);
        }
    }

    /// This device's copy of `group` went to another epoch or branch: what
    /// waits for its engine, and what others hold, is looked at anew.
    pub(super) fn group_moved(&mut self, group: &[u8]) {
        self.syncs.moved(group);
        self.look_at_held(group);
        self.look_at_outbox(group);
        self.deliveries.moved.insert(group.to_vec());
        self.deliveries.left_due.insert(group.to_vec());
    }

    /// The branch an own message was sent on lost and is selected again:
    /// where it was given up for that reason it goes again.
    pub(super) fn branch_back(&mut self, group: &[u8], wire: &[u8], now: u64) -> Result<()> {
        if let Some(e) = self.db.own_event(wire)?
            && self.db.superseded_again(&e, now / 1000)?
        {
            self.bump("superseded_again");
            self.outbox_add(group);
        }
        Ok(())
    }

    /// `peer` stored the message `e` of mine.
    pub(super) fn delivered_to(&mut self, peer: Npub, e: &OwnEvent, now: u64) -> Result<()> {
        let Some(app) = &e.app_event_id else {
            return Ok(());
        };
        self.deliveries.holding.remove(&(peer, e.wire_id));
        self.fate(&e.group_id, app, &peer, (Fate::Delivered, None), None, now)?;
        // other copies of it need not go there any more
        for w in self.db.own_wires(&e.group_id, app)? {
            if w != e.wire_id && self.link.remove(&peer, &frame_id_of(&w)).is_some() {
                self.host
                    .fail_target(&MessageId::new(w.to_vec()), &member(&peer))?;
            }
        }
        Ok(())
    }

    /// Whether this device is not in `group` any more.
    pub(super) fn out_of(&self, group: &[u8]) -> bool {
        self.host
            .engine
            .group_record(&GroupId::new(group.to_vec()))
            .map_or(true, |g| g.removed)
    }

    /// `peer` stored a message whose frame is not on its way any more: it
    /// read it after all (its branch came back, or it had answered before).
    pub(super) fn late_word(&mut self, peer: Npub, frame: &[u8; 16], now: u64) -> Result<()> {
        if let Some(e) = self.db.own_event_of_frame(frame)?
            && let Some(app) = &e.app_event_id
            && self
                .db
                .delivery(&e.group_id, app, &peer)?
                .is_some_and(|d| d.fate != Fate::Delivered)
        {
            self.bump("late_word");
            self.delivered_to(peer, &e, now)?;
        }
        Ok(())
    }

    /// `peer` holds the message `e` of mine unopened, at the epoch in `diag`.
    pub(super) fn held_by(
        &mut self,
        peer: Npub,
        e: &OwnEvent,
        diag: Option<(u64, [u8; 8])>,
        now: u64,
    ) -> Result<()> {
        let Some(app) = &e.app_event_id else {
            return Ok(());
        };
        if self.is_out_for(&e.group_id, &peer)? {
            return self.give_up(&e.group_id, app, &peer, "not_a_member", now);
        }
        self.fate(&e.group_id, app, &peer, (Fate::Received, None), None, now)?;
        let frame = frame_id_of(&e.wire_id);
        let mine = self.diag(&e.group_id);
        let Some((epoch, _)) = diag else {
            self.link.park(&peer, &frame);
            return Ok(());
        };
        let key = (peer, e.wire_id);
        // I was removed, and it is further on than I ever was: on my branch
        // it would have the keys of that epoch still. It went there by
        // another, and nothing of mine will bring it back.
        let out = self.out_of(&e.group_id);
        let gone_on = out
            && (self.host.engine.epoch(&GroupId::new(e.group_id.clone())))
                .is_ok_and(|m| epoch > m.0);
        let never = if epoch > e.epoch.saturating_add(PAST_EPOCHS) {
            // It threw the keys of that epoch away. While this device lags as
            // far behind, it could not read a new copy either.
            self.deliveries.holding.remove(&key);
            out || mine.is_some_and(|(m, _)| epoch <= m.saturating_add(PAST_EPOCHS))
        } else if diag == mine || gone_on {
            // On my branch, in my epoch: it lacks nothing, whatever epoch the
            // message is of (I may have gone back since). Its engine has
            // tried, or is about to.
            let since = self.deliveries.holding.entry(key).or_insert((epoch, now));
            if since.0 != epoch {
                *since = (epoch, now);
            }
            now >= since.1.saturating_add(HELD_GRACE_MS)
        } else {
            self.deliveries.holding.remove(&key);
            // It lacks a change of the group, or chose another branch: wait.
            // Not when I am out of the group and my branch of it lost.
            out && self.db.own_invalidated(&e.group_id, app)? == Some(true)
        };
        if never {
            self.bump("held_for_good");
            self.link.remove(&peer, &frame);
            self.unreadable_at(peer, e, now)?;
        } else if !self.deliveries.holding.contains_key(&key) {
            self.link.park(&peer, &frame);
        }
        Ok(())
    }

    /// `peer` will never read the message `e` of mine as it was encrypted.
    pub(super) fn unreadable_at(&mut self, peer: Npub, e: &OwnEvent, now: u64) -> Result<()> {
        let Some(app) = e.app_event_id.clone() else {
            return Ok(());
        };
        self.bump("unreadable_there");
        self.deliveries.holding.remove(&(peer, e.wire_id));
        let group = &e.group_id;
        let to = member(&peer);
        let row = self.db.delivery(group, &app, &peer)?;
        // A newer copy is on its way there: that one counts.
        let mut newer = false;
        for w in self.db.own_wires(group, &app)? {
            if w == e.wire_id {
                break;
            }
            newer |= self.owes(&w, &peer)?;
        }
        if let Some(row) = row
            && !newer
            && matches!(row.fate, Fate::Waiting | Fate::Received)
        {
            let gid = GroupId::new(group.clone());
            if self.db.own_invalidated(group, &app)? == Some(true) {
                self.failed(group, &app, &peer, "superseded", now)?;
            } else if !self.host.recipients(&gid)?.contains(&to) {
                self.failed(group, &app, &peer, "left", now)?;
            } else if row.again + 1 >= MAX_ENCRYPTIONS {
                self.failed(group, &app, &peer, "unreadable", now)?;
            } else {
                self.fate(group, &app, &peer, (Fate::Again, None), None, now)?;
                self.db.set_pending(group, &app, true)?;
                self.outbox_add(group);
            }
        }
        // after its row: a crash in between only asks once more
        self.hit(CrashPoint::MessageAfterUnreadable)?;
        self.host
            .fail_target(&MessageId::new(e.wire_id.to_vec()), &to)?;
        Ok(())
    }

    /// Whether the copy `wire` of an own message is still owed to `peer`.
    pub(super) fn owes(&self, wire: &[u8; 32], peer: &Npub) -> Result<bool> {
        let Some(f) = self
            .host
            .storage
            .outbound_fanout(&MessageId::new(wire.to_vec()))?
        else {
            return Ok(false);
        };
        Ok(f.target_index_of(&endpoint_for(&member(peer)))
            .is_some_and(|i| f.outstanding_target_indexes().contains(&i)))
    }

    pub(super) fn failed(
        &mut self,
        group: &[u8],
        app: &str,
        npub: &Npub,
        reason: &'static str,
        now: u64,
    ) -> Result<()> {
        self.failed_and(group, app, npub, reason, None, now)
    }

    /// The same, and `also` is said with it.
    pub(super) fn failed_and(
        &mut self,
        group: &[u8],
        app: &str,
        npub: &Npub,
        reason: &'static str,
        also: Option<NodeEvent>,
        now: u64,
    ) -> Result<()> {
        self.fate(group, app, npub, (Fate::Failed, Some(reason)), also, now)
    }

    /// Stores a change of a delivery and tells the application (not of
    /// INIM's own payloads).
    fn fate(
        &mut self,
        group: &[u8],
        app: &str,
        npub: &Npub,
        (fate, reason): (Fate, Option<&'static str>),
        also: Option<NodeEvent>,
        now: u64,
    ) -> Result<()> {
        let state = match fate {
            Fate::Received => Some(DeliveryState::Received),
            Fate::Delivered => Some(DeliveryState::Delivered),
            Fate::Failed => Some(DeliveryState::Failed),
            // going again: for the user it is on its way still
            Fate::Waiting | Fate::Again => None,
        };
        let mut events = Vec::new();
        if self.db.own_kind(group, app)? == Some(INIM_APP_KIND) {
            // it may be the receipt others wait for, or my stream key
            self.reading.due.insert(*npub);
            self.streams.due.insert(*npub);
        } else {
            events.extend(state.map(|state| NodeEvent::Delivery {
                group: group.to_vec(),
                app_event_id: app.to_owned(),
                npub: *npub,
                state,
                reason: reason.map(str::to_owned),
            }));
            events.extend(also);
        }
        let Some(told) = self
            .db
            .set_fate(group, app, npub, (fate, reason), &events, now / 1000)?
        else {
            return Ok(());
        };
        self.events.extend(told);
        if fate == Fate::Failed {
            self.bump("delivery_failed");
        }
        Ok(())
    }

    /// Members that left are owed nothing any more (but for one that is being
    /// invited anew).
    fn owe_who_left_nothing(&mut self, now: u64) -> Result<()> {
        for group in std::mem::take(&mut self.deliveries.left_due) {
            let open = self.db.open_recipients(&group)?;
            if open.is_empty() {
                continue;
            }
            let gid = GroupId::new(group.clone());
            let Some(roster) = self.host.storage.committed_roster(&gid)? else {
                continue;
            };
            for peer in open {
                if !roster.members.ids().contains(&member(&peer))
                    && !self.db.being_invited(&group, &peer)?
                {
                    self.fail_open(&group, &peer, "left", now)?;
                }
            }
        }
        Ok(())
    }

    /// Nothing more of `group` goes to `peer`, for `reason`.
    pub(super) fn fail_open(
        &mut self,
        group: &[u8],
        peer: &Npub,
        reason: &'static str,
        now: u64,
    ) -> Result<()> {
        for app in self.db.open_at(group, peer)? {
            self.bump("abandoned_targets");
            self.give_up(group, &app, peer, reason, now)?;
        }
        Ok(())
    }

    /// The message `app` does not go to `peer` any more.
    pub(super) fn give_up(
        &mut self,
        group: &[u8],
        app: &str,
        peer: &Npub,
        reason: &'static str,
        now: u64,
    ) -> Result<()> {
        self.failed(group, app, peer, reason, now)?;
        for w in self.db.own_wires(group, app)? {
            self.host
                .fail_target(&MessageId::new(w.to_vec()), &member(peer))?;
            self.link.remove(peer, &frame_id_of(&w));
        }
        Ok(())
    }

    /// Now and then: what waited for [`crate::SYNC_WINDOW_MS`]. The engine's
    /// record of what is owed is not read through for it: it can be long.
    pub(super) fn sweep(&mut self, now: u64) -> Result<()> {
        for (peer, frame) in self.link.vain_relays() {
            self.link.remove(&peer, &frame);
        }
        let link = &self.link;
        self.deliveries
            .holding
            .retain(|(p, w), _| link.has_frame(p, &frame_id_of(w)));
        self.deliveries.outbox_go = self.deliveries.outbox.clone();
        self.deliveries.outbox_go.extend(self.db.queued_groups()?);
        if now < self.deliveries.sweep_at {
            return Ok(());
        }
        self.deliveries.sweep_at = now + SWEEP_MS;
        let long_ago = (now / 1000).saturating_sub(SYNC_WINDOW_MS / 1000);
        for (group, app, npub) in self.db.expired(long_ago)? {
            self.bump("abandoned_targets");
            self.give_up(&group, &app, &npub, "expired", now)?;
        }
        // To be encrypted again, and it never came to that (the group is not
        // to be repaired, or this device lags behind for good).
        for (group, app, npub) in self.db.stale_again(long_ago)? {
            self.failed(&group, &app, &npub, "expired", now)?;
        }
        for wire in self.db.old_commits(long_ago)? {
            self.abandon_commit(&wire, now)?;
        }
        // places older than anything that is still retried
        let before = (now / 1000).saturating_sub(4 * SYNC_WINDOW_MS / 1000);
        self.db.prune_own_events(before)?;
        self.prune_receipts(now)?;
        for wire in self.db.old_commits(before)? {
            if self
                .host
                .storage
                .outbound_fanout(&MessageId::new(wire.to_vec()))?
                .is_none()
            {
                self.db.forget_commit(&wire)?;
            }
        }
        Ok(())
    }

    /// The secondary targets of a commit past `sync_window` are given up: for
    /// members that left, and those my own policy refuses. Whoever is still
    /// in the group cannot go on without it, however long it was away
    /// (patch 2).
    fn abandon_commit(&mut self, wire: &[u8; 32], now: u64) -> Result<()> {
        let id = MessageId::new(wire.to_vec());
        let Some(f) = self.host.storage.outbound_fanout(&id)? else {
            return Ok(());
        };
        // A commit keeps the targets of members who left until `sync_window`
        // (D07 finding 9c): a member removed on our branch while it sat on a
        // rival one learns of it only from our commits.
        let accepted = f
            .target_statuses()
            .iter()
            .any(|s| matches!(s, FanoutTargetStatus::Accepted));
        if !accepted
            || !f
                .first_attempt_at_ms()
                .is_some_and(|t| now >= t.saturating_add(SYNC_WINDOW_MS))
        {
            return Ok(());
        }
        let roster = match f.group_id() {
            Some(g) if !self.out_of(g.as_slice()) => self.host.recipients(g)?,
            _ => Vec::new(),
        };
        let gone: Vec<MemberId> = f
            .outstanding_target_indexes()
            .into_iter()
            .filter_map(|i| f.target_endpoint(i).and_then(|e| member_of(e).ok()))
            .filter(|m| !roster.contains(m) || npub_of(m).is_none_or(|n| self.refused.contains(&n)))
            .collect();
        if !gone.is_empty() && self.host.abandon_targets(&id, &gone)? > 0 {
            self.bump("abandoned_targets");
            for p in gone.iter().filter_map(npub_of) {
                self.link.remove(&p, &frame_id_of(wire));
            }
        }
        Ok(())
    }

    // ------------------------------------------------- for the application

    /// How far my message `app_event_id` in `group` got at each recipient.
    /// One that waits for older ones to get there is `Queued` at the members
    /// of the day. Empty while it waits behind a change of the group: its
    /// recipients are those of the epoch it is encrypted in.
    pub fn deliveries(&self, group: &[u8], app_event_id: &str) -> Result<Vec<Delivery>> {
        let rows = self.db.deliveries(group, app_event_id)?;
        if rows.is_empty() {
            let Some((true, at)) = self.db.own_waits(group, app_event_id)? else {
                return Ok(Vec::new());
            };
            if self.db.open_change(group)? || !self.stable(&GroupId::new(group.to_vec())) {
                return Ok(Vec::new());
            }
            let to = self
                .host
                .recipients(&GroupId::new(group.to_vec()))
                .unwrap_or_default();
            return Ok(to
                .iter()
                .filter_map(npub_of)
                .map(|npub| Delivery {
                    npub,
                    state: DeliveryState::Queued,
                    reason: None,
                    at,
                })
                .collect());
        }
        let wires = self.db.own_wires(group, app_event_id)?;
        Ok(rows
            .into_iter()
            .map(|d| Delivery {
                npub: d.npub,
                state: match d.fate {
                    Fate::Delivered if d.read_at.is_some() => DeliveryState::Read,
                    Fate::Delivered => DeliveryState::Delivered,
                    Fate::Failed => DeliveryState::Failed,
                    Fate::Received => DeliveryState::Received,
                    Fate::Waiting | Fate::Again => {
                        if wires
                            .iter()
                            .any(|w| self.link.has_left(&d.npub, &frame_id_of(w)))
                        {
                            DeliveryState::Sent
                        } else {
                            DeliveryState::Queued
                        }
                    }
                },
                at: match (d.fate, d.read_at) {
                    (Fate::Delivered, Some(t)) => t,
                    _ => d.updated_at,
                },
                reason: d.reason,
            })
            .collect())
    }

    /// Sends a message again to the recipients it failed at, the same
    /// message: whoever has it does not see it twice. One that is
    /// invalidated (it was sent on a branch of the group that lost) goes to
    /// all its recipients: those that had it lost it with the branch.
    pub fn send_again(&mut self, group: &[u8], app_event_id: &str, now: u64) -> Result<()> {
        self.begin(now)?;
        self.may_write(group)?;
        if self.db.taken_back(group, app_event_id)? {
            return Err(NodeError::Refused("message_withdrawn"));
        }
        let lost = self.db.own_invalidated(group, app_event_id)? == Some(true);
        if self.db.send_again(group, app_event_id, lost, now / 1000)? == 0 {
            return Err(NodeError::Refused("nothing_failed"));
        }
        self.outbox_add(group);
        self.pump(now)
    }

    /// Withdraws a message of mine: it goes to nobody any more. Whoever has
    /// it keeps it, and what has left cannot be called back: the answer says
    /// who may have it, and their delivery is `cancelled` (or, should they
    /// say so later, `delivered`). A message that never left is forgotten.
    ///
    /// Members give each other what one of them lacks (patch P5.4). If
    /// somebody has it and others do not, everybody is told not to pass it
    /// on; whoever does not hear of that in time may have done so.
    ///
    /// Refused (`already_sent`) when it cannot be done without harm to the
    /// group: see [`Self::stand_in`].
    pub fn cancel_message(
        &mut self,
        group: &[u8],
        app_event_id: &str,
        now: u64,
    ) -> Result<Withdrawn> {
        self.begin(now)?;
        if self
            .db
            .own_kind(group, app_event_id)?
            .is_none_or(|k| k == INIM_APP_KIND)
        {
            return Err(NodeError::Refused("no_such_message"));
        }
        let wires = self.db.own_wires(group, app_event_id)?;
        let blanks = self.stat("blank");
        let mut unsent = Vec::new();
        for w in &wires {
            if !self.stand_in(group, app_event_id, w, now)? {
                unsent.push(MessageId::new(w.to_vec()));
            }
        }
        let mut out = Withdrawn::default();
        let deliveries = self.db.deliveries(group, app_event_id)?;
        for d in &deliveries {
            if d.fate == Fate::Delivered {
                out.has.push(d.npub);
                continue;
            }
            // one it failed at may have got it all the same
            let mut left = matches!(d.fate, Fate::Received | Fate::Again);
            for w in &wires {
                left |= self.may_have_left(w, &d.npub)?;
            }
            if left {
                out.maybe.push(d.npub);
            }
        }
        // It can be done, so it will be: a crash from here on, and the next
        // start finishes it (`withdraw_resume`). The engine forgets then what
        // never left, so that was said when it was begun.
        out.gone = out.has.is_empty() && out.maybe.is_empty();
        if self.db.begin_withdraw(group, app_event_id, out.gone)? && out.has.is_empty() {
            out.maybe.clear();
            out.gone = true;
        }
        for w in &wires {
            self.db.log_withdraw(w)?;
            self.syncs.gone(w);
        }
        if let Some(i) = self.db.own_intent(group, app_event_id)? {
            // the engine keeps it for later; if it made a message of it
            // already, it is one of those below
            self.host
                .withdraw_intent(&GroupId::new(group.to_vec()), &MessageId::new(i))?;
        }
        for d in &deliveries {
            if d.fate != Fate::Delivered {
                self.give_up(group, app_event_id, &d.npub, "cancelled", now)?;
            }
        }
        for id in &unsent {
            self.host.forget_unsent(id)?;
        }
        self.bump("message_cancelled");
        self.hit(CrashPoint::MessageBeforeWithdrawn)?;
        let told = self.db.withdraw_own(group, app_event_id, out.gone)?;
        self.events.extend(told);
        if !out.gone && blanks == self.stat("blank") && self.keeps_log(group) {
            self.say_withdrawn(group, &wires, out.has.len(), now)?;
        }
        self.look_at_outbox(group);
        self.pump(now)?;
        Ok(out)
    }

    /// At open: a message that was being taken back when the node died is
    /// taken back.
    pub(super) fn withdraw_resume(&mut self, now: u64) -> Result<()> {
        for (group, app) in self.db.withdrawing()? {
            match self.cancel_message(&group, &app, now) {
                Ok(_) => self.bump("message_cancelled_late"),
                // it is with some, and the group has moved on since: whoever
                // had it not yet does not get it, for that was begun
                Err(NodeError::Refused(_)) => {
                    let told = self.db.withdraw_own(&group, &app, false)?;
                    self.events.extend(told);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// The copy `wire` of my message `app` is to be withdrawn. `false`: it
    /// left for nobody.
    ///
    /// Members choose between two branches of a group by the messages on
    /// them, too: a branch weighs more when two members wrote in one epoch of
    /// it (ADR-022). If some have a message of mine and others never get it,
    /// they may choose differently, and the group stays split. So whoever is
    /// not to get this one has to get another message of mine of the same
    /// epoch: there is one on its way, or an empty one is sent now. When the
    /// group has moved on, that is not possible any more, and neither is the
    /// withdrawal.
    fn stand_in(&mut self, group: &[u8], app: &str, wire: &[u8; 32], now: u64) -> Result<bool> {
        let id = MessageId::new(wire.to_vec());
        let Some(f) = self.host.storage.outbound_fanout(&id)? else {
            // it is with everybody it was for, or given up there
            return Ok(true);
        };
        let open = f.outstanding_target_indexes();
        let left = f.target_statuses().iter().enumerate().any(|(i, s)| {
            matches!(s, FanoutTargetStatus::Accepted) || f.target_attempt_count(i) > 0
        });
        if !left {
            return Ok(false);
        }
        let Some(e) = self.db.own_event(wire)? else {
            return Ok(true);
        };
        for i in open {
            let Some(peer) = f
                .target_endpoint(i)
                .and_then(|t| member_of(t).ok())
                .and_then(|m| npub_of(&m))
            else {
                continue;
            };
            let has = self
                .db
                .delivery(group, app, &peer)?
                .is_some_and(|d| !matches!(d.fate, Fate::Waiting | Fate::Failed));
            if has || self.db.has_another(group, e.epoch, app, &peer)? {
                continue;
            }
            // one is for everybody
            if self.send_blank(group, app, e.epoch, now)? {
                break;
            }
            return Err(NodeError::Refused("already_sent"));
        }
        Ok(true)
    }

    /// Sends a message that says nothing in `epoch`, where `app` was made.
    /// `false`: the group is not there any more, or in the middle of
    /// something.
    fn send_blank(&mut self, group: &[u8], app: &str, epoch: u64, now: u64) -> Result<bool> {
        let gid = GroupId::new(group.to_vec());
        if self.host.engine.epoch(&gid).map_or(0, |e| e.0) != epoch
            || self.db.own_invalidated(group, app)? == Some(true)
            || self.group_status(group)? != GroupStatus::Ok
            || !self.stable(&gid)
            || self.host.engine.has_pending_convergence_inputs(&gid)?
        {
            return Ok(false);
        }
        let wires = self.db.own_wires(group, app)?;
        let Some(blank) = self.store_blank(group, &wires, now)? else {
            return Ok(false);
        };
        // not behind what waits: it belongs to this epoch
        let made = match self.db.pending_row(group, &blank)? {
            Some(p) => self.hand_over(group, &p, now)?,
            None => return Ok(false),
        };
        let there = matches!(made, Handed::Over)
            && self
                .db
                .own_wires(group, &blank)?
                .first()
                .map(|w| self.db.own_event(w))
                .transpose()?
                .flatten()
                .is_some_and(|e| e.epoch == epoch);
        if there {
            self.bump("blank");
        } else {
            if let Some(i) = self.db.own_intent(group, &blank)? {
                self.host.withdraw_intent(&gid, &MessageId::new(i))?;
            }
            self.db.stop_own(group, &blank)?;
            if self.db.own_wires(group, &blank)?.is_empty() {
                self.db.delete_own(group, &blank)?;
            }
        }
        Ok(there)
    }

    /// Stores a message that says nothing but that those with the transport
    /// ids `wires`, which are mine, are withdrawn; its app event id.
    fn store_blank(
        &mut self,
        group: &[u8],
        wires: &[[u8; 32]],
        now: u64,
    ) -> Result<Option<String>> {
        let blank = MarmotAppEvent::new(
            hex::encode(self.npub),
            now / 1000,
            INIM_APP_KIND,
            vec![vec!["d".into(), BLANK_D_TAG.into()]],
            wires.iter().map(hex::encode).collect::<Vec<_>>().join("\n"),
        );
        let row = MessageRow {
            message_id: None,
            group_id: group.to_vec(),
            app_event_id: blank.id.clone(),
            author: self.npub,
            direction: Direction::Out,
            kind: INIM_APP_KIND,
            created_at: blank.created_at,
            epoch: None,
            payload: blank
                .encode()
                .map_err(|_| NodeError::Refused("app_event_encode"))?,
            state: MessageState::Sent,
        };
        Ok(self
            .db
            .insert_own_pending(&row, now / 1000)?
            .map(|_| blank.id))
    }

    /// Somebody has a message of mine that is withdrawn, and somebody else
    /// may not: nobody is to pass it on.
    fn say_withdrawn(
        &mut self,
        group: &[u8],
        wires: &[[u8; 32]],
        has: usize,
        now: u64,
    ) -> Result<()> {
        let others = self
            .host
            .recipients(&GroupId::new(group.to_vec()))
            .map_or(0, |r| r.len());
        if has < others && self.store_blank(group, wires, now)?.is_some() {
            self.bump("withdrawn_said");
            self.outbox_add(group);
        }
        Ok(())
    }

    /// Whether the copy `wire` of a message may have left for `peer`, in this
    /// run or an earlier one.
    fn may_have_left(&self, wire: &[u8; 32], peer: &Npub) -> Result<bool> {
        let f = self
            .host
            .storage
            .outbound_fanout(&MessageId::new(wire.to_vec()))?;
        Ok(f.is_none_or(|f| {
            f.target_index_of(&endpoint_for(&member(peer)))
                .is_some_and(|i| f.target_attempt_count(i) > 0)
        }))
    }

    /// What keeps this node from being idle, for a test that says so.
    #[cfg(feature = "sim")]
    pub fn busy_for_test(&self) -> String {
        let mut s = self.link.busy_for_test();
        if !self.deliveries.outbox.is_empty() {
            s.push_str(&format!(
                "outbox of {} groups; ",
                self.deliveries.outbox.len()
            ));
        }
        for (what, n) in [
            ("fetches", self.fetches.len()),
            ("ops", self.ops.len()),
            ("wakes", self.wakes.len()),
            ("offer queries", self.offer_queries.len()),
            ("recovery", usize::from(self.recovery_busy())),
        ] {
            if n > 0 {
                s.push_str(&format!("{what} {n}; "));
            }
        }
        for g in self.wakes.keys() {
            let gid = GroupId::new(g.clone());
            let e = &self.host.engine;
            s.push_str(&format!(
                "queued {:?}, to be settled {:?}, status {:?}, stored {:?}; ",
                e.has_queued_outbound_intents(&gid),
                e.has_pending_convergence_inputs(&gid),
                self.group_status(g),
                self.host
                    .storage
                    .list_messages(&gid, inim_mls::cgka_traits::types::EpochId(0))
                    .map(|m| {
                        let mut by: BTreeMap<String, usize> = BTreeMap::new();
                        for r in m {
                            *by.entry(format!("{:?} of {}", r.state, r.epoch.0))
                                .or_default() += 1;
                        }
                        by
                    })
            ));
        }
        s
    }

    /// Messages to `peer` that wait, unsent, for older ones to get there.
    #[cfg(feature = "sim")]
    pub fn waiting_for_test(&self, peer: &Npub) -> usize {
        let mut n = self.link.waiting(peer);
        for g in &self.deliveries.outbox {
            let to = self
                .host
                .recipients(&GroupId::new(g.clone()))
                .unwrap_or_default();
            if to.contains(&member(peer)) {
                n += self.db.all_pending(g).map_or(0, |p| p.len());
            }
        }
        n
    }
}

/// The engine's word that this device is not in the group.
pub(super) fn out_of_group(e: &EngineError) -> bool {
    matches!(e, EngineError::NotAMember { .. })
        || matches!(e, EngineError::InvalidTransition(t) if t.from == "Removed")
}

/// An error that says nothing about the message: the group is in the middle
/// of something, or the disk failed. The engine draws the same line for what
/// it queues itself (`queued_intent_refusal.rs`).
fn passing(e: &NodeError) -> bool {
    match e {
        NodeError::Db(_) | NodeError::Host(HostError::Storage(_)) => true,
        NodeError::Host(HostError::Engine(e)) => {
            !out_of_group(e)
                && matches!(
                    e,
                    EngineError::InvalidTransition(_)
                        | EngineError::Storage(_)
                        | EngineError::Peeler(_)
                        | EngineError::GroupNotHydrated(_)
                        | EngineError::GroupRecoveryUnsettled { .. }
                        | EngineError::GroupUnrecoverableRepairRequired { .. }
                        | EngineError::ForkedEpoch { .. }
                )
        }
        _ => false,
    }
}

pub(super) fn ack_of(id: [u8; 16], level: AckLevel) -> AckEntry {
    AckEntry {
        id,
        level,
        frags: None,
    }
}

/// Whether an own payload says how to reach a device: a key for a lane's
/// client list or that it is in use (credential rotation), or a new card.
fn of_the_way(payload: &[u8]) -> bool {
    MarmotAppEvent::decode(payload).is_ok_and(|e| {
        e.first_tag_value("d")
            .is_some_and(|d| d == D_TAG_ROTATE || d == D_TAG_CARD_UPDATE)
    })
}

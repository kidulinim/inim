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
//! take yet waits in its row (`messages.pending`) and goes in order.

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
use inim_wire::{AckEntry, AckLevel, frame_id_of};

use super::*;
use crate::db::{Fate, OwnEvent, PendingRow};
use crate::link::Order;
use crate::{HELD_GRACE_MS, MAX_ENCRYPTIONS, PAST_EPOCHS};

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
    /// in the group), `not_a_member` (I am not), `expired` (14 days after the
    /// first member had it, or after it was to be encrypted again),
    /// `access_revoked` (I revoked the contact), `superseded` (it was sent on
    /// a branch of the group that lost), `new_members` (it was to be
    /// encrypted again, and the group has members it was not written for),
    /// `engine_refused`.
    pub reason: Option<String>,
    /// When it got there, in seconds.
    pub at: u64,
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
}

/// What became of handing a stored message to the engine.
enum Handed {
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
    pub(super) fn answer(
        &mut self,
        peer: Npub,
        id: [u8; 16],
        wire: [u8; 32],
        group: &[u8],
        received: &Received,
        now: u64,
    ) -> Result<()> {
        let level = self.verdict(&wire, Some(received))?;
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
                self.host.forget_opened(&wire);
                self.remember_done(peer, id, level, diag, now);
            }
        }
        self.send_ack(&peer, vec![ack_of(id, level)], diag);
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
            self.send_ack(&peer, vec![ack_of(id, level)], diag);
        } else {
            self.settle_one(id, level, now);
        }
        Ok(true)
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
        if !self.deliveries.held.is_empty() {
            self.deliveries.held_due.insert(group.to_vec());
        }
    }

    /// Tells the senders of held frames what became of them.
    fn settle_held(&mut self, now: u64) -> Result<()> {
        let due = std::mem::take(&mut self.deliveries.held_due);
        if due.is_empty() {
            return Ok(());
        }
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
            self.db.record_own_event(
                &wire,
                f.group_id.as_slice(),
                f.epoch,
                f.app_event_id.as_deref(),
                &to,
                now / 1000,
            )?;
        }
        Ok(())
    }

    /// At open: what the engine froze or queued before a crash and this
    /// database does not know of, and the messages the engine never got.
    pub(super) fn delivery_resume(&mut self, now: u64) -> Result<()> {
        for f in self.host.engine.outbound_fanouts()? {
            if self.db.own_event(f.message_id().as_slice())?.is_some() {
                continue;
            }
            let Some(d) = self.host.describe(&f)? else {
                continue;
            };
            let Ok(wire) = <[u8; 32]>::try_from(d.wire_id.as_slice()) else {
                continue;
            };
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
            self.db.record_own_event(
                &wire,
                d.group_id.as_slice(),
                d.epoch,
                d.app_event_id.as_deref(),
                &to,
                now / 1000,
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
        Ok(())
    }

    fn queued_by_engine(&self, group: &[u8]) -> Result<Vec<QueuedOutboundIntent>> {
        Ok(self
            .host
            .storage
            .list_queued_outbound_intents(&GroupId::new(group.to_vec()))?)
    }

    /// Messages of `group` the engine queued and has no more, without a word
    /// (it drops the queue of a member that is removed and of a group copy
    /// that is replaced, and what it does say a crash can lose): they are
    /// handed over again.
    fn reconcile_queue(&mut self, group: &[u8]) -> Result<()> {
        let said = self.db.own_queued(group)?;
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

    /// The engine dropped the queued `intent`: if it was a message, it is
    /// handed over again, and the engine then says what is wrong with it.
    pub(super) fn given_back(&mut self, group: &[u8], intent: &[u8]) -> Result<()> {
        if self.db.give_back(group, intent)? {
            self.bump("message_given_back");
            self.outbox_add(group);
        } else {
            self.bump("queued_change_refused");
        }
        Ok(())
    }

    fn outbox_add(&mut self, group: &[u8]) {
        self.deliveries.outbox.insert(group.to_vec());
        self.deliveries.outbox_go.insert(group.to_vec());
    }

    /// The place of an own group message, for the frame layer.
    pub(super) fn order_of(&self, wire: &[u8; 32]) -> Result<Option<Order>> {
        Ok(self.db.own_event(wire)?.map(|e| Order {
            group: e.group_id,
            no: e.no,
            epoch: e.epoch,
            app: e.app_event_id.is_some(),
        }))
    }

    /// Stores an own message and hands it to the engine, or leaves it
    /// waiting behind those before it. The same message (its app event id)
    /// again is the same message: nothing happens. INIM's own payloads (a
    /// profile, a card) go again when asked: the group may have members that
    /// never got them.
    pub(super) fn submit(&mut self, own: &MessageRow, now: u64) -> Result<()> {
        let group = own.group_id.clone();
        if !self.db.insert_own_pending(own, now / 1000)? {
            if own.kind != INIM_APP_KIND {
                self.bump("message_repeated");
                return Ok(());
            }
            self.db.set_pending(&group, &own.app_event_id, true)?;
        }
        self.hit(CrashPoint::MessageAfterStored)?;
        if self.deliveries.outbox.contains(&group) {
            // others wait before it
            self.bump("message_waits");
            return Ok(());
        }
        let row = PendingRow {
            app_event_id: own.app_event_id.clone(),
            payload: own.payload.clone(),
            kind: own.kind,
        };
        match self.hand_over(&group, &row, now)? {
            Handed::Over => Ok(()),
            Handed::Later => {
                self.bump("message_waits");
                self.deliveries.outbox.insert(group);
                Ok(())
            }
            Handed::Refused(e) => {
                self.db.drop_own_pending(&group, &own.app_event_id)?;
                self.db.set_pending(&group, &own.app_event_id, false)?;
                Err(e)
            }
        }
    }

    /// Gives one stored message to the engine: encrypted and frozen, or
    /// queued by the engine, then sent.
    fn hand_over(&mut self, group: &[u8], row: &PendingRow, now: u64) -> Result<Handed> {
        let gid = GroupId::new(group.to_vec());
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
        let intent = SendIntent::AppMessage {
            group_id: gid.clone(),
            payload: row.payload.clone(),
            expected_epoch: None,
            only_to_members: only,
        };
        let result = match self.host.engine.send(intent) {
            Ok(r) => r,
            Err(EngineError::QueuedOutboundAtCapacity { .. }) => return Ok(Handed::Later),
            Err(e) => return Ok(Handed::Refused(e.into())),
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

    /// Something changed for `group`: what waits for its engine, or was
    /// queued by it, is looked at.
    pub(super) fn look_at_outbox(&mut self, group: &[u8]) {
        self.deliveries.outbox_go.insert(group.to_vec());
    }

    /// Hands over what waits, oldest first, until the engine takes no more.
    fn drain_outbox(&mut self, now: u64) -> Result<()> {
        for group in std::mem::take(&mut self.deliveries.outbox_go) {
            self.reconcile_queue(&group)?;
            while self.deliveries.outbox.contains(&group) {
                let Some(row) = self.db.next_pending(&group)? else {
                    self.deliveries.outbox.remove(&group);
                    break;
                };
                match self.hand_over(&group, &row, now)? {
                    Handed::Over => {}
                    Handed::Later => break,
                    // repaired by an admin, or left: the recovery wakes it
                    Handed::Refused(NodeError::Refused("group_forked")) => break,
                    // the engine is in the middle of something
                    Handed::Refused(e) if passing(&e) => break,
                    Handed::Refused(e) => self.refused_later(&group, &row, &e, now)?,
                }
            }
        }
        Ok(())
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
        self.drain_outbox(now)
    }

    /// Whether anything waits for the engine or for a member to read it.
    pub(super) fn deliveries_idle(&self) -> bool {
        self.deliveries.outbox.is_empty()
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
        self.look_at_held(group);
        self.look_at_outbox(group);
        self.deliveries.moved.insert(group.to_vec());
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
        self.fate(&e.group_id, app, &peer, Fate::Delivered, None, now)?;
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
    fn out_of(&self, group: &[u8]) -> bool {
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
        self.fate(&e.group_id, app, &peer, Fate::Received, None, now)?;
        let frame = frame_id_of(&e.wire_id);
        let mine = self.diag(&e.group_id);
        let Some((epoch, _)) = diag else {
            self.link.park(&peer, &frame);
            return Ok(());
        };
        let key = (peer, e.wire_id);
        let never = if epoch > e.epoch.saturating_add(PAST_EPOCHS) {
            // It threw the keys of that epoch away. While this device lags as
            // far behind, it could not read a new copy either.
            self.deliveries.holding.remove(&key);
            self.out_of(&e.group_id)
                || mine.is_some_and(|(m, _)| epoch <= m.saturating_add(PAST_EPOCHS))
        } else if diag == mine {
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
            self.out_of(&e.group_id) && self.db.own_invalidated(&e.group_id, app)? == Some(true)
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
                self.fate(group, &app, &peer, Fate::Again, None, now)?;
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
    fn owes(&self, wire: &[u8; 32], peer: &Npub) -> Result<bool> {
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
        self.fate(group, app, npub, Fate::Failed, Some(reason), now)
    }

    /// Stores a change of a delivery and tells the application (not of
    /// INIM's own payloads).
    fn fate(
        &mut self,
        group: &[u8],
        app: &str,
        npub: &Npub,
        fate: Fate,
        reason: Option<&'static str>,
        now: u64,
    ) -> Result<()> {
        if !self
            .db
            .set_fate(group, app, npub, fate, reason, now / 1000)?
        {
            return Ok(());
        }
        let state = match fate {
            Fate::Received => DeliveryState::Received,
            Fate::Delivered => DeliveryState::Delivered,
            Fate::Failed => DeliveryState::Failed,
            // going again: for the user it is on its way still
            Fate::Waiting | Fate::Again => return Ok(()),
        };
        if fate == Fate::Failed {
            self.bump("delivery_failed");
        }
        if self.db.own_kind(group, app)? != Some(INIM_APP_KIND) {
            self.events.push(NodeEvent::Delivery {
                group: group.to_vec(),
                app_event_id: app.to_owned(),
                npub: *npub,
                state,
                reason: reason.map(str::to_owned),
            });
        }
        Ok(())
    }

    /// The members an application message of mine will not reach any more:
    /// they left, or [`crate::SYNC_WINDOW_MS`] passed since the first member
    /// had it.
    pub(super) fn maintain_app_targets(&mut self, now: u64) -> Result<()> {
        let mut rosters: BTreeMap<Vec<u8>, Option<Vec<MemberId>>> = BTreeMap::new();
        for f in self.host.engine.outbound_fanouts()? {
            let (Some(a), Some(gid)) = (f.application_message(), f.group_id()) else {
                continue;
            };
            let (app, gid) = (a.app_event_id.clone(), gid.clone());
            let accepted = f
                .target_statuses()
                .iter()
                .any(|s| matches!(s, FanoutTargetStatus::Accepted));
            let old = accepted
                && f.first_attempt_at_ms()
                    .is_some_and(|t| now >= t.saturating_add(SYNC_WINDOW_MS));
            if !rosters.contains_key(gid.as_slice()) {
                let r = self.host.storage.committed_roster(&gid)?;
                rosters.insert(gid.as_slice().to_vec(), r.map(|r| r.members.ids().to_vec()));
            }
            let roster = rosters.get(gid.as_slice()).and_then(Option::as_ref);
            for i in f.outstanding_target_indexes() {
                let Some(m) = f.target_endpoint(i).and_then(|e| member_of(e).ok()) else {
                    continue;
                };
                let left = roster.is_some_and(|r| !r.contains(&m));
                let reason = match (left, old) {
                    (true, _) => "left",
                    (false, true) => "expired",
                    _ => continue,
                };
                let Some(peer) = npub_of(&m) else { continue };
                self.bump("abandoned_targets");
                self.failed(gid.as_slice(), &app, &peer, reason, now)?;
                self.host.fail_target(f.message_id(), &m)?;
                if let Ok(w) = <[u8; 32]>::try_from(f.message_id().as_slice()) {
                    self.link.remove(&peer, &frame_id_of(&w));
                }
            }
        }
        // To be encrypted again, and it never came to that (the group is not
        // to be repaired, or this device lags behind for good).
        let long_ago = (now / 1000).saturating_sub(SYNC_WINDOW_MS / 1000);
        for (group, app, npub) in self.db.stale_again(long_ago)? {
            self.failed(&group, &app, &npub, "expired", now)?;
        }
        let link = &self.link;
        self.deliveries
            .holding
            .retain(|(p, w), _| link.has_frame(p, &frame_id_of(w)));
        self.deliveries.outbox_go = self.deliveries.outbox.clone();
        self.deliveries.outbox_go.extend(self.db.queued_groups()?);
        // places older than anything that is still retried
        let before = (now / 1000).saturating_sub(4 * SYNC_WINDOW_MS / 1000);
        self.db.prune_own_events(before)?;
        Ok(())
    }

    // ------------------------------------------------- for the application

    /// How far my message `app_event_id` in `group` got at each recipient.
    /// Empty while it waits for the engine: its recipients are those of the
    /// epoch it is encrypted in.
    pub fn deliveries(&self, group: &[u8], app_event_id: &str) -> Result<Vec<Delivery>> {
        let wires = self.db.own_wires(group, app_event_id)?;
        Ok(self
            .db
            .deliveries(group, app_event_id)?
            .into_iter()
            .map(|d| Delivery {
                npub: d.npub,
                state: match d.fate {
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
                reason: d.reason,
                at: d.updated_at,
            })
            .collect())
    }

    /// Sends a message again to the recipients it failed at, the same
    /// message: whoever has it does not see it twice. One that is
    /// invalidated (it was sent on a branch of the group that lost) goes to
    /// all its recipients: those that had it lost it with the branch.
    pub fn send_again(&mut self, group: &[u8], app_event_id: &str, now: u64) -> Result<()> {
        self.alive()?;
        let lost = self.db.own_invalidated(group, app_event_id)? == Some(true);
        if self.db.send_again(group, app_event_id, lost, now / 1000)? == 0 {
            return Err(NodeError::Refused("nothing_failed"));
        }
        self.outbox_add(group);
        self.pump(now)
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
        self.link.waiting(peer)
    }
}

/// The engine's word that this device is not in the group.
fn out_of_group(e: &EngineError) -> bool {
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

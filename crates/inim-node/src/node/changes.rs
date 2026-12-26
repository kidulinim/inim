//! Own changes of groups (Phase 5 patch 2; ADR-021 items 6, 7 and 12,
//! `docs/plans/p5-plan.md` §5).
//!
//! **A change waits for its turn.** MLS allows a member one change of a group
//! at a time, and that one is only made when another member has it. A second
//! change was refused until now, also the removal of a member. Now every
//! change is stored first and made in its turn, over restarts, among the
//! messages in the order the user wrote them: a message written after "remove
//! Bob" is encrypted when Bob is out, one written before "invite Bob" before
//! he is in.
//!
//! **An invitation waits for the invited.** Its KeyPackage is asked for as
//! long as it takes; who is there first is not kept waiting for the others.
//!
//! **What became of a change is said**, by event and in [`Node::changes`]:
//! also when the engine refuses it later, or gives it up because another
//! member's change won.

use inim_mls::cgka_traits::engine::{SendIntent, SendResult};
use inim_mls::cgka_traits::error::EngineError;
use inim_mls::cgka_traits::storage::{OutboundFanoutStorage, OutboundIntentStorage};
use inim_mls::cgka_traits::types::{GroupId, MessageId};
use inim_mls::host::{Acked, HostError};

use super::delivery::Handed;
use super::*;
use crate::db::{ChangeKind, ChangeMember, ChangeRow, Stage};
use crate::{CHANGE_MEMORY_S, GATHER_MS, KP_TRIES, REFRESH_AGE_S, REFRESH_MESSAGES};

/// Operations that live in memory only have ids from here on (those of the
/// table `changes` are small).
pub(super) const MEMORY_OPS: OpId = 1 << 48;

/// How far a change of a group got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChangeState {
    /// An invited member has not sent its KeyPackage yet (it is away).
    Gathering,
    /// It waits for its turn: behind messages and changes made before it, or
    /// until the group has settled.
    Queued,
    /// It is made and on its way; it counts when the first member has it.
    Sent,
    Applied,
    /// It will not happen; see the reason.
    Failed,
    /// Withdrawn before it was made.
    Cancelled,
}

/// One of my changes ([`Node::changes`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub id: OpId,
    /// `None`: a group to be founded.
    pub group: Option<Vec<u8>>,
    pub kind: ChangeKind,
    /// The new name, or that of the group to be founded.
    pub name: Option<String>,
    /// Whom it is about.
    pub members: Vec<Npub>,
    pub state: ChangeState,
    /// For [`ChangeState::Failed`]: `not_admin`, `not_a_member` (I am not,
    /// any more), `unknown_member`, `no_admin_left`, `access_revoked`,
    /// `conflict` (another member changed the same thing first), `abandoned`
    /// (it lost to others' changes three times), `kp_invalid`,
    /// `engine_refused`, `conversation_closed` (the contact was added again,
    /// and this was its conversation before).
    pub reason: Option<String>,
    /// When it was asked for, and when it got where it is, in seconds.
    pub made_at: u64,
    pub at: u64,
}

/// What the node keeps in memory for this module.
#[derive(Default)]
pub(super) struct Changes {
    /// Gathering changes that go with whom they have at this time.
    go_at: BTreeMap<OpId, u64>,
    /// When the engine wants fresh KeyPackages for an invitation that lost.
    reinvite_at: Option<u64>,
    /// Members that cannot be invited, and why.
    lost: Vec<(OpId, Npub, &'static str)>,
    /// Groups where I made a message: whether it is time for new keys.
    used: BTreeSet<Vec<u8>>,
    /// The engine refused new keys: not again before.
    no_refresh: BTreeMap<Vec<u8>, u64>,
    /// Commits nobody is owed: made as soon as they are frozen.
    unowed: Vec<MessageId>,
    /// `(group, member)`: it could not join from its invitation.
    without: BTreeSet<(Vec<u8>, Npub)>,
    /// Those that were sent a new one.
    returning: BTreeSet<(Vec<u8>, Npub)>,
}

impl Changes {
    pub(super) fn wake(&self) -> Option<u64> {
        self.go_at.values().copied().chain(self.reinvite_at).min()
    }
}

fn kp_of(bytes: &[u8]) -> KeyPackage {
    KeyPackage::new(bytes.to_vec()).with_protocol_profile(ProtocolProfile::Current)
}

/// Why the engine will not make a change.
fn refusal(e: &NodeError) -> &'static str {
    match e {
        NodeError::AccessRevoked => "access_revoked",
        NodeError::Refused(why @ super::conversation::CLOSED) => why,
        NodeError::Host(HostError::Engine(e)) => match e {
            e if delivery::out_of_group(e) => "not_a_member",
            EngineError::NotGroupAdmin { .. } => "not_admin",
            EngineError::UnknownMember { .. } => "unknown_member",
            EngineError::AdminDepletion { .. } => "no_admin_left",
            EngineError::InvalidKeyPackageLifetime { .. }
            | EngineError::InvalidKeyPackageCapabilities { .. }
            | EngineError::InvalidAccountIdentityProof(_) => "kp_invalid",
            _ => "engine_refused",
        },
        _ => "engine_refused",
    }
}

/// Whether the error reports the device or the group's state rather than the
/// change (the engine's own line, `queued_intent_refusal.rs`).
fn not_now(e: &EngineError) -> bool {
    matches!(
        e,
        EngineError::Storage(_)
            | EngineError::Peeler(_)
            | EngineError::GroupNotHydrated(_)
            | EngineError::GroupRecoveryUnsettled { .. }
            | EngineError::GroupUnrecoverableRepairRequired { .. }
            | EngineError::ForkedEpoch { .. }
            | EngineError::QueuedOutboundAtCapacity { .. }
            | EngineError::WelcomeRatchetTreeUnavailable
            | EngineError::UnknownPending
    )
}

impl Node {
    // ------------------------------------------------ for the application

    /// My changes: those under way, and for 14 days those that ended.
    pub fn changes(&self) -> Result<Vec<Change>> {
        let mut out = Vec::new();
        for r in self.db.changes(true)? {
            if r.kind == ChangeKind::Refresh {
                continue;
            }
            out.push(Change {
                id: r.id,
                members: self
                    .db
                    .change_members(r.id)?
                    .into_iter()
                    .map(|m| m.npub)
                    .collect(),
                group: r.group_id,
                kind: r.kind,
                name: r.name,
                state: match r.stage {
                    Stage::Gathering => ChangeState::Gathering,
                    Stage::Queued | Stage::Engine => ChangeState::Queued,
                    Stage::Sent => ChangeState::Sent,
                    Stage::Applied => ChangeState::Applied,
                    Stage::Failed => ChangeState::Failed,
                },
                reason: r.reason,
                made_at: r.made_at,
                at: r.updated_at,
            });
        }
        Ok(out)
    }

    /// Withdraws a change that is not made yet. One that is made may be with
    /// others already: refused (`already_sent`).
    pub fn cancel_change(&mut self, id: OpId, now: u64) -> Result<()> {
        self.begin(now)?;
        let row = self
            .db
            .change(id)?
            .filter(|r| r.kind != ChangeKind::Refresh)
            .ok_or(NodeError::Refused("no_such_change"))?;
        match row.stage {
            Stage::Gathering | Stage::Queued => {}
            Stage::Engine => {
                let (Some(g), Some(i)) = (&row.group_id, &row.intent) else {
                    return Err(NodeError::Refused("already_sent"));
                };
                let gid = GroupId::new(g.clone());
                if !self
                    .host
                    .withdraw_intent(&gid, &MessageId::new(i.clone()))?
                {
                    return Err(NodeError::Refused("already_sent"));
                }
            }
            Stage::Sent | Stage::Applied | Stage::Failed => {
                return Err(NodeError::Refused("already_sent"));
            }
        }
        self.stop_fetches(id);
        self.changes.go_at.remove(&id);
        self.db.delete_change(id)?;
        self.bump("change_cancelled");
        self.tell_change(&row, ChangeState::Cancelled, None);
        if let Some(g) = &row.group_id {
            // what waited behind it
            self.look_at_outbox(g);
        }
        self.pump(now)
    }

    fn tell_change(&mut self, r: &ChangeRow, state: ChangeState, reason: Option<&str>) {
        if r.kind != ChangeKind::Refresh {
            self.tell(NodeEvent::Change {
                change: r.id,
                group: r.group_id.clone(),
                kind: r.kind,
                state,
                reason: reason.map(str::to_owned),
            });
        }
    }

    // ------------------------------------------------------------ asking

    /// Stores a change of `group` and makes it, or leaves it waiting for its
    /// turn; what the engine refuses at once is an error, and nothing is
    /// left of it.
    pub(super) fn propose(
        &mut self,
        group: &[u8],
        kind: ChangeKind,
        name: Option<&str>,
        members: &[ChangeMember],
        now: u64,
    ) -> Result<OpId> {
        self.begin(now)?;
        self.may_change(group)?;
        let s = now / 1000;
        let id = self
            .db
            .new_change(kind, Some(group), name, false, members, s)?;
        self.db.queue_change(id, false, s)?;
        self.hit(CrashPoint::ChangeAfterStored)?;
        let row = self
            .db
            .change(id)?
            .ok_or(NodeError::Refused("no_such_change"))?;
        let handed = if self.outbox_waits(group) {
            Handed::Later
        } else {
            self.hand_change(group, &row, now)?
        };
        match handed {
            Handed::Over => {
                if self
                    .db
                    .change(id)?
                    .is_some_and(|r| r.stage == Stage::Engine)
                {
                    self.tell_change(&row, ChangeState::Queued, None);
                }
            }
            Handed::Later => {
                self.bump("change_waits");
                self.wait_in_outbox(group);
                self.tell_change(&row, ChangeState::Queued, None);
            }
            Handed::Refused(e) => {
                self.db.delete_change(id)?;
                return Err(e);
            }
        }
        self.drain_events()?;
        self.pump(now)?;
        Ok(id)
    }

    /// Whether the user can change `group` at all.
    fn may_change(&mut self, group: &[u8]) -> Result<()> {
        self.may_write(group)?;
        // `FORKED`: nothing is staged or sent until the copy is repaired
        // (spec §6.7; the engine refuses too, ADR-021 item 10).
        if self.group_status(group)? == GroupStatus::Forked {
            self.bump("send_refused_forked");
            return Err(NodeError::Refused("group_forked"));
        }
        if self.every_other_member_refused(&GroupId::new(group.to_vec()))? {
            self.bump("access_revoked_refused");
            return Err(NodeError::AccessRevoked);
        }
        Ok(())
    }

    /// Stores a founding or an invitation and asks for the KeyPackages it
    /// lacks.
    pub(super) fn propose_members(
        &mut self,
        group: Option<&[u8]>,
        name: Option<&str>,
        members: &[ChangeMember],
        now: u64,
    ) -> Result<OpId> {
        if let Some(g) = group {
            self.may_write(g)?;
        }
        let kind = if group.is_some() {
            ChangeKind::Invite
        } else {
            ChangeKind::Found
        };
        let id = self
            .db
            .new_change(kind, group, name, false, members, now / 1000)?;
        self.hit(CrashPoint::ChangeAfterStored)?;
        if let Some(row) = self.db.change(id)? {
            self.tell_change(&row, ChangeState::Gathering, None);
        }
        self.gather(id, now)?;
        self.drain_events()?;
        self.pump(now)?;
        Ok(id)
    }

    // --------------------------------------------------------- gathering

    /// Asks the members of `id` that owe a KeyPackage for it; goes on when
    /// none does.
    fn gather(&mut self, id: OpId, now: u64) -> Result<()> {
        let members = self.db.change_members(id)?;
        let lack: Vec<Npub> = members
            .iter()
            .filter(|m| m.kp.is_none())
            .map(|m| m.npub)
            .collect();
        if lack.is_empty() {
            return self.gathered(id, now);
        }
        if lack.len() < members.len() {
            self.changes.go_at.entry(id).or_insert(now + GATHER_MS);
        }
        for peer in lack {
            if !self.fetches.values().any(|f| f.op == id && f.peer == peer) {
                self.start_fetch(id, peer, 1);
            }
        }
        Ok(())
    }

    /// A KeyPackage for a stored change.
    pub(super) fn member_ready(
        &mut self,
        id: OpId,
        peer: Npub,
        kp: &KeyPackage,
        now: u64,
    ) -> Result<()> {
        if self.db.kp_taken(id, &peer, &kp.bytes)? {
            // The member gives out two at a time, and then one of them again
            // until it has joined: that one serves another invitation of
            // mine. A minute later it is asked for the next.
            self.bump("kp_taken");
            return Ok(());
        }
        if !self.db.set_member_kp(id, &peer, &kp.bytes)? {
            // cancelled meanwhile
            return Ok(());
        }
        self.gather(id, now)
    }

    /// `peer` cannot be invited with `id`.
    pub(super) fn member_lost(&mut self, id: OpId, peer: Npub, reason: &'static str) {
        self.changes.lost.push((id, peer, reason));
    }

    fn drop_member(&mut self, id: OpId, peer: Npub, why: &'static str, now: u64) -> Result<()> {
        let Some(row) = self.db.change(id)? else {
            return Ok(());
        };
        if row.stage != Stage::Gathering {
            return Ok(());
        }
        self.bump("member_not_invited");
        self.db.drop_change_member(id, &peer)?;
        if self.db.change_members(id)?.is_empty() {
            return self.change_failed(&row, why, now);
        }
        self.gather(id, now)
    }

    /// Every KeyPackage that `id` waits for is here, or the wait is over: the
    /// others are invited when they are heard.
    fn gathered(&mut self, id: OpId, now: u64) -> Result<()> {
        self.changes.go_at.remove(&id);
        let Some(row) = self.db.change(id)? else {
            return Ok(());
        };
        match (&row.kind, &row.group_id) {
            (ChangeKind::Found, _) => self.found(&row, now),
            (_, Some(group)) => {
                self.split(id, None, now)?;
                self.db.queue_change(id, false, now / 1000)?;
                self.outbox_add(group);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// The members of `id` still to be heard get an invitation of their own.
    fn split(&mut self, id: OpId, group: Option<&[u8]>, now: u64) -> Result<()> {
        let Some(new) = self.db.split_change(id, group, now / 1000)? else {
            return Ok(());
        };
        self.bump("invited_later");
        for f in self.fetches.values_mut().filter(|f| f.op == id) {
            f.op = new;
        }
        if let Some(row) = self.db.change(new)? {
            self.tell_change(&row, ChangeState::Gathering, None);
        }
        self.gather(new, now)
    }

    /// Founds the group of `row` with those whose KeyPackages are here.
    fn found(&mut self, row: &ChangeRow, now: u64) -> Result<()> {
        let mut kps = Vec::new();
        let mut admins = Vec::new();
        for m in self.db.change_members(row.id)? {
            if let Some(kp) = &m.kp {
                kps.push(kp_of(kp));
                if m.admin {
                    admins.push(m.npub);
                }
            }
        }
        let known: Vec<Vec<u8>> = self.all_groups()?;
        self.db
            .set_change_known(row.id, &pack(&known), now / 1000)?;
        let name = row.name.clone().unwrap_or_default();
        match self.found_group(&name, kps, &admins) {
            Ok((gid, w)) => {
                self.hit(CrashPoint::FoundedBeforeStored)?;
                self.founded(row, gid.as_slice(), now)?;
                self.dispatch(w, now)
            }
            Err(_) => {
                self.bump("create_refused");
                self.change_failed(row, "engine_refused", now)
            }
        }
    }

    fn all_groups(&self) -> Result<Vec<Vec<u8>>> {
        Ok(self
            .host
            .storage
            .list_groups()?
            .iter()
            .map(|g| g.as_slice().to_vec())
            .collect())
    }

    /// The founding `row` made `group`.
    fn founded(&mut self, row: &ChangeRow, group: &[u8], now: u64) -> Result<()> {
        let s = now / 1000;
        self.db.set_change_group(row.id, group, s)?;
        self.split(row.id, Some(group), now)?;
        self.db.end_change(row.id, None, s)?;
        self.wake(group, now);
        self.tell(NodeEvent::GroupCreated {
            op: row.id,
            group: group.to_vec(),
        });
        if let Some(row) = self.db.change(row.id)? {
            self.tell_change(&row, ChangeState::Applied, None);
        }
        Ok(())
    }

    // ------------------------------------------------------------ making

    /// What the engine is asked for; `None`: there is nothing to do.
    fn intent_of(&self, gid: &GroupId, row: &ChangeRow) -> Result<Option<SendIntent>> {
        let members = self.db.change_members(row.id)?;
        let group_id = gid.clone();
        Ok(match row.kind {
            ChangeKind::Rename => Some(SendIntent::UpdateGroupData {
                group_id,
                name: row.name.clone(),
                description: None,
            }),
            ChangeKind::Remove => Some(SendIntent::RemoveMembers {
                group_id,
                members: members.iter().map(|m| member(&m.npub)).collect(),
            }),
            ChangeKind::Invite => Some(SendIntent::Invite {
                group_id,
                key_packages: members
                    .iter()
                    .filter_map(|m| m.kp.as_deref().map(kp_of))
                    .collect(),
                initial_admins: members
                    .iter()
                    .filter(|m| m.admin)
                    .map(|m| member(&m.npub))
                    .collect(),
            }),
            ChangeKind::Refresh => Some(SendIntent::SelfUpdate { group_id }),
            ChangeKind::Found => None,
        })
    }

    /// Whether the engine can be asked for a change of `gid` now.
    pub(super) fn stable(&self, gid: &GroupId) -> bool {
        self.host
            .engine
            .epoch_state(gid)
            .is_none_or(|s| s.is_stable())
    }

    /// Gives a change whose turn it is to the engine: made and sent, or kept
    /// by the engine until the group has settled.
    pub(super) fn hand_change(
        &mut self,
        group: &[u8],
        row: &ChangeRow,
        now: u64,
    ) -> Result<Handed> {
        if let Err(e) = self.may_change(group) {
            return Ok(Handed::Refused(e));
        }
        let gid = GroupId::new(group.to_vec());
        if !self.stable(&gid) {
            // one of mine is not with anybody yet
            return Ok(Handed::Later);
        }
        let Some(intent) = self.intent_of(&gid, row)? else {
            self.db.delete_change(row.id)?;
            return Ok(Handed::Over);
        };
        let result = match self.host.engine.send(intent) {
            Ok(r) => r,
            Err(e) => {
                let held = not_now(&e)
                    || matches!(e, EngineError::InvalidTransition(_)) && !self.stable(&gid);
                return Ok(if held {
                    Handed::Later
                } else {
                    Handed::Refused(e.into())
                });
            }
        };
        self.hit(CrashPoint::AfterSendBeforeFreeze)?;
        let s = now / 1000;
        match result {
            SendResult::NoChange { .. } => {
                // the group is that way already
                if self.db.end_change(row.id, None, s)? {
                    self.tell_change(row, ChangeState::Applied, None);
                }
            }
            SendResult::Queued { intent_id, .. } => {
                self.bump("change_with_engine");
                self.db
                    .set_change_engine(row.id, Some(intent_id.as_slice()), s)?;
            }
            r => {
                let fanout = self.host.freeze_change(&gid, row.id, r, now)?;
                self.hit(CrashPoint::AfterFreezeBeforeTransmit)?;
                self.record_frozen(now)?;
                let mut w = Collect::default();
                if let Some(mut f) = fanout {
                    self.host.transmit(&mut f, now, &mut w)?;
                }
                self.dispatch(w, now)?;
            }
        }
        if row.kind == ChangeKind::Invite {
            self.tell(NodeEvent::Invited {
                op: row.id,
                group: group.to_vec(),
            });
        }
        self.wake(group, now);
        Ok(Handed::Over)
    }

    /// The commit of the change `id`, or of the engine's queue entry
    /// `intent`, is made.
    pub(super) fn change_made(
        &mut self,
        id: Option<u64>,
        intent: Option<&MessageId>,
        group: &[u8],
        wire: &[u8; 32],
        now: u64,
    ) -> Result<()> {
        let row = match (id, intent) {
            (Some(id), _) => self.db.change(id)?,
            (None, Some(i)) => self.db.change_by_intent(group, i.as_slice())?,
            (None, None) => None,
        };
        if let Some(row) = row
            && self.db.set_change_sent(row.id, wire, now / 1000)?
        {
            self.tell_change(&row, ChangeState::Sent, None);
        }
        Ok(())
    }

    /// The first member has the commit `wire`: it counts.
    pub(super) fn change_applied(&mut self, wire: &[u8], now: u64) -> Result<()> {
        if let Some(row) = self.db.change_by_wire(wire)?
            && row.stage == Stage::Sent
            && self.db.end_change(row.id, None, now / 1000)?
        {
            self.tell_change(&row, ChangeState::Applied, None);
        }
        Ok(())
    }

    /// The engine refuses a change the user was told is waiting.
    pub(super) fn change_refused(
        &mut self,
        row: &ChangeRow,
        e: &NodeError,
        now: u64,
    ) -> Result<()> {
        self.bump("change_refused");
        self.change_failed(row, refusal(e), now)
    }

    /// A change of a conversation that was closed.
    pub(super) fn change_closed(&mut self, row: &ChangeRow, now: u64) -> Result<()> {
        self.change_failed(row, super::conversation::CLOSED, now)
    }

    fn change_failed(&mut self, row: &ChangeRow, reason: &'static str, now: u64) -> Result<()> {
        if !self.db.end_change(row.id, Some(reason), now / 1000)? {
            return Ok(());
        }
        self.stop_fetches(row.id);
        self.changes.go_at.remove(&row.id);
        if row.kind == ChangeKind::Refresh {
            if let Some(g) = &row.group_id {
                self.changes
                    .no_refresh
                    .insert(g.clone(), now + 24 * 3_600_000);
            }
            return Ok(());
        }
        if matches!(row.kind, ChangeKind::Found | ChangeKind::Invite) {
            self.tell(NodeEvent::OpFailed { op: row.id, reason });
        }
        self.tell_change(row, ChangeState::Failed, Some(reason));
        Ok(())
    }

    /// The branch with my commit lost, and the engine decided what becomes
    /// of the change.
    pub(super) fn change_superseded(
        &mut self,
        report: &SupersededIntentReport,
        now: u64,
    ) -> Result<()> {
        let Some(row) = self.db.change_by_wire(report.commit_id.as_slice())? else {
            return Ok(());
        };
        let s = now / 1000;
        match report.outcome {
            SupersededIntentOutcome::Reissued => {
                let intent = self.unknown_intent(report.group_id.as_slice())?;
                self.db.set_change_engine(row.id, intent.as_deref(), s)?;
                self.tell_change(&row, ChangeState::Queued, Some("superseded"));
            }
            SupersededIntentOutcome::ReinviteRequired => {
                self.db.set_change_engine(row.id, None, s)?;
                self.tell_change(&row, ChangeState::Queued, Some("superseded"));
            }
            // it is as the user wanted it
            SupersededIntentOutcome::AlreadySatisfied => {
                if self.db.end_change(row.id, None, s)? {
                    self.tell_change(&row, ChangeState::Applied, None);
                }
            }
            SupersededIntentOutcome::Conflict => self.change_failed(&row, "conflict", now)?,
            SupersededIntentOutcome::Abandoned => self.change_failed(&row, "abandoned", now)?,
            SupersededIntentOutcome::NotMember => self.change_failed(&row, "not_a_member", now)?,
        }
        Ok(())
    }

    /// The newest change in the engine's queue that none of my rows knows.
    fn unknown_intent(&self, group: &[u8]) -> Result<Option<Vec<u8>>> {
        let gid = GroupId::new(group.to_vec());
        for q in self
            .host
            .storage
            .list_queued_outbound_intents(&gid)?
            .into_iter()
            .rev()
        {
            if !matches!(q.intent, SendIntent::AppMessage { .. })
                && self.db.change_by_intent(group, q.id.as_slice())?.is_none()
            {
                return Ok(Some(q.id.as_slice().to_vec()));
            }
        }
        Ok(None)
    }

    /// The engine dropped `intent`: if it was a change of mine, it takes its
    /// turn again, and the engine then says what is wrong with it.
    pub(super) fn change_given_back(&mut self, group: &[u8], intent: &[u8]) -> Result<bool> {
        let Some(row) = self.db.change_by_intent(group, intent)? else {
            return Ok(false);
        };
        self.bump("change_given_back");
        self.db.requeue_change(row.id)?;
        self.outbox_add(group);
        Ok(true)
    }

    // --------------------------------------------------------- new keys

    pub(super) fn group_used(&mut self, group: &[u8]) {
        self.changes.used.insert(group.to_vec());
    }

    /// After [`REFRESH_MESSAGES`] of my messages in one epoch, or a month in
    /// it, my leaf gets new keys: a new epoch. A member that missed more than
    /// 1000 of my messages in an epoch could never read another one of it
    /// (`DEFAULT_MAXIMUM_FORWARD_DISTANCE`), and keys that somebody got hold
    /// of once would be good for ever.
    fn refresh_keys(&mut self, now: u64) -> Result<()> {
        for group in std::mem::take(&mut self.changes.used) {
            let gid = GroupId::new(group.clone());
            let Ok(epoch) = self.host.engine.epoch(&gid) else {
                continue;
            };
            let (n, since) = self.db.own_in_epoch(&group, epoch.0)?;
            let old = since.is_some_and(|t| now / 1000 >= t + REFRESH_AGE_S);
            if n < REFRESH_MESSAGES && !old
                || self
                    .changes
                    .no_refresh
                    .get(&group)
                    .is_some_and(|t| now < *t)
                || self.group_status(&group)? != GroupStatus::Ok
                || self.db.open_change(&group)?
            {
                continue;
            }
            self.bump("refresh");
            let s = now / 1000;
            let id = self
                .db
                .new_change(ChangeKind::Refresh, Some(&group), None, true, &[], s)?;
            self.db.queue_change(id, true, s)?;
            self.outbox_add(&group);
        }
        Ok(())
    }

    // ------------------------------------------- members without a copy

    pub(super) fn has_no_copy(&self, group: &[u8], peer: &Npub) -> bool {
        self.changes.without.contains(&(group.to_vec(), *peer))
    }

    /// `peer` is sent an invitation to `group`.
    pub(super) fn gets_copy(&mut self, group: &[u8], peer: &Npub) -> Result<()> {
        if self.changes.without.remove(&(group.to_vec(), *peer)) {
            self.db.clear_without_copy(group, peer)?;
            self.changes.returning.insert((group.to_vec(), *peer));
        }
        Ok(())
    }

    /// `peer` joined `group`: what waited while it had no copy goes out (what
    /// it cannot read is encrypted again).
    pub(super) fn has_joined(&mut self, group: &[u8], peer: &Npub, now: u64) -> Result<()> {
        if self.changes.returning.remove(&(group.to_vec(), *peer)) {
            let mut w = Collect::default();
            self.host.resume_to(Some(&member(peer)), now, &mut w)?;
            self.dispatch(w, now)?;
        }
        Ok(())
    }

    /// `peer` can never join from the invitation `welcome` to `group`: it is
    /// not sent any more, nor is anything else of the group, and once the
    /// node invites it anew by itself.
    pub(super) fn cannot_join(
        &mut self,
        group: &[u8],
        peer: Npub,
        welcome: &[u8; 32],
        now: u64,
    ) -> Result<()> {
        self.bump("welcome_unusable_there");
        self.host
            .withdraw_welcome(&MessageId::new(welcome.to_vec()))?;
        if group.is_empty() {
            return Ok(());
        }
        let s = now / 1000;
        self.db.set_without_copy(group, &peer, s)?;
        self.changes.without.insert((group.to_vec(), peer));
        self.tell(NodeEvent::WelcomeFailed {
            group: group.to_vec(),
            to: peer,
        });
        if !self.db.invited_anew(group, &peer)? {
            self.invite_anew(group, peer, now)?;
        }
        // what is on its way to it
        for (frame, what) in self.link.frames_to(&peer) {
            if let What::Group { id, group: g } = &what
                && g == group
            {
                self.link.remove(&peer, &frame);
                self.no_copy_there(group, peer, id, now)?;
            }
        }
        if !self.db.being_invited(group, &peer)? {
            self.fail_open(group, &peer, "not_joined", now)?;
        }
        Ok(())
    }

    /// Brings a member back whose copy of the group will not come together
    /// with mine by itself ([`Self::rifts`]): it is removed and invited anew.
    /// Its user is asked whether to take the invitation (a rejoin offer), and
    /// what it wrote since the two parted goes again then. Refused
    /// (`other_side_leads`) on the side of a split that the others should not
    /// come to: if both sides did this, they would change places.
    pub fn bring_back(&mut self, group: &[u8], npub: Npub, now: u64) -> Result<()> {
        self.begin(now)?;
        self.may_write(group)?;
        if !self.is_admin(group, &self.npub)? {
            return Err(NodeError::Refused("not_admin"));
        }
        if npub == self.npub
            || !self
                .host
                .recipients(&GroupId::new(group.to_vec()))?
                .contains(&member(&npub))
        {
            return Err(NodeError::Refused("not_a_member"));
        }
        if self
            .rifts(group)?
            .iter()
            .any(|r| r.kind != RiftKind::Behind && !r.leads)
        {
            return Err(NodeError::Refused("other_side_leads"));
        }
        if self.db.being_invited(group, &npub)? {
            return Ok(());
        }
        self.invite_anew(group, npub, now)?;
        self.pump(now)
    }

    /// Removes `peer`, whose copy of the group is of no use, and invites it
    /// with a new KeyPackage.
    fn invite_anew(&mut self, group: &[u8], peer: Npub, now: u64) -> Result<()> {
        let s = now / 1000;
        self.bump("invited_anew");
        let who = ChangeMember {
            npub: peer,
            admin: self.is_admin(group, &peer)?,
            kp: None,
        };
        let id = self.db.new_change(
            ChangeKind::Remove,
            Some(group),
            None,
            true,
            std::slice::from_ref(&who),
            s,
        )?;
        self.db.queue_change(id, false, s)?;
        self.outbox_add(group);
        let id = self
            .db
            .new_change(ChangeKind::Invite, Some(group), None, true, &[who], s)?;
        self.gather(id, now)
    }

    fn is_admin(&self, group: &[u8], peer: &Npub) -> Result<bool> {
        Ok(self
            .host
            .engine
            .admin_pubkeys(&GroupId::new(group.to_vec()))?
            .contains(peer))
    }

    /// The group message `id` is owed to `peer`, which has no copy of the
    /// group: a message fails there; a commit stays owed, unsent, and counts
    /// at once when nobody else is in the group.
    pub(super) fn no_copy_there(
        &mut self,
        group: &[u8],
        peer: Npub,
        id: &[u8; 32],
        now: u64,
    ) -> Result<()> {
        let mid = MessageId::new(id.to_vec());
        if let Some(app) = self.db.own_event(id)?.and_then(|e| e.app_event_id) {
            if self.db.being_invited(group, &peer)? {
                // it waits with the engine until the member has a copy
                return Ok(());
            }
            self.failed(group, &app, &peer, "not_joined", now)?;
            self.host.fail_target(&mid, &member(&peer))?;
            return Ok(());
        }
        let others = self.host.recipients(&GroupId::new(group.to_vec()))?;
        if others
            .iter()
            .filter_map(npub_of)
            .all(|n| self.has_no_copy(group, &n))
        {
            self.changes.unowed.push(mid);
        }
        Ok(())
    }

    /// A commit frozen for nobody.
    pub(super) fn owed_to_nobody(&mut self, wire: MessageId) {
        self.changes.unowed.push(wire);
    }

    /// Commits no member is to get count at once: nobody could choose
    /// another branch.
    fn settle_unowed(&mut self, now: u64) -> Result<()> {
        for id in std::mem::take(&mut self.changes.unowed) {
            if self.host.settle_unowed(&id, now)? == Acked::Confirmed {
                self.bump("confirmed_alone");
                self.change_applied(id.as_slice(), now)?;
                let mut w = Collect::default();
                self.host.deliver_owed_welcomes(&mut w)?;
                self.dispatch(w, now)?;
                self.drain_events()?;
                if let Some(e) = self.db.own_event(id.as_slice())? {
                    self.look_at_outbox(&e.group_id);
                    self.wake(&e.group_id, now);
                }
            }
        }
        Ok(())
    }

    // -------------------------------------------------------- the engine

    /// Runs what this module has to do before units leave.
    pub(super) fn changes_pump(&mut self, now: u64) -> Result<()> {
        for (id, peer, why) in std::mem::take(&mut self.changes.lost) {
            self.drop_member(id, peer, why, now)?;
        }
        self.settle_unowed(now)?;
        self.refresh_keys(now)
    }

    pub(super) fn reinvite_at(&mut self, at: Option<u64>) {
        self.changes.reinvite_at = at;
    }

    /// The engine has given up the invitation that lost with `commit`.
    pub(super) fn change_abandoned(&mut self, commit: &[u8], now: u64) -> Result<()> {
        if let Some(row) = self.db.change_by_wire(commit)? {
            self.change_failed(&row, "abandoned", now)?;
        }
        Ok(())
    }

    pub(super) fn changes_tick(&mut self, now: u64) -> Result<()> {
        if self.changes.reinvite_at.is_some_and(|t| t <= now) {
            self.changes.reinvite_at = None;
            self.reinvite_due = true;
        }
        let due: Vec<OpId> = self
            .changes
            .go_at
            .iter()
            .filter(|(_, t)| **t <= now)
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            self.gathered(id, now)?;
        }
        Ok(())
    }

    /// Once a minute: KeyPackages nobody asks for any more (the answer was
    /// of no use), and changes that ended long ago.
    pub(super) fn maintain_changes(&mut self, now: u64) -> Result<()> {
        for r in self.db.changes(false)? {
            if r.stage == Stage::Gathering {
                self.gather(r.id, now)?;
            }
        }
        self.db
            .prune_changes((now / 1000).saturating_sub(CHANGE_MEMORY_S))?;
        Ok(())
    }

    /// At open: every change goes on where it was.
    pub(super) fn changes_resume(&mut self, now: u64) -> Result<()> {
        self.changes.without = self.db.all_without_copy()?.into_iter().collect();
        self.changes.unowed = self.host.unowed()?;
        let s = now / 1000;
        for r in self.db.changes(false)? {
            let group = r.group_id.clone().unwrap_or_default();
            match r.stage {
                Stage::Gathering => {
                    if let (ChangeKind::Found, Some(known)) = (r.kind, &r.known) {
                        let known = unpack(known);
                        if let Some(g) = self.all_groups()?.into_iter().find(|g| !known.contains(g))
                        {
                            self.bump("founding_adopted");
                            self.founded(&r, &g, now)?;
                            continue;
                        }
                    }
                    self.gather(r.id, now)?;
                }
                Stage::Queued => {
                    // the engine may have it, and the word was lost
                    let gid = GroupId::new(group.clone());
                    let mine = self.intent_of(&gid, &r)?;
                    let mut found = None;
                    for q in self.host.storage.list_queued_outbound_intents(&gid)? {
                        if Some(&q.intent) == mine.as_ref()
                            && self.db.change_by_intent(&group, q.id.as_slice())?.is_none()
                        {
                            found = Some(q.id);
                        }
                    }
                    match found {
                        Some(i) => {
                            self.bump("change_adopted");
                            self.db.set_change_engine(r.id, Some(i.as_slice()), s)?;
                        }
                        None => self.outbox_add(&group),
                    }
                }
                Stage::Engine if r.intent.is_none() && r.kind != ChangeKind::Invite => {
                    match self.unknown_intent(&group)? {
                        Some(i) => self.db.set_change_engine(r.id, Some(&i), s)?,
                        None => {
                            self.db.requeue_change(r.id)?;
                            self.outbox_add(&group);
                        }
                    }
                }
                Stage::Sent => {
                    let Some(wire) = r.wire_id else { continue };
                    let mid = MessageId::new(wire.to_vec());
                    let fanout = self.host.storage.outbound_fanout(&mid)?;
                    if fanout.is_some_and(|f| f.pending_ref().is_some()) {
                        continue;
                    }
                    if self.host.commit_state(&mid)?.is_some() {
                        // confirmed, or lost since: the engine tells
                        self.change_applied(&wire, now)?;
                    } else {
                        self.bump("change_undone");
                        self.db.requeue_change(r.id)?;
                        self.outbox_add(&group);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The fetches of `id` are not wanted any more.
    fn stop_fetches(&mut self, id: OpId) {
        let stale: Vec<[u8; 16]> = self
            .fetches
            .iter()
            .filter(|(_, f)| f.op == id)
            .map(|(k, _)| *k)
            .collect();
        for k in stale {
            if let Some(f) = self.fetches.remove(&k) {
                self.link.remove(&f.peer, &k);
            }
        }
    }

    /// Whether a KeyPackage that came for `f` and was of no use is asked for
    /// again.
    pub(super) fn fetch_again(&mut self, f: &Fetch, why: &'static str) {
        if f.tries < KP_TRIES {
            self.start_fetch(f.op, f.peer, f.tries + 1);
        } else if f.op >= MEMORY_OPS {
            self.fail_op(f.op, why);
        } else {
            self.member_lost(f.op, f.peer, why);
        }
    }
}

/// Group ids in one blob (each with its length in front).
fn pack(groups: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for g in groups {
        out.extend((g.len() as u32).to_be_bytes());
        out.extend(g);
    }
    out
}

fn unpack(mut b: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    while let Some((n, rest)) = b.split_first_chunk::<4>() {
        let n = u32::from_be_bytes(*n) as usize;
        let Some((g, rest)) = rest.split_at_checked(n) else {
            break;
        };
        out.push(g.to_vec());
        b = rest;
    }
    out
}

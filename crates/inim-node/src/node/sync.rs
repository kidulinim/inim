//! What a member lacks it gets from any other (Phase 5 patch P5.4; spec
//! §6.8, ADR-006, ADR-021 item 14, `docs/plans/p5-plan.md` §8).
//!
//! Until this patch a message or a change of a group came from its author
//! alone: if the author was gone, whoever had missed it waited, and behind a
//! missing change waited everything after it.
//!
//! **Every member keeps what went through the group**, as it came
//! (`group_log`), and passes on what it could open itself: that proves that
//! a member made it. Nothing else in an `EVENT` says who sent it, so the
//! frame that comes from another member is the very one its author made.
//!
//! **Two members compare, and the one who asked takes what it lacks**
//! (`SYNC_REQ`, `SYNC_RESP`). Nobody sends what was not asked for; who sees
//! in a question that the asker has something else asks in turn. The
//! comparison goes by the epochs a message can still be read in, so it is
//! small whatever the group's age. Messages are taken in the order in which
//! they can be read: a change that would make an older one unreadable waits
//! for it.
//!
//! **When**: some time after something new came to a group of three or more,
//! with a few others by turns; after a start; when a message cannot be
//! opened; when an `ACK` names a state of the group this device is not in;
//! when somebody is heard who could not be asked; and every day or two, so
//! that whoever hears nothing learns whether there is nothing to hear.
//!
//! **Whoever was removed** gets what there is up to its removal, and so
//! learns of it.
//!
//! **Copies that will not come together** are found by the same comparison
//! ([`Rift`]): the user is told, and an admin can bring the member back.

use inim_mls::cgka_traits::engine::GroupStateChange;
use inim_wire::sync::{
    SYNC_MAX_HELD, SYNC_MAX_LISTED, SYNC_MAX_WANTED, SYNC_MAX_WAY, SYNC_PARTS, sync_print,
};
use inim_wire::{SyncAsk, SyncBucket, SyncFrom, SyncList, SyncOutcome, SyncReq, SyncResp};

use super::*;
use crate::db::{Keep, LogEntry, Logged, RiftRow};
use crate::{
    PAST_EPOCHS, SWEEP_MS, SYNC_AHEAD, SYNC_ANSWER_MS, SYNC_ASTRAY_MS, SYNC_BACK_MS, SYNC_BYTES,
    SYNC_CHANGES, SYNC_CHANGES_MS, SYNC_DOOR_MS, SYNC_GAP_MS, SYNC_HELD_MS, SYNC_IDLE_MS,
    SYNC_LISTED_MS, SYNC_MESSAGES, SYNC_NEXT_MS, SYNC_PER_MIN, SYNC_QUIET_MS, SYNC_REACT_MS,
    SYNC_SEND_MS, SYNC_SPLIT, SYNC_UNEVEN_MS, SYNC_WINDOW_MS,
};

/// A state of a group: its epoch, and the name of the branch there.
type State = (u64, [u8; 8]);

type Fid = [u8; 16];

/// Frames of one group held unopened that are kept in the log.
const MAX_UNOPENED: usize = 1_024;

/// Why a member's copy of a group and mine will not come together by
/// themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiftKind {
    /// Both went further on branches of their own than either can go back.
    Split,
    /// I lack a change that this member has no more, nor anybody else who was
    /// there within a day.
    Behind,
    /// It says I am not in the group, and what it has does not convince my
    /// copy; or nobody I reach knows a group in which I am.
    Removed,
}

impl RiftKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RiftKind::Split => "split",
            RiftKind::Behind => "behind",
            RiftKind::Removed => "removed",
        }
    }

    pub(crate) fn of(s: &str) -> RiftKind {
        match s {
            "behind" => RiftKind::Behind,
            "removed" => RiftKind::Removed,
            _ => RiftKind::Split,
        }
    }
}

/// A member whose copy of a group and mine will not come together
/// ([`Node::rifts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rift {
    pub npub: Npub,
    pub kind: RiftKind,
    /// The branch the others should come to is mine: an admin of it can
    /// bring them back ([`Node::bring_back`]).
    pub leads: bool,
}

/// A question under way.
struct Ask {
    peer: Npub,
    frame: Fid,
    asked: u64,
    /// Given up then.
    until: u64,
    /// What was asked for and has not come; `None`: a comparison.
    want: Option<BTreeSet<Fid>>,
}

/// A comparison that brought nothing.
#[derive(Clone, Copy)]
struct Vain {
    at: u64,
    /// Where I was.
    mine: State,
    /// Where the other was, if it said so.
    theirs: Option<State>,
    /// It said that I am not in the group.
    removed: bool,
    /// It has all that I have, as far as I know: what it does with it is
    /// up to its copy, and not to what is still on its way there.
    even: bool,
}

/// The comparisons of one group.
#[derive(Default)]
struct Round {
    /// The next round begins then.
    start: Option<u64>,
    /// Nothing came for it to begin: it is the look now and then.
    idle: bool,
    /// The next question of the round that runs.
    due: Option<u64>,
    /// Whom to ask next, if there is somebody in particular.
    with: Option<Npub>,
    /// Who is asked once more later, and when.
    again: BTreeMap<Npub, u64>,
    /// When those who were brought back and are still listed as apart are
    /// asked again.
    look: Option<u64>,
    /// How many are still to be asked in this round.
    left: u32,
    /// Asked in this round.
    tried: BTreeSet<Npub>,
    /// Could not be asked: they are when they are heard.
    missed: BTreeSet<Npub>,
    /// The answer was cut there.
    after: Option<(u64, u64)>,
    ask: Option<Ask>,
    began: Option<u64>,
    /// How often in a row the same member was asked for more and there was
    /// nothing that can be taken yet.
    stuck: u32,
    vain: BTreeMap<Npub, Vain>,
    /// Where I was when these were further on my own way, and had not the
    /// change that leads on from there.
    behind: Option<(State, BTreeSet<Npub>)>,
    /// Since when I am there and nobody helps.
    behind_since: Option<(State, u64)>,
    /// These know no group in which I am.
    denied: BTreeSet<Npub>,
    /// Up to this epoch nothing is lacking, as far as somebody who was
    /// further on could tell. The messages of this one can still be read
    /// after [`PAST_EPOCHS`] changes; the next one has to wait
    /// ([`Node::sync_door`]).
    sure: Option<u64>,
    /// Messages somebody named and that did not come yet, with their epochs:
    /// so much older is what the door waits for.
    expected: BTreeMap<Fid, u64>,
    /// Since when a change waits at the door, and nothing came.
    knocked: Option<u64>,
    /// What each asked last, in short, and the one I found nothing for.
    asked: BTreeMap<Npub, [u8; 8]>,
    answered: BTreeMap<Npub, [u8; 8]>,
}

/// What the node keeps in memory for this module.
#[derive(Default)]
pub(super) struct Syncs {
    rounds: BTreeMap<Vec<u8>, Round>,
    /// Members of each group, me included (until it moves).
    sizes: BTreeMap<Vec<u8>, usize>,
    /// Frames of the log that may still be opened, and their groups.
    unopened: BTreeMap<[u8; 32], Vec<u8>>,
    /// Mine that have not left for anybody.
    inside: BTreeSet<[u8; 32]>,
    /// Groups whose unopened frames the engine is handed once more: which of
    /// them waited at the door is not known after a start, and by itself the
    /// engine tries none twice in the same state.
    retry: BTreeSet<Vec<u8>>,
    /// Those a comparison is owed as soon as they are heard.
    missed: BTreeSet<Npub>,
    /// Groups whose log grew since it was pruned.
    grown: BTreeSet<Vec<u8>>,
    /// Groups with a rift.
    rifts: BTreeSet<Vec<u8>>,
    /// Questions of each peer: (minute, how many).
    rate: BTreeMap<Npub, (u64, u32)>,
    /// When it is looked at next, and that of every group.
    sweep_at: u64,
    all_at: u64,
    /// For a test: nobody is asked.
    #[cfg(feature = "sim")]
    off: bool,
}

impl Syncs {
    fn round(&mut self, group: &[u8]) -> &mut Round {
        self.rounds.entry(group.to_vec()).or_default()
    }

    pub(super) fn wake(&self) -> Option<u64> {
        #[cfg(feature = "sim")]
        if self.off {
            return None;
        }
        if !self.retry.is_empty() {
            return Some(0);
        }
        self.rounds
            .values()
            .flat_map(|r| {
                let next = match &r.ask {
                    Some(a) => Some(a.until),
                    None => r
                        .start
                        .into_iter()
                        .chain(r.due)
                        .chain(r.look)
                        .chain(r.again.values().copied())
                        .min(),
                };
                let door = r.knocked.map(|t| t.saturating_add(SYNC_DOOR_MS));
                next.into_iter().chain(door)
            })
            .min()
    }

    /// Whether a change of some group waits to be let in.
    pub(super) fn at_door(&self) -> bool {
        !self.retry.is_empty() || self.rounds.values().any(|r| r.knocked.is_some())
    }

    /// One of mine is not kept any more.
    pub(super) fn gone(&mut self, wire: &[u8; 32]) {
        self.inside.remove(wire);
    }

    /// Whether something of `group` may still be opened.
    pub(super) fn waits(&self, group: &[u8]) -> bool {
        self.unopened.values().any(|g| g == group)
    }

    /// The members of `group` may have changed.
    pub(super) fn moved(&mut self, group: &[u8]) {
        self.sizes.remove(group);
    }
}

/// How many are asked after something came to a group with `others` other
/// members: everybody in a small one, and in a larger one so many that
/// nobody is left out for long.
fn turns(others: usize) -> u32 {
    let n = others.max(1) as u32;
    n.min(3 + n.ilog2())
}

fn buckets(rows: &[LogEntry]) -> Vec<SyncBucket> {
    let mut out = Vec::new();
    for of_epoch in rows.chunk_by(|a, b| a.epoch == b.epoch) {
        let epoch = of_epoch[0].epoch;
        if of_epoch.len() <= SYNC_SPLIT {
            out.push(SyncBucket {
                epoch,
                part: None,
                print: sync_print(of_epoch.iter().map(|r| &r.id)),
            });
            continue;
        }
        for of_part in of_epoch.chunk_by(|a, b| a.id[0] >> 4 == b.id[0] >> 4) {
            out.push(SyncBucket {
                epoch,
                part: Some(u64::from(of_part[0].id[0] >> 4)),
                print: sync_print(of_part.iter().map(|r| &r.id)),
            });
        }
    }
    out
}

/// What of `mine` (in order of epoch and id, without what the asker holds
/// unopened) is in buckets that differ from the asker's, and whether any
/// does.
fn differing(mine: &[LogEntry], theirs: &[SyncBucket]) -> (Vec<LogEntry>, bool) {
    let mut epochs: BTreeMap<u64, (Vec<LogEntry>, Vec<&SyncBucket>)> = BTreeMap::new();
    for r in mine {
        epochs.entry(r.epoch).or_default().0.push(*r);
    }
    for b in theirs {
        epochs.entry(b.epoch).or_default().1.push(b);
    }
    let mut out = Vec::new();
    let mut differs = false;
    for (rows, buckets) in epochs.into_values() {
        if let [b] = buckets[..]
            && b.part.is_none()
        {
            if sync_print(rows.iter().map(|r| &r.id)) != b.print {
                differs = true;
                out.extend(rows);
            }
            continue;
        }
        for p in 0..SYNC_PARTS {
            let of_part: Vec<LogEntry> = rows
                .iter()
                .filter(|r| u64::from(r.id[0] >> 4) == p)
                .copied()
                .collect();
            let same = match buckets.iter().find(|b| b.part == Some(p)) {
                Some(b) => sync_print(of_part.iter().map(|r| &r.id)) == b.print,
                None => of_part.is_empty(),
            };
            if !same {
                differs = true;
                out.extend(of_part);
            }
        }
    }
    (out, differs)
}

/// What to ask for of `lack` now, in this order. All of an epoch before the
/// next, messages before changes, each in the order they were listed; a
/// change waits while a message is lacking that could not be read any more
/// behind it; and nothing is taken that is too far ahead of the epoch this
/// device is in.
fn batch(mut lack: Vec<(u64, bool, Fid)>, epoch: u64) -> Vec<Fid> {
    lack.sort_by_key(|(e, app, _)| (*e, !*app));
    let oldest = lack.iter().filter(|l| l.1).map(|l| l.0).min();
    lack.iter()
        .take_while(|(e, app, _)| {
            *e <= epoch + SYNC_AHEAD
                && (*app || oldest.is_none_or(|o| *e < o.saturating_add(PAST_EPOCHS)))
        })
        .take(SYNC_MAX_WANTED)
        .map(|l| l.2)
        .collect()
}

impl Node {
    // ------------------------------------------------------------ the log

    /// Whether what goes through `group` is kept for others: with two in it
    /// there is nobody to give it to.
    pub(super) fn keeps_log(&mut self, group: &[u8]) -> bool {
        if let Some(n) = self.syncs.sizes.get(group) {
            return *n > 2;
        }
        let n = self
            .host
            .recipients(&GroupId::new(group.to_vec()))
            .map_or(0, |r| r.len() + 1);
        self.syncs.sizes.insert(group.to_vec(), n);
        n > 2
    }

    /// Keeps what this device made for a group. `left`: it is outside.
    #[expect(clippy::too_many_arguments, reason = "one frame, all of it")]
    pub(super) fn log_made(
        &mut self,
        wire: &[u8; 32],
        group: &[u8],
        epoch: u64,
        app: bool,
        recipients: usize,
        left: bool,
        now: u64,
    ) -> Result<()> {
        let made = self.host.opened(wire);
        self.host.forget_opened(wire);
        if recipients < 2 || self.is_former(group) {
            return Ok(());
        }
        // (after a crash in between only the present state is known)
        let state = match made {
            Some(o) if o.epoch == Some(epoch) => o.state,
            _ => match self.diag(group) {
                Some((e, d)) if e == epoch => d,
                _ => return Ok(()),
            },
        };
        let Some(msg) = self.host.frozen_message(&MessageId::new(wire.to_vec()))? else {
            return Ok(());
        };
        let what = Logged::Opened {
            app,
            epoch,
            state,
            content: None,
        };
        if self
            .db
            .log_put(group, wire, &what, Some(&msg.payload), left, now / 1000)?
        {
            self.syncs.grown.insert(group.to_vec());
            if !left {
                self.syncs.inside.insert(*wire);
            }
        }
        self.has_door(group, now)
    }

    /// One of mine leaves for the first time.
    pub(super) fn log_leaves(&mut self, wire: &[u8; 32]) -> Result<()> {
        if self.syncs.inside.remove(wire) {
            self.db.log_goes(wire)?;
        }
        Ok(())
    }

    /// Keeps what came for `group`; `level`: what this device did with it.
    pub(super) fn log_came(
        &mut self,
        peer: Npub,
        wire: &[u8; 32],
        group: &[u8],
        body: &[u8],
        level: AckLevel,
        now: u64,
    ) -> Result<()> {
        if self.is_former(group) || self.db.own_event(wire)?.is_some() {
            return Ok(());
        }
        let what = self.logged(wire).unwrap_or(Logged::Unopened);
        let held = what == Logged::Unopened && level == AckLevel::Received;
        if held && self.syncs.unopened.values().filter(|g| *g == group).count() >= MAX_UNOPENED {
            self.bump("log_full");
            return Ok(());
        }
        // one that was not opened and never will be, or that is known from
        // before: only that it is known
        let body = (held || what != Logged::Unopened).then_some(body);
        if !self
            .db
            .log_put(group, wire, &what, body, true, now / 1000)?
        {
            return Ok(());
        }
        self.syncs.grown.insert(group.to_vec());
        if held {
            self.syncs.unopened.insert(*wire, group.to_vec());
            self.sync_soon(group, peer, now + SYNC_HELD_MS, now);
        } else {
            self.is_there(group, wire, now)?;
        }
        self.sync_new(group, now);
        self.has_door(group, now)
    }

    /// `group` has a door from the first frame on that goes through it.
    fn has_door(&mut self, group: &[u8], now: u64) -> Result<()> {
        if self.syncs.round(group).sure.is_none() {
            self.sync_door(group, now)?;
        }
        Ok(())
    }

    /// The frame `wire` came and this device is done with it.
    fn is_there(&mut self, group: &[u8], wire: &[u8; 32], now: u64) -> Result<()> {
        let Some(r) = self.syncs.rounds.get_mut(group) else {
            return Ok(());
        };
        if r.expected.remove(&wire[..16]).is_some() {
            self.sync_door(group, now)?;
        }
        Ok(())
    }

    // ----------------------------------------------------------- the door

    /// How far `group` may go on. A message can be read for [`PAST_EPOCHS`]
    /// changes after its epoch. Somebody who was away gets the changes from
    /// whoever made them, all at once; the messages of whoever is gone come
    /// from others, and only when they are asked for. So a change is not let
    /// in before it is known that nothing is lacking that could not be read
    /// behind it. The engine keeps it meanwhile, as it keeps all it cannot
    /// read yet.
    fn sync_door(&mut self, group: &[u8], now: u64) -> Result<()> {
        #[cfg(feature = "sim")]
        let off = self.syncs.off;
        #[cfg(not(feature = "sim"))]
        let off = false;
        let from = match self.diag(group) {
            Some((epoch, _)) if !off && self.keeps_log(group) => {
                let r = self.syncs.round(group);
                let sure = *r.sure.get_or_insert(epoch);
                let oldest = r.expected.values().copied().min().unwrap_or(sure);
                Some(sure.min(oldest).saturating_add(PAST_EPOCHS))
            }
            _ => None,
        };
        if self.host.opened_log().set_door(group, from) {
            self.sync_let_in(group, now)?;
        }
        Ok(())
    }

    /// Hands the engine once more the changes of `group` that waited at the
    /// door.
    fn sync_let_in(&mut self, group: &[u8], now: u64) -> Result<()> {
        let waited = self.host.opened_log().take_refused(group);
        if let Some(r) = self.syncs.rounds.get_mut(group) {
            r.knocked = None;
        }
        self.sync_hand_in(group, &waited, now)
    }

    fn sync_hand_in(&mut self, group: &[u8], wires: &BTreeSet<Vec<u8>>, now: u64) -> Result<()> {
        if wires.is_empty() {
            return Ok(());
        }
        for (wire, body) in self.db.log_kept(group, wires)? {
            if self.host.try_again(&wire)? {
                self.bump("sync_let_in");
                continue;
            }
            let msg = TransportMessage {
                id: MessageId::new(wire.to_vec()),
                payload: body,
                timestamp: Timestamp(0),
                causal_deps: vec![],
                source: TransportSource(inim_mls::SOURCE.into()),
                envelope: TransportEnvelope::GroupMessage {
                    transport_group_id: group.to_vec(),
                },
            };
            // (what fails here its sender brings again)
            let taken = self.host.receive(msg).is_ok();
            self.bump(if taken { "sync_new_in" } else { "ingest_error" });
        }
        self.wake(group, now);
        self.look_at_held(group);
        self.look_at_outbox(group);
        self.drain_events()?;
        self.project(now)
    }

    /// Changes wait at the door of some groups: whoever is further on is
    /// asked at once what is lacking, whoever brought them first (`from`, if
    /// it just did). If nobody can tell for long, they are let in.
    pub(super) fn sync_knocks(&mut self, from: Option<Npub>, now: u64) -> Result<()> {
        for (group, one) in self.host.opened_log().refused() {
            if !self.keeps_log(&group) {
                // one of two by now: there is nobody to ask
                self.sync_door(&group, now)?;
                continue;
            }
            let epoch = self.diag(&group).map(|d| d.0);
            let by = self.has_brought(&one).or(from);
            let r = self.syncs.round(&group);
            match r.knocked {
                None => {
                    r.knocked = Some(now);
                    if by.is_some()
                        && let Some(a) = r.ask.take_if(|a| Some(a.peer) != by && a.want.is_none())
                    {
                        // whoever is asked just now may not be there: later
                        r.missed.insert(a.peer);
                        self.syncs.missed.insert(a.peer);
                        self.link.remove(&a.peer, &a.frame);
                    }
                    let r = self.syncs.round(&group);
                    r.tried.clear();
                    r.left = r.left.max(1);
                    r.with = by.or(r.with);
                    let at = now + SYNC_REACT_MS;
                    r.due = Some(r.due.map_or(at, |t| t.min(at)));
                    self.bump("sync_shut");
                }
                Some(t) if now >= t.saturating_add(SYNC_DOOR_MS) => {
                    r.sure = epoch;
                    r.expected.clear();
                    self.bump("sync_forced");
                    self.sync_door(&group, now)?;
                }
                Some(_) => {}
            }
        }
        Ok(())
    }

    fn logged(&self, wire: &[u8; 32]) -> Option<Logged> {
        let o = self.host.opened(wire)?;
        Some(Logged::Opened {
            app: o.app,
            epoch: o.epoch?,
            state: o.state,
            content: Some(o.content),
        })
    }

    /// The engine worked on these groups: what was not opened may be now.
    pub(super) fn log_look(&mut self, groups: &BTreeSet<Vec<u8>>, now: u64) -> Result<()> {
        let open: Vec<[u8; 32]> = self
            .syncs
            .unopened
            .iter()
            .filter(|(_, g)| groups.contains(*g))
            .map(|(w, _)| *w)
            .collect();
        for wire in open {
            self.log_settled(&wire, None, now)?;
        }
        Ok(())
    }

    /// `level`: this device is done with a frame it held.
    pub(super) fn log_settled(
        &mut self,
        wire: &[u8; 32],
        level: Option<AckLevel>,
        now: u64,
    ) -> Result<()> {
        if !self.syncs.unopened.contains_key(wire) {
            return Ok(());
        }
        let what = self.logged(wire);
        if what.is_none() && level != Some(AckLevel::Unreadable) {
            return Ok(());
        }
        self.db.log_opened(wire, what.as_ref())?;
        let group = self.syncs.unopened.remove(wire);
        if let Some(group) = &group {
            self.is_there(group, wire, now)?;
        }
        if let Some(group) = group
            && what.is_some()
        {
            // now it can be passed on
            self.sync_new(&group, now);
        }
        Ok(())
    }

    /// Members come and go: who left is remembered, so that it can be told;
    /// and whatever kept a copy and mine apart is over with a new one.
    pub(super) fn note_members(
        &mut self,
        group: &[u8],
        epoch: u64,
        change: &GroupStateChange,
    ) -> Result<()> {
        let (who, left) = match change {
            GroupStateChange::MemberRemoved { member }
            | GroupStateChange::MemberLeft { member } => (member, true),
            GroupStateChange::MemberAdded { member } => (member, false),
            _ => return Ok(()),
        };
        let Some(npub) = npub_of(who) else {
            return Ok(());
        };
        if left {
            self.db.put_left(group, &npub, epoch)?;
        }
        self.mended(group, Some(&npub))
    }

    /// Now and then: what is too old goes.
    pub(super) fn sync_sweep(&mut self, now: u64) -> Result<()> {
        if now < self.syncs.sweep_at {
            return Ok(());
        }
        self.syncs.sweep_at = now + SWEEP_MS;
        let mut groups = std::mem::take(&mut self.syncs.grown);
        if now >= self.syncs.all_at {
            self.syncs.all_at = now + 86_400_000;
            groups.extend(self.db.logged_groups()?);
            // (one that became a group of three meanwhile)
            for g in self.host.storage.list_groups()? {
                let group = g.as_slice();
                if !self.syncs.rounds.contains_key(group)
                    && !self.out_of(group)
                    && self.keeps_log(group)
                {
                    self.sync_new(group, now);
                }
            }
        }
        let s = now / 1000;
        let keep = Keep {
            messages_since: s.saturating_sub(SYNC_WINDOW_MS / 1000),
            changes_since: s.saturating_sub(SYNC_CHANGES_MS / 1000),
            messages: SYNC_MESSAGES,
            changes: SYNC_CHANGES,
            bytes: SYNC_BYTES,
            way: SYNC_MAX_WAY as u64,
        };
        for group in groups {
            let from = if self.out_of(&group) {
                None
            } else {
                self.diag(&group)
                    .map(|(e, _)| e.saturating_sub(PAST_EPOCHS))
            };
            self.db.log_prune(&group, from, &keep)?;
        }
        Ok(())
    }

    // -------------------------------------------------------- when to ask

    /// At open: the groups of three and more are compared soon, whatever
    /// came while this device was off: with the first who is heard, and then
    /// with others by turns.
    pub(super) fn sync_resume(&mut self, now: u64) -> Result<()> {
        self.syncs.unopened = self.db.log_waiting()?.into_iter().collect();
        self.syncs.inside = self.db.log_inside()?.into_iter().collect();
        let groups = self.host.storage.list_groups()?;
        // many groups: not all at once
        let spread = SYNC_QUIET_MS * (1 + groups.len() as u64 / 8);
        for g in groups {
            let group = g.as_slice().to_vec();
            let rift = !self.db.rifts(&group)?.is_empty();
            if rift {
                self.syncs.rifts.insert(group.clone());
            }
            if self.keeps_log(&group) {
                if rift {
                    self.sync_look_later(&group, now)?;
                }
                // whoever is heard first has what others left with it; the
                // authors who are there send what is theirs meanwhile
                let who: BTreeSet<Npub> = self
                    .host
                    .recipients(&g)?
                    .iter()
                    .filter_map(npub_of)
                    .collect();
                let at = now + SYNC_QUIET_MS + self.jitter(&group, now, spread);
                self.syncs.missed.extend(&who);
                // (whatever is not too old to be read may be lacking)
                let sure = self
                    .diag(&group)
                    .map(|(epoch, _)| self.sync_from(&group, epoch));
                let r = self.syncs.round(&group);
                r.missed = who;
                r.start = Some(at);
                r.sure = sure;
                self.sync_door(&group, now)?;
                if self.syncs.unopened.values().any(|g| *g == group) {
                    self.syncs.retry.insert(group);
                }
            }
        }
        Ok(())
    }

    fn jitter(&self, group: &[u8], now: u64, up_to: u64) -> u64 {
        let mut h = Sha256::new();
        h.update(self.npub);
        h.update(group);
        h.update(now.to_be_bytes());
        let d = h.finalize();
        let mut b = [0u8; 8];
        b.copy_from_slice(&d[..8]);
        u64::from_be_bytes(b) % up_to.max(1)
    }

    /// This device has a copy of `group` it did not have: it is looked at from
    /// now on, if it is one of three or more. What was wrong with the one it
    /// had is over.
    pub(super) fn sync_begin(&mut self, group: &[u8], now: u64) -> Result<()> {
        self.mended(group, None)?;
        self.syncs.moved(group);
        self.sync_drop(group);
        if self.keeps_log(group) {
            self.sync_new(group, now);
        }
        self.sync_door(group, now)
    }

    /// Something new came to `group`: it is compared with others by and by.
    fn sync_new(&mut self, group: &[u8], now: u64) {
        let at = now + SYNC_QUIET_MS + self.jitter(group, now, SYNC_QUIET_MS);
        let r = self.syncs.round(group);
        let at = at.max(r.began.map_or(0, |b| b.saturating_add(SYNC_GAP_MS)));
        r.start = Some(r.start.map_or(at, |t| t.min(at)));
        r.idle = false;
        // while a talk goes on, one round follows another: the last one,
        // behind it, asks them all
        r.left = r.left.min(1);
    }

    /// `peer` seems to have something of `group` that I lack: it is asked at
    /// `at`, unless it was lately, could not help, and I am where I was.
    fn sync_soon(&mut self, group: &[u8], peer: Npub, mut at: u64, now: u64) {
        let mine = self.diag(group);
        let r = self.syncs.round(group);
        if let Some(v) = r.vain.get(&peer)
            && Some(v.mine) == mine
        {
            if v.theirs == mine {
                // (there was nothing to get then, now there is)
                at = at.max(v.at.saturating_add(SYNC_QUIET_MS));
            } else if now < v.at.saturating_add(2 * SYNC_GAP_MS) {
                return;
            }
        }
        if r.ask.as_ref().is_some_and(|a| a.peer == peer) {
            return;
        }
        r.with = Some(peer);
        r.tried.remove(&peer);
        r.left = r.left.max(1);
        r.due = Some(r.due.map_or(at, |t| t.min(at)));
    }

    /// `peer` named the state of `group` it is in.
    pub(super) fn sync_state(
        &mut self,
        peer: Npub,
        group: &[u8],
        theirs: State,
        now: u64,
    ) -> Result<()> {
        let Some(mine) = self.diag(group) else {
            return Ok(());
        };
        if mine == theirs {
            return self.mended(group, Some(&peer));
        }
        if theirs.0 < mine.0 && self.syncs.rifts.contains(group) {
            let (first, way) = self.way(group)?;
            let then = theirs.0.checked_sub(first);
            if then.and_then(|i| way.get(i as usize)) == Some(&theirs.1) {
                self.on_one_way(group, &peer)?;
            }
        }
        if theirs.0 < mine.0 || self.out_of(group) || !self.keeps_log(group) {
            return Ok(());
        }
        let known = self
            .syncs
            .rounds
            .get(group)
            .and_then(|r| r.vain.get(&peer))
            .is_some_and(|v| v.mine == mine && (v.removed || v.theirs == Some(theirs)));
        if !known {
            self.sync_soon(group, peer, now + SYNC_ASTRAY_MS, now);
        }
        Ok(())
    }

    /// Somebody who could not be asked is there again.
    pub(super) fn sync_heard(&mut self, peer: &Npub, now: u64) {
        if !self.syncs.missed.remove(peer) {
            return;
        }
        let groups: Vec<Vec<u8>> = self
            .syncs
            .rounds
            .iter_mut()
            .filter_map(|(g, r)| r.missed.remove(peer).then(|| g.clone()))
            .collect();
        for g in groups {
            let at = now + SYNC_BACK_MS + self.jitter(&g, now, SYNC_BACK_MS);
            self.sync_soon(&g, *peer, at, now);
        }
    }

    /// For a test: this node asks nobody for what it lacks.
    #[cfg(feature = "sim")]
    pub fn no_sync_for_test(&mut self) {
        self.syncs.off = true;
        for group in self.syncs.rounds.keys() {
            self.host.opened_log().set_door(group, None);
        }
        self.syncs.retry.clear();
    }

    /// For a test: three months pass for what is kept of `group`.
    #[cfg(feature = "sim")]
    pub fn log_ages_for_test(&mut self, group: &[u8], now: u64) -> Result<()> {
        let from = self.diag(group).map(|(e, _)| e.saturating_sub(PAST_EPOCHS));
        let keep = Keep {
            messages_since: now / 1000 + 1,
            changes_since: now / 1000 + 1,
            messages: 0,
            changes: 0,
            bytes: 0,
            way: SYNC_MAX_WAY as u64,
        };
        self.db.log_prune(group, from, &keep)?;
        Ok(())
    }

    pub(super) fn sync_tick(&mut self, now: u64) -> Result<()> {
        #[cfg(feature = "sim")]
        if self.syncs.off {
            return Ok(());
        }
        for group in std::mem::take(&mut self.syncs.retry) {
            let unopened = self.syncs.unopened.iter().filter(|(_, g)| **g == group);
            let wires = unopened.map(|(w, _)| w.to_vec()).collect();
            self.sync_hand_in(&group, &wires, now)?;
        }
        self.sync_knocks(None, now)?;
        let due: Vec<Vec<u8>> = self
            .syncs
            .rounds
            .iter()
            .filter(|(_, r)| match &r.ask {
                Some(a) => a.until <= now,
                None => r
                    .start
                    .into_iter()
                    .chain(r.due)
                    .chain(r.look)
                    .chain(r.again.values().copied())
                    .any(|t| t <= now),
            })
            .map(|(g, _)| g.clone())
            .collect();
        for g in due {
            self.sync_step(&g, now)?;
        }
        Ok(())
    }

    fn sync_step(&mut self, group: &[u8], now: u64) -> Result<()> {
        // (a copy that halted takes nothing in: it is recovered, `asks`)
        if self.out_of(group)
            || !self.keeps_log(group)
            || self.is_former(group)
            || self.group_status(group)? == GroupStatus::Forked
        {
            self.sync_drop(group);
            if self.syncs.rifts.remove(group) {
                self.db.drop_rift(group, None)?;
            }
            return Ok(());
        }
        let others = self.syncs.sizes.get(group).map_or(1, |n| n - 1);
        let mine = self.diag(group);
        let later = now + SYNC_IDLE_MS + self.jitter(group, now, SYNC_IDLE_MS);
        let r = self.syncs.round(group);
        if let Some(a) = r.ask.take() {
            // no answer
            r.tried.insert(a.peer);
            r.after = None;
            r.due = Some(now);
            if !self.link.heard_after(&a.peer, a.asked) {
                // it is asked when it is there
                r.missed.insert(a.peer);
                self.syncs.missed.insert(a.peer);
            } else if let (Some(_), Some(mine)) = (&a.want, mine) {
                // it does not send what it said it had
                let vain = Vain {
                    at: now,
                    mine,
                    theirs: None,
                    removed: false,
                    even: true,
                };
                r.vain.insert(a.peer, vain);
            }
            self.link.remove(&a.peer, &a.frame);
            self.bump("sync_unanswered");
        }
        let r = self.syncs.round(group);
        if r.start.is_some_and(|t| t <= now) {
            r.began = Some(now);
            r.left = if r.idle { 1 } else { turns(others) };
            r.tried.clear();
            r.due = Some(now);
            // if nothing comes until then, one of them is asked all the same
            r.start = Some(later);
            r.idle = true;
        }
        if r.look.is_some_and(|t| t <= now) {
            self.sync_look(group, now)?;
        }
        let r = self.syncs.round(group);
        let again = r.again.iter().find(|(_, t)| **t <= now).map(|(p, _)| *p);
        if let Some(peer) = again {
            r.again.remove(&peer);
            r.with = Some(peer);
            r.tried.remove(&peer);
            r.left = r.left.max(1);
            r.due = Some(now);
        }
        if r.due.is_none_or(|t| t > now) {
            return Ok(());
        }
        r.due = None;
        match self.sync_peer(group)? {
            Some(peer) => self.compare(group, peer, now),
            None => self.sync_over(group, now),
        }
    }

    /// Those with whom there is a rift, and who were taken into the group again
    /// since: it is over as soon as they agree. Of one that nobody brought back
    /// there is nothing new to hear.
    fn brought_back(&self, group: &[u8]) -> Result<Vec<Npub>> {
        let rifts = self.db.rifts(group)?;
        if rifts.is_empty() {
            return Ok(Vec::new());
        }
        let there = self.host.recipients(&GroupId::new(group.to_vec()))?;
        let mut who = Vec::new();
        for r in rifts {
            if there.contains(&member(&r.npub)) && self.db.left_at(group, &r.npub)?.is_some() {
                who.push(r.npub);
            }
        }
        Ok(who)
    }

    /// Some of them are asked, the ones first that were not for longest.
    /// Whoever comes back compares with others itself, but not with each.
    fn sync_look(&mut self, group: &[u8], now: u64) -> Result<()> {
        let mut who = self.brought_back(group)?;
        let r = self.syncs.round(group);
        who.sort_by_key(|p| r.vain.get(p).map_or(0, |v| v.at));
        who.truncate(turns(who.len()) as usize);
        for p in who {
            if self.link.is_away(&p) {
                self.syncs.missed.insert(p);
                self.syncs.round(group).missed.insert(p);
            } else if !self.has_no_copy(group, &p) {
                let r = self.syncs.round(group);
                r.again.entry(p).and_modify(|t| *t = now).or_insert(now);
            }
        }
        self.sync_look_later(group, now)
    }

    fn sync_look_later(&mut self, group: &[u8], now: u64) -> Result<()> {
        if self.brought_back(group)?.is_empty() {
            self.syncs.round(group).look = None;
            return Ok(());
        }
        let since = self.db.rift_since(group)?.map_or(now, |s| s * 1000);
        let after = (now.saturating_sub(since) / 8).clamp(SYNC_LISTED_MS, SYNC_IDLE_MS);
        let at = now + after + self.jitter(group, now, after);
        self.syncs.round(group).look = Some(at);
        Ok(())
    }

    /// The round is over: who has a change that I lack, has it no more, and
    /// nobody else has it, or whoever may was not there for a day; or nobody I
    /// reach takes me for a member.
    fn sync_over(&mut self, group: &[u8], now: u64) -> Result<()> {
        let mine = self.diag(group);
        let r = self.syncs.round(group);
        if r.knocked.is_some() {
            // a change waits, and none of them could tell: all of them again
            r.tried.clear();
            r.left = r.left.max(1);
            r.due = Some(now + SYNC_HELD_MS);
        }
        let denied = std::mem::take(&mut r.denied);
        // (one that was asked in this round may have been before the last
        // change)
        let began = r.began.unwrap_or(u64::MAX);
        let known = r
            .vain
            .values()
            .any(|v| !v.removed && v.theirs.is_some() && (Some(v.mine) == mine || v.at >= began));
        if !known {
            for npub in denied {
                self.rift(group, npub, RiftKind::Removed, None, false, now)?;
                self.fail_open(group, &npub, "not_a_member", now)?;
            }
        }
        let r = self.syncs.round(group);
        if let Some((at, who)) = r.behind.take()
            && mine == Some(at)
        {
            let since = match r.behind_since {
                Some((s, t)) if s == at => t,
                _ => now,
            };
            r.behind_since = Some((at, since));
            // (somebody who is away may have it: a day for them to come)
            if !r.missed.is_empty() && now < since.saturating_add(SYNC_IDLE_MS) {
                return Ok(());
            }
            for npub in who {
                self.rift(group, npub, RiftKind::Behind, Some(at.0), false, now)?;
            }
        }
        Ok(())
    }

    fn sync_drop(&mut self, group: &[u8]) {
        if let Some(r) = self.syncs.rounds.remove(group)
            && let Some(a) = r.ask
        {
            self.link.remove(&a.peer, &a.frame);
        }
        // (nothing is compared: nothing is waited for)
        let log = self.host.opened_log();
        log.set_door(group, None);
        log.take_refused(group);
    }

    /// Whom to ask next in this round.
    fn sync_peer(&mut self, group: &[u8]) -> Result<Option<Npub>> {
        let (left, with, tried, began) = {
            let r = self.syncs.round(group);
            (r.left, r.with.take(), r.tried.clone(), r.began.unwrap_or(0))
        };
        if left == 0 {
            return Ok(None);
        }
        let mut can = Vec::new();
        for peer in self
            .host
            .recipients(&GroupId::new(group.to_vec()))?
            .iter()
            .filter_map(npub_of)
        {
            if tried.contains(&peer)
                || self.refused.contains(&peer)
                || !self.dest_of.contains_key(&peer)
                || self.has_no_copy(group, &peer)
            {
                continue;
            }
            if self.link.is_away(&peer) {
                self.syncs.missed.insert(peer);
                self.syncs.round(group).missed.insert(peer);
                continue;
            }
            can.push(peer);
        }
        if let Some(p) = with
            && (can.contains(&p)
                // one that was removed may have what I lack
                || (self.db.left_at(group, &p)?.is_some()
                    && self.dest_of.contains_key(&p)
                    && !self.refused.contains(&p)))
        {
            return Ok(Some(p));
        }
        Ok(can.into_iter().min_by_key(|p| {
            let mut h = Sha256::new();
            h.update(self.npub);
            h.update(began.to_be_bytes());
            h.update(group);
            h.update(p);
            h.finalize().to_vec()
        }))
    }

    // ------------------------------------------------------------- to ask

    /// The oldest epoch whose messages this device can still read, or whose
    /// changes it can still go back for.
    fn sync_from(&self, group: &[u8], epoch: u64) -> u64 {
        epoch.saturating_sub(PAST_EPOCHS).max(self.came_at(group))
    }

    /// The epoch this device's copy of `group` began in.
    fn came_at(&self, group: &[u8]) -> u64 {
        self.host
            .engine
            .group_record(&GroupId::new(group.to_vec()))
            .map_or(0, |g| g.local_copy_install_epoch.0)
    }

    fn compare(&mut self, group: &[u8], peer: Npub, now: u64) -> Result<()> {
        let Some((epoch, diag)) = self.diag(group) else {
            return Ok(());
        };
        let from = self.sync_from(group, epoch);
        let body = SyncReq {
            group: group.to_vec(),
            ask: SyncAsk::Compare {
                from,
                epoch,
                diag,
                have: buckets(&self.db.log_from(group, from)?),
                held: self.db.log_unopened(group, SYNC_MAX_HELD)?,
                after: self.syncs.round(group).after,
            },
        };
        self.bump("sync_asked");
        self.sync_send(group, peer, &body, None, now)
    }

    fn sync_send(
        &mut self,
        group: &[u8],
        peer: Npub,
        body: &SyncReq,
        want: Option<BTreeSet<Fid>>,
        now: u64,
    ) -> Result<()> {
        let frame = random16();
        let what = What::Sync {
            group: group.to_vec(),
        };
        if let Err(e) = body
            .encode()
            .and_then(|b| self.link.enqueue(peer, FrameType::SyncReq, frame, &b, what))
        {
            self.bump_wire(&e);
            return Ok(());
        }
        let wait = if want.is_some() {
            SYNC_SEND_MS
        } else {
            SYNC_ANSWER_MS
        };
        self.syncs.round(group).ask = Some(Ask {
            peer,
            frame,
            asked: now,
            until: now + wait,
            want,
        });
        Ok(())
    }

    /// `peer` has nothing to say to me about `group`: it is not in it, or not
    /// yet, or knows me not to be.
    pub(super) fn sync_refused(&mut self, group: &[u8], peer: Npub, frame: &Fid, now: u64) {
        if !self.sync_live(group, frame) {
            return;
        }
        self.bump("sync_denied");
        self.syncs.round(group).ask = None;
        if let Some(mine) = self.diag(group) {
            let it = Vain {
                at: now,
                mine,
                theirs: None,
                removed: true,
                even: true,
            };
            let before = self.syncs.round(group).vain.insert(peer, it);
            if self.is_so_still(group, peer, before, &it) {
                self.syncs.round(group).denied.insert(peer);
            }
        }
        self.sync_done_with(group, peer, now);
    }

    /// `peer` cannot tell whether I am in `group`: it is not in it itself, or
    /// not yet, or has not got the change that added me.
    pub(super) fn sync_cannot_tell(&mut self, group: &[u8], peer: Npub, frame: &Fid, now: u64) {
        let compares = |a: &Ask| a.frame == *frame && a.want.is_none();
        if !(self.syncs.rounds.get(group)).is_some_and(|r| r.ask.as_ref().is_some_and(compares)) {
            return;
        }
        self.bump("sync_cannot_tell");
        let r = self.syncs.round(group);
        r.ask = None;
        r.vain.remove(&peer);
        r.again.remove(&peer);
        self.sync_done_with(group, peer, now);
    }

    /// Whether the question `frame` of `group` is still to be answered.
    pub(super) fn sync_live(&self, group: &[u8], frame: &Fid) -> bool {
        self.syncs
            .rounds
            .get(group)
            .and_then(|r| r.ask.as_ref())
            .is_some_and(|a| a.frame == *frame)
    }

    /// The answer to a comparison.
    pub(super) fn on_sync_resp(&mut self, peer: Npub, body: &[u8], now: u64) -> Result<()> {
        let resp = match SyncResp::decode(body) {
            Ok(r) => r,
            Err(e) => {
                self.bump_wire(&e);
                return Ok(());
            }
        };
        let Some(group) = self
            .syncs
            .rounds
            .iter()
            .find(|(_, r)| {
                r.ask
                    .as_ref()
                    .is_some_and(|a| a.peer == peer && a.frame == resp.q && a.want.is_none())
            })
            .map(|(g, _)| g.clone())
        else {
            self.bump("sync_late");
            return Ok(());
        };
        self.link.remove(&peer, &resp.q);
        self.syncs.round(&group).ask = None;
        self.sync_take(&group, peer, &resp, now)?;
        // (the engine goes on when all of this is written down)
        self.sync_door(&group, now)
    }

    fn sync_take(&mut self, group: &[u8], peer: Npub, resp: &SyncResp, now: u64) -> Result<()> {
        let Some((epoch, _)) = self.diag(group) else {
            return Ok(());
        };
        let from = self.sync_from(group, epoch);
        let mut lack = Vec::new();
        for l in &resp.lists {
            for (ids, app) in [(&l.messages, true), (&l.changes, false)] {
                for id in ids {
                    if l.epoch >= from
                        && !self.db.log_has(group, id)?
                        && self.db.own_event_of_frame(id)?.is_none()
                    {
                        lack.push((l.epoch, app, *id));
                    }
                }
            }
        }
        let want = batch(lack.clone(), epoch);
        self.sync_sure(group, resp, &lack, (epoch, from));
        let r = self.syncs.round(group);
        if !want.is_empty() {
            r.stuck = 0;
            r.after = None;
            self.stats
                .entry("sync_wanted")
                .and_modify(|n| *n += want.len() as u64)
                .or_insert(want.len() as u64);
            let ask = SyncReq {
                group: group.to_vec(),
                ask: SyncAsk::Send(want.clone()),
            };
            return self.sync_send(group, peer, &ask, Some(want.into_iter().collect()), now);
        }
        if lack.is_empty()
            && let (SyncOutcome::More(c), Some(last)) = (resp.outcome, resp.lists.last())
        {
            // all of these are here, and there are others behind them
            r.after = Some((last.epoch, c));
            return self.compare(group, peer, now);
        }
        r.after = None;
        if (!lack.is_empty() || self.settling(group)?) && self.syncs.round(group).stuck < 12 {
            // the engine has to go on first
            let r = self.syncs.round(group);
            r.stuck += 1;
            r.with = Some(peer);
            r.left = r.left.max(1);
            r.due = Some(now + SYNC_NEXT_MS);
            return Ok(());
        }
        let even = resp.outcome == SyncOutcome::Same;
        self.compared(group, peer, &resp.from, even, now)
    }

    /// What this answer says about how far nothing is lacking. Only somebody
    /// who is further on, or where I am, can tell.
    fn sync_sure(
        &mut self,
        group: &[u8],
        resp: &SyncResp,
        lack: &[(u64, bool, Fid)],
        (epoch, from): (u64, u64),
    ) {
        let SyncFrom::Member { epoch: its, .. } = resp.from else {
            return;
        };
        let r = self.syncs.round(group);
        for (e, app, id) in lack {
            if *app {
                r.expected.insert(*id, *e);
            }
        }
        r.expected.retain(|_, e| *e >= from);
        // (one that was cut names them by epochs, the oldest first)
        let upto = match (&resp.outcome, resp.lists.last()) {
            (SyncOutcome::More(_), Some(l)) => l.epoch.min(epoch),
            _ => epoch,
        };
        if its > epoch || (its == epoch && r.knocked.is_none()) {
            r.sure = Some(r.sure.map_or(upto, |s| s.max(upto)));
        }
    }

    /// The engine has something of `group` it is not done with.
    fn settling(&self, group: &[u8]) -> Result<bool> {
        let gid = GroupId::new(group.to_vec());
        Ok(self.group_status(group)? == GroupStatus::Recovering
            || self.host.engine.has_pending_convergence_inputs(&gid)?)
    }

    /// `peer` has nothing (more) that I lack: the next one is asked.
    /// `even`: and I have nothing that it lacks.
    fn compared(
        &mut self,
        group: &[u8],
        peer: Npub,
        from: &SyncFrom,
        even: bool,
        now: u64,
    ) -> Result<()> {
        if let Some(mine) = self.diag(group) {
            let theirs = match from {
                SyncFrom::Member { epoch, diag, .. } => Some((*epoch, *diag)),
                SyncFrom::Removed { .. } => None,
            };
            let vain = Vain {
                at: now,
                mine,
                theirs,
                removed: theirs.is_none(),
                even: even || theirs.is_none(),
            };
            let r = self.syncs.round(group);
            let before = r.vain.insert(peer, vain);
            if let Some(q) = r.asked.get(&peer).copied() {
                r.answered.insert(peer, q);
            }
            self.sync_judge(group, peer, before, vain, from)?;
        }
        self.sync_done_with(group, peer, now);
        Ok(())
    }

    fn sync_done_with(&mut self, group: &[u8], peer: Npub, now: u64) {
        let r = self.syncs.round(group);
        r.stuck = 0;
        r.missed.remove(&peer);
        if r.tried.insert(peer) {
            r.left = r.left.saturating_sub(1);
        }
        if r.behind.is_some() || !r.denied.is_empty() || r.knocked.is_some() {
            // somebody else may know better: everybody is asked
            r.left = r.left.max(1);
        }
        r.due = (r.left > 0).then_some(now + SYNC_NEXT_MS);
    }

    /// A frame of `group` came: one that was asked for?
    pub(super) fn sync_got(&mut self, group: &[u8], id: &Fid, now: u64) {
        let Some(r) = self.syncs.rounds.get_mut(group) else {
            return;
        };
        let Some(a) = r.ask.as_mut() else {
            return;
        };
        let Some(want) = a.want.as_mut() else {
            return;
        };
        if !want.remove(id) {
            return;
        }
        a.until = now + SYNC_SEND_MS;
        r.knocked = r.knocked.map(|_| now);
        if want.is_empty() {
            let (peer, frame) = (a.peer, a.frame);
            r.ask = None;
            // is there more?
            r.with = Some(peer);
            r.left = r.left.max(1);
            r.due = Some(now + SYNC_REACT_MS);
            self.link.remove(&peer, &frame);
        }
        self.bump("sync_got");
    }

    // ---------------------------------------------------------- to answer

    pub(super) fn on_sync_req(&mut self, peer: Npub, id: Fid, body: &[u8], now: u64) -> Result<()> {
        let req = match SyncReq::decode(body) {
            Ok(r) => r,
            Err(e) => {
                self.bump_wire(&e);
                return Ok(());
            }
        };
        let minute = now / 60_000;
        let rate = self.syncs.rate.entry(peer).or_insert((minute, 0));
        if rate.0 != minute {
            *rate = (minute, 0);
        }
        rate.1 += 1;
        if rate.1 > SYNC_PER_MIN {
            self.bump("sync_too_many");
            return Ok(());
        }
        // (the first epoch the asker is not in any more)
        let Some(end) = self.sync_standing(&req.group, &peer)? else {
            // Whoever asks takes itself and me for members. UNREADABLE says
            // that it is none, as far as I can see; where I can see nothing of
            // it, only that the question came.
            let level = match req.ask {
                SyncAsk::Compare { from, .. } if self.cannot_tell(&req.group, &peer, from) => {
                    self.bump("sync_not_known_here");
                    AckLevel::Received
                }
                _ => {
                    self.bump("sync_stranger");
                    AckLevel::Unreadable
                }
            };
            self.send_ack(&peer, delivery::ack_of(id, level), None);
            return Ok(());
        };
        match req.ask {
            SyncAsk::Compare {
                from,
                epoch,
                diag,
                have,
                held,
                after,
            } => {
                let mine: Vec<LogEntry> = self
                    .db
                    .log_from(&req.group, from)?
                    .into_iter()
                    .filter(|r| r.epoch < end.unwrap_or(u64::MAX) && !held.contains(&r.id))
                    .collect();
                let (mut rows, differs) = differing(&mine, &have);
                rows.sort_by_key(|r| (r.epoch, r.no));
                self.answer_compare(
                    &req.group,
                    peer,
                    id,
                    (epoch, diag),
                    end,
                    rows,
                    differs,
                    after,
                )?;
                // the asker may have something that I lack
                let print = {
                    let mut out = [0u8; 8];
                    out.copy_from_slice(&Sha256::digest(body)[..8]);
                    out
                };
                let at = now + SYNC_REACT_MS + self.jitter(&req.group, now, SYNC_REACT_MS);
                let r = self.syncs.round(&req.group);
                if !differs && end.is_none() {
                    if r.left > 0 && r.ask.as_ref().is_none_or(|a| a.peer != peer) {
                        self.sync_done_with(&req.group, peer, now);
                    }
                    self.sync_state(peer, &req.group, (epoch, diag), now)?;
                } else if differs && after.is_none() && r.answered.get(&peer) != Some(&print) {
                    r.asked.insert(peer, print);
                    r.vain.remove(&peer);
                    self.sync_soon(&req.group, peer, at, now);
                }
            }
            SyncAsk::Send(ids) => {
                if !self.done.contains_key(&(peer, id)) {
                    self.sync_serve(&req.group, peer, &ids, end)?;
                    self.remember_done(peer, id, AckLevel::Delivered, None, now);
                }
                self.send_ack(&peer, delivered(id), None);
            }
        }
        Ok(())
    }

    /// Whether I am not in `group` myself (the invitation is still to come, or
    /// I am out of it, or my copy cannot be read), or am behind the epoch
    /// `from` in which the copy of `peer` began: it may have been added since.
    fn cannot_tell(&self, group: &[u8], peer: &Npub, from: u64) -> bool {
        if self.refused.contains(peer) || self.is_former(group) {
            return false;
        }
        let there = !self.out_of(group)
            && matches!(
                self.group_status(group),
                Ok(GroupStatus::Ok | GroupStatus::Recovering | GroupStatus::Forked)
            );
        !there || self.diag(group).is_none_or(|(epoch, _)| epoch < from)
    }

    /// `None`: `peer` has no business with `group`; `Some(None)`: it is a
    /// member; `Some(Some(epoch))`: it was one until this epoch.
    fn sync_standing(&self, group: &[u8], peer: &Npub) -> Result<Option<Option<u64>>> {
        if self.refused.contains(peer) || self.is_former(group) || self.out_of(group) {
            return Ok(None);
        }
        if self
            .host
            .recipients(&GroupId::new(group.to_vec()))?
            .contains(&member(peer))
        {
            return Ok(Some(None));
        }
        Ok(self.db.left_at(group, peer)?.map(Some))
    }

    #[expect(clippy::too_many_arguments, reason = "one answer, all of it")]
    fn answer_compare(
        &mut self,
        group: &[u8],
        peer: Npub,
        q: Fid,
        theirs: State,
        end: Option<u64>,
        rows: Vec<LogEntry>,
        differs: bool,
        after: Option<(u64, u64)>,
    ) -> Result<()> {
        let from = match end {
            Some(epoch) => SyncFrom::Removed { epoch },
            None => {
                let Some((epoch, diag)) = self.diag(group) else {
                    return Ok(());
                };
                let way = if (epoch, diag) == theirs {
                    (0, Vec::new())
                } else {
                    self.way(group)?
                };
                SyncFrom::Member { epoch, diag, way }
            }
        };
        let taken = match &from {
            SyncFrom::Member { way, .. } => way.1.len() * 8,
            SyncFrom::Removed { .. } => 0,
        };
        let mut room = FRAME_SIZE.saturating_sub(160 + taken);
        let mut lists: Vec<SyncList> = Vec::new();
        let (mut n, mut last) = (0, 0);
        let mut outcome = if differs {
            SyncOutcome::All
        } else {
            SyncOutcome::Same
        };
        for r in rows
            .iter()
            .filter(|r| r.kept && after.is_none_or(|a| (r.epoch, r.no) > a))
        {
            let new = lists.last().is_none_or(|l| l.epoch != r.epoch);
            let cost = if new { 16 + 20 } else { 16 };
            if n == SYNC_MAX_LISTED || room < cost {
                outcome = SyncOutcome::More(last);
                break;
            }
            room -= cost;
            n += 1;
            last = r.no;
            if new {
                lists.push(SyncList {
                    epoch: r.epoch,
                    ..SyncList::default()
                });
            }
            if let Some(l) = lists.last_mut() {
                if r.app {
                    l.messages.push(r.id);
                } else {
                    l.changes.push(r.id);
                }
            }
        }
        match (SyncResp {
            q,
            lists,
            outcome,
            from,
        })
        .encode()
        {
            Ok(b) => self.send_control(&peer, FrameType::SyncResp, b),
            Err(e) => self.bump_wire(&e),
        }
        self.bump("sync_answered");
        Ok(())
    }

    /// Sends `peer` what it asked for, as the frames it was.
    fn sync_serve(
        &mut self,
        group: &[u8],
        peer: Npub,
        ids: &[Fid],
        end: Option<u64>,
    ) -> Result<()> {
        for id in ids {
            let Some(f) = self.db.log_body(group, id)? else {
                continue;
            };
            // what I owe it myself goes its own way
            if end.is_some_and(|e| f.epoch >= e)
                || self.link.has_frame(&peer, id)
                || self.owes(&f.wire, &peer)?
            {
                continue;
            }
            let body = EventBody {
                kind: EventKind::Group { g: group.to_vec() },
                m: f.body,
            };
            match body.encode().and_then(|b| {
                self.link
                    .enqueue(peer, FrameType::Event, *id, &b, What::Relay { id: f.wire })
            }) {
                Ok(()) => self.bump("sync_served"),
                Err(e) => self.bump_wire(&e),
            }
        }
        Ok(())
    }

    // ------------------------------------- copies that do not come together

    /// The states this device's copy of `group` went through, up to the one
    /// it is in: the epoch of the first, and their names.
    fn way(&self, group: &[u8]) -> Result<(u64, Vec<[u8; 8]>)> {
        let Some((epoch, diag)) = self.diag(group) else {
            return Ok((0, Vec::new()));
        };
        let from = epoch.saturating_sub(SYNC_MAX_WAY as u64 - 1);
        let mut at: BTreeMap<u64, [u8; 8]> = BTreeMap::new();
        for c in self.db.log_changes(group, from)? {
            if c.epoch < epoch
                && !at.contains_key(&c.epoch)
                && self.host.commit_state(&MessageId::new(c.name))?
                    == Some(EngineMessageState::Processed)
            {
                at.insert(c.epoch, c.state);
            }
        }
        let mut names = vec![diag];
        let mut first = epoch;
        while let Some(s) = first.checked_sub(1).and_then(|e| at.get(&e)) {
            names.push(*s);
            first -= 1;
        }
        names.reverse();
        Ok((first, names))
    }

    /// Whether it was so already some time ago: `peer` has had the time to
    /// look at what I have. If not, it is asked once more. As long as
    /// something of mine has not come to it yet, it cannot have looked: then
    /// it takes longer until it counts.
    fn is_so_still(&mut self, group: &[u8], peer: Npub, before: Option<Vain>, it: &Vain) -> bool {
        let since = before
            .filter(|b| (b.mine, b.removed, b.even) == (it.mine, it.removed, it.even))
            .map(|b| b.at);
        let wait = if it.even { SYNC_GAP_MS } else { SYNC_UNEVEN_MS };
        if since.is_some_and(|t| it.at >= t.saturating_add(wait)) {
            return true;
        }
        let r = self.syncs.round(group);
        let since = since.unwrap_or(it.at);
        r.again.insert(
            peer,
            since
                .saturating_add(wait)
                .min(it.at.saturating_add(SYNC_GAP_MS)),
        );
        if let Some(v) = r.vain.get_mut(&peer) {
            v.at = since;
        }
        false
    }

    /// Whether `peer` said, and my copy does not know, that I am not in the
    /// group.
    pub(super) fn is_out_for(&self, group: &[u8], peer: &Npub) -> Result<bool> {
        Ok(self.syncs.rifts.contains(group)
            && self
                .db
                .rifts(group)?
                .iter()
                .any(|r| r.npub == *peer && r.kind == RiftKind::Removed))
    }

    /// `peer` and I have the same, and are not in the same state: whether
    /// that will change by itself.
    fn sync_judge(
        &mut self,
        group: &[u8],
        peer: Npub,
        before: Option<Vain>,
        it: Vain,
        from: &SyncFrom,
    ) -> Result<()> {
        let (mine, now) = (it.mine, it.at);
        let (theirs, way) = match from {
            SyncFrom::Removed { .. } => {
                // What it has does not convince my copy: from outside that
                // sees no further than its removal, and not that everybody
                // went on behind it.
                if self.is_so_still(group, peer, before, &it) {
                    self.rift(group, peer, RiftKind::Removed, None, false, now)?;
                    self.fail_open(group, &peer, "not_a_member", now)?;
                }
                return Ok(());
            }
            SyncFrom::Member { epoch, diag, way } => ((*epoch, *diag), way),
        };
        if theirs == mine {
            return self.mended(group, Some(&peer));
        }
        let its = |e: u64| {
            e.checked_sub(way.0)
                .and_then(|i| way.1.get(i as usize))
                .copied()
        };
        // (one that names no state so far back is as good as further on)
        if its(mine.0) == Some(mine.1) || (theirs.0 > mine.0 && way.0 > mine.0) {
            // it went my way, and further: what led on from here, which may
            // wait at the door
            self.on_one_way(group, &peer)?;
            let on = self
                .db
                .log_changes(group, mine.0)?
                .iter()
                .any(|c| (c.epoch, c.state) == mine)
                || self.syncs.round(group).knocked.is_some();
            if !on {
                let r = self.syncs.round(group);
                match &mut r.behind {
                    Some((at, who)) if *at == mine => {
                        who.insert(peer);
                    }
                    b => *b = Some((mine, BTreeSet::from([peer]))),
                }
            }
            return Ok(());
        }
        let own = self.way(group)?;
        let both: Vec<(u64, bool)> = own
            .1
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let e = own.0 + i as u64;
                its(e).map(|t| (e, t == *s))
            })
            .collect();
        let common = both.iter().rev().find(|b| b.1).map(|b| b.0);
        if common == Some(theirs.0) {
            // it is on my way, behind me: it is told, not I
            return self.on_one_way(group, &peer);
        }
        // no state in common, though both name the same epochs: they parted
        // before the first of these at the latest. Without any it is not
        // known (one of the two came to the group later).
        let Some(parted) = common.or_else(|| both.first().map(|b| b.0.saturating_sub(1))) else {
            return Ok(());
        };
        let past = |e: u64| e.saturating_sub(parted) > PAST_EPOCHS;
        // a copy does not go back behind the state it came with
        let came = self.came_at(group);
        let (i_can, it_can) = (!past(mine.0) && parted >= came, !past(theirs.0));
        if !i_can && (!it_can || self.is_so_still(group, peer, before, &it)) {
            // (if it could and does not, it is mine that is to go)
            let leads = !it_can
                && (mine.0, std::cmp::Reverse(mine.1)) > (theirs.0, std::cmp::Reverse(theirs.1));
            self.rift(group, peer, RiftKind::Split, Some(parted), leads, now)?;
            // who else is there?
            let all = self.syncs.sizes.get(group).copied().unwrap_or(0) as u32;
            let r = self.syncs.round(group);
            r.left = r.left.max(all);
        }
        Ok(())
    }

    fn rift(
        &mut self,
        group: &[u8],
        npub: Npub,
        kind: RiftKind,
        common: Option<u64>,
        leads: bool,
        now: u64,
    ) -> Result<()> {
        let row = RiftRow {
            npub,
            kind,
            common,
            leads,
        };
        if self.db.put_rift(group, &row, now / 1000)? {
            self.syncs.rifts.insert(group.to_vec());
            self.sync_look_later(group, now)?;
            self.bump("rift");
            self.tell(NodeEvent::GroupRift {
                group: group.to_vec(),
                rift: Rift { npub, kind, leads },
            });
        }
        Ok(())
    }

    /// `npub` (everybody: `None`) and I are in the same state of `group`.
    pub(super) fn mended(&mut self, group: &[u8], npub: Option<&Npub>) -> Result<()> {
        if !self.syncs.rifts.contains(group) || self.db.drop_rift(group, npub)? == 0 {
            return Ok(());
        }
        if self.db.rifts(group)?.is_empty() {
            self.syncs.rifts.remove(group);
        }
        self.tell(NodeEvent::GroupMended {
            group: group.to_vec(),
            npub: npub.copied(),
        });
        Ok(())
    }

    /// `npub` is on the same way in `group` as I am, if not as far or
    /// further: we have not parted, whatever was before.
    fn on_one_way(&mut self, group: &[u8], npub: &Npub) -> Result<()> {
        if self.syncs.rifts.contains(group)
            && self
                .rifts(group)?
                .iter()
                .any(|r| r.npub == *npub && r.kind != RiftKind::Behind)
        {
            self.mended(group, Some(npub))?;
        }
        Ok(())
    }

    /// The members whose copy of `group` and mine will not come together by
    /// themselves.
    pub fn rifts(&self, group: &[u8]) -> Result<Vec<Rift>> {
        Ok(self
            .db
            .rifts(group)?
            .into_iter()
            .map(|r| Rift {
                npub: r.npub,
                kind: r.kind,
                leads: r.leads,
            })
            .collect())
    }

    /// The last epoch in which I was in the same state of `group` as those
    /// on the other side of a split.
    pub(super) fn parted_at(&self, group: &[u8]) -> Result<Option<u64>> {
        Ok(self
            .db
            .rifts(group)?
            .iter()
            .filter(|r| r.kind == RiftKind::Split)
            .filter_map(|r| r.common)
            .min())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(epoch: u64, id: u8, no: u8) -> LogEntry {
        let mut i = [0u8; 16];
        (i[0], i[1]) = (id, no);
        LogEntry {
            id: i,
            epoch,
            app: true,
            kept: true,
            no: 0,
        }
    }

    #[test]
    fn sy_u1_only_what_differs_is_listed() {
        let mine: Vec<LogEntry> = vec![entry(3, 1, 0), entry(3, 2, 0), entry(4, 1, 0)];
        assert_eq!(differing(&mine, &buckets(&mine)), (vec![], false));
        // nothing there
        assert_eq!(differing(&mine, &[]), (mine.clone(), true));
        // one of them lacks
        assert_eq!(
            differing(&mine, &buckets(&mine[1..])),
            (mine[..2].to_vec(), true)
        );
        // the asker has more
        assert_eq!(
            differing(&mine[..2], &buckets(&mine)),
            (vec![], true),
            "an epoch I have nothing of"
        );
        // many of one epoch: only the part that differs
        let many: Vec<LogEntry> = (0..=255u8)
            .flat_map(|i| [entry(5, i, 0), entry(5, i, 1)])
            .collect();
        assert_eq!(buckets(&many).len(), 16);
        let mut less = many.clone();
        less.remove(40);
        let (l, d) = differing(&many, &buckets(&less));
        assert!(d);
        assert_eq!(l.len(), 32);
        assert!(l.contains(&many[40]));
        // it has few of them, I have many: all of mine
        assert_eq!(differing(&many, &buckets(&many[..9])).0.len(), 512);
        assert_eq!(differing(&many[..9], &buckets(&many)).0.len(), 9);
    }

    #[test]
    fn sy_u2_what_is_asked_for_first() {
        let id = |n: u8| [n; 16];
        // messages before the change that ends their epoch
        assert_eq!(
            batch(
                vec![(4, false, id(1)), (4, true, id(9)), (3, false, id(5))],
                3
            ),
            [id(5), id(9), id(1)]
        );
        // a change that would leave a message behind unreadable waits
        let far = vec![(3, true, id(1)), (7, false, id(2)), (8, false, id(3))];
        assert_eq!(batch(far.clone(), 3), [id(1), id(2)]);
        assert_eq!(batch(far[1..].to_vec(), 3), [id(2), id(3)]);
        // not further than the engine keeps what it cannot open
        assert_eq!(
            batch(vec![(SYNC_AHEAD + 4, true, id(1))], 3),
            Vec::<Fid>::new()
        );
        // so many at once
        let all: Vec<_> = (0..200u8).map(|n| (3, true, id(n))).collect();
        assert_eq!(batch(all, 3).len(), SYNC_MAX_WANTED);
    }

    #[test]
    fn sy_u3_how_many_are_asked() {
        assert_eq!([1, 2, 3, 4, 5].map(turns), [1, 2, 3, 4, 5]);
        assert_eq!([9, 49, 199].map(turns), [6, 8, 10]);
    }
}

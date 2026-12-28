//! My request box (ADR-024 "The owner", patch D10): people who know my npub
//! leave requests in it; I read it, and decide. And the clock of both sides:
//! when the box is read, when my searches ([`super::search`]) are looked
//! after.
//!
//! **What the readings give away.** Whoever runs floodfills near the slots
//! of my box sees them read, and when. So nothing is read more often than
//! it helps: by itself once a day (a node that runs around the clock: once
//! an hour); every two minutes only while I wait at a screen for somebody
//! who is there now. Only today's slots are read: after midnight nobody but
//! the owner has a reason to look at yesterday's. My own box and the boxes
//! of people I look for are read minutes apart, so that one floodfill does
//! not learn who looks for whom.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use inim_transport_api::{FloodfillKind, NetdbAction, NetdbCopy, NetdbEvent};
use inim_wire::contact::EXPIRY_SKEW_S;
use inim_wire::request_box::{BOX_SLOTS, BoxRecord, BoxRequest, open, slot_seeds};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::enroll::{EnrollRequestView, REPLACED, refused};
use super::search::below;
use super::standing::Standing;
use super::{CrashPoint, Node, NodeEvent};
use crate::db::{BoxReading, BoxRequestRow, Db};
use crate::keeper::{ANSWER_MS, DAY_S, Keeper, UNASKED_MS, day_of};
use crate::{NodeError, Npub, Result};

/// New requests my box's queue takes per hour, as a link's.
pub const BOX_RATE_PER_HOUR: u64 = 20;
/// Pending requests of my box, as of a link; beyond that the oldest goes.
pub const MAX_BOX_QUEUE: usize = 100;
/// Floodfills of each kind asked for every slot of my box.
pub const READ_FLOODFILLS: u8 = 3;
pub const READ_FLOODFILLS_JAVA: u8 = 2;
/// While I wait at the screen my box is read this often …
pub const WATCH_EVERY_MS: u64 = 2 * 60_000;
/// … for at most this long in a row …
pub const WATCH_MS: u64 = 15 * 60_000;
/// … and for this long after I copied my npub to hand it to somebody.
pub const WATCH_COPIED_MS: u64 = 30 * 60_000;
/// The first look by itself comes this long after the router's tunnels are
/// ready (and up to twice as much later): not at the moment of the start.
const START_MS: u64 = 60_000;
/// Between my own box and the boxes of others: at least this, up to twice.
pub const APART_MS: u64 = 4 * 60_000;
/// A screen shown all day does not hold up my searches (and what is still to
/// be wiped of them) longer than this many times.
const PUT_OFF_MAX: u32 = 4;
/// After midnight, while the node runs: within two hours.
const MIDNIGHT_MS: u64 = 2 * 3_600_000;
const HOUR_MS: u64 = 3_600_000;
/// A reading no floodfill answered is repeated after this long, at most
/// [`READ_TRIES`] times.
const REPEAT_MS: u64 = 10 * 60_000;
const READ_TRIES: u32 = 3;
/// Sealed cells remembered as not meant for me, or forged.
const JUNK_MAX: usize = 4_096;

const PENDING: &str = "pending";
const REJECTED: &str = "rejected";
const USED: &str = "used";

/// Actions at a time: the router runs eight, whatever the number of slots in
/// each, and the transport hands over no more. The rest waits here, where the
/// readings of my own box go first (Phase 5 patch 2).
pub const MAX_NETDB: usize = 8;

/// A reading of my box in progress.
#[derive(Debug)]
struct Reading {
    /// token → answers still to come.
    left: BTreeMap<u64, usize>,
    until: u64,
    answered: bool,
    /// Somebody could be asked.
    asked: bool,
    by_itself: bool,
}

/// What the node keeps of both sides in memory.
#[derive(Debug, Default)]
pub(super) struct Boxes {
    /// What the transport must do (ADR-025 A8, A9), and until when an answer
    /// is of use: at most [`MAX_NETDB`] are handed out at a time.
    out: VecDeque<(NetdbAction, u64)>,
    /// Those there is room for.
    go: Vec<NetdbAction>,
    /// Handed out and not answered whole: token → slots left, and until when.
    asked: BTreeMap<u64, (usize, u64)>,
    pub(super) token: u64,
    /// The searches that are open or still to be wiped.
    pub(super) keepers: BTreeMap<[u8; 16], Keeper>,
    /// The router's tunnels were ready once in this run.
    ready: bool,
    reading: Option<Reading>,
    /// The next reading by itself, and how often it was tried in vain.
    read_at: Option<u64>,
    tries: u32,
    /// Somebody sits at the screen until then; the next reading.
    screen_until: u64,
    copied_until: u64,
    watch_at: Option<u64>,
    /// The next look after my searches, and how often it made way for the
    /// readings of my own box.
    searches_at: Option<u64>,
    put_off: u32,
    /// The last action for my own box, and for others'.
    own_at: Option<u64>,
    pub(super) others_at: Option<u64>,
    /// Hashes of cells that hold nothing for me.
    junk: BTreeSet<[u8; 32]>,
}

impl Boxes {
    fn watch_until(&self) -> u64 {
        self.screen_until.max(self.copied_until)
    }

    pub(super) fn wake(&self) -> Option<u64> {
        let mut t: Option<u64> = None;
        let mut arm = |x: Option<u64>| {
            if let Some(x) = x {
                t = Some(t.map_or(x, |y: u64| y.min(x)));
            }
        };
        arm(self.reading.as_ref().map(|r| r.until));
        arm(self.read_at);
        arm(self.watch_at);
        arm(self.searches_at);
        for k in self.keepers.values() {
            arm(k.wake());
        }
        if !self.out.is_empty() {
            // an answer that never comes makes room too
            arm(self.asked.values().map(|(_, t)| *t).min());
        }
        t
    }

    /// Something for the transport to do; `first`: before all others (the
    /// readings of my own box, which nobody else can do for me).
    pub(super) fn ask(&mut self, a: NetdbAction, first: bool, now: u64) {
        let a = (a, now + ANSWER_MS);
        if first {
            let at = self.out.iter().take_while(|(b, _)| self.is_own(b)).count();
            self.out.insert(at, a);
        } else {
            self.out.push_back(a);
        }
        self.hand_out(now);
    }

    fn is_own(&self, a: &NetdbAction) -> bool {
        self.reading
            .as_ref()
            .is_some_and(|r| r.left.contains_key(&token_of(a)))
    }

    /// The next actions there is room for go to the transport.
    pub(super) fn hand_out(&mut self, now: u64) {
        self.asked.retain(|_, (n, until)| *n > 0 && now < *until);
        while self.asked.len() < MAX_NETDB
            && let Some((a, until)) = self.out.pop_front()
        {
            if now >= until {
                // whoever asked has given it up, and asks again later
                continue;
            }
            self.asked
                .insert(token_of(&a), (answers_of(&a), now + ANSWER_MS));
            self.go.push(a);
        }
    }

    /// One of the answers to the action `token`.
    fn answered(&mut self, token: u64) {
        if let Some((n, _)) = self.asked.get_mut(&token) {
            *n = n.saturating_sub(1);
        }
    }

    /// Nothing asked and unanswered.
    pub(super) fn idle(&self) -> bool {
        self.out.is_empty()
            && self.go.is_empty()
            && self.reading.is_none()
            && !self.keepers.values().any(Keeper::busy)
    }
}

impl Boxes {
    /// Tokens of this run: an answer to an earlier run's action is nobody's.
    pub(super) fn new() -> Boxes {
        let b = super::random16();
        Boxes {
            token: u64::from_be_bytes([0, b[0], b[1], b[2], b[3], 0, 0, 0]),
            ..Boxes::default()
        }
    }
}

fn token_of(a: &NetdbAction) -> u64 {
    match a {
        NetdbAction::Publish { token, .. } | NetdbAction::Fetch { token, .. } => *token,
    }
}

/// How many answers an action gets: a reading one for every slot.
fn answers_of(a: &NetdbAction) -> usize {
    match a {
        NetdbAction::Publish { .. } => 1,
        NetdbAction::Fetch { seeds, .. } => seeds.len(),
    }
}

/// `ms` and up to as much again.
fn about(ms: u64) -> u64 {
    ms + u64::from(below(ms as u32))
}

impl Node {
    // -------------------------------------------------------------- owner

    /// Whether and how often I read my box by myself ([`BoxReading`]).
    /// Nobody finds me by npub while it is off.
    pub fn box_reading(&self) -> Result<BoxReading> {
        Ok(self.db.box_reading()?.0)
    }

    /// Changes it: switched on, the box is read at once; switched off, no
    /// more, and an answer still on its way is not looked at. Requests that
    /// wait for my decision stay.
    pub fn set_box_reading(&mut self, m: BoxReading, now: u64) -> Result<()> {
        self.begin(now)?;
        let before = self.box_reading()?;
        self.db.tx(|c| Db::set_box_reading(c, m))?;
        if m == BoxReading::Off {
            self.boxes.reading = None;
            self.boxes.read_at = None;
            self.boxes.watch_at = None;
            self.boxes.screen_until = 0;
            self.boxes.copied_until = 0;
            let mine = slot_seeds(&self.npub);
            self.boxes.out.retain(
                |(a, _)| !matches!(a, NetdbAction::Fetch { seeds, .. } if seeds.contains(&mine[0])),
            );
        } else if before == BoxReading::Off {
            self.read_box(now, false);
        } else {
            self.plan_reading(now)?;
        }
        self.pump(now)
    }

    /// My npub or my requests are on the screen (`shown`), or no more:
    /// somebody I told my npub may be leaving a request right now, so the
    /// box is read at once and every two minutes, for a quarter of an hour
    /// at most until the screen is shown anew.
    pub fn box_screen(&mut self, shown: bool, now: u64) -> Result<()> {
        self.begin(now)?;
        self.boxes.screen_until = if shown { now + WATCH_MS } else { 0 };
        self.watch(shown, now)
    }

    /// I copied my npub: I went to hand it to somebody. The box is read
    /// every two minutes for half an hour, whatever is on the screen.
    pub fn npub_copied(&mut self, now: u64) -> Result<()> {
        self.begin(now)?;
        self.boxes.copied_until = now + WATCH_COPIED_MS;
        self.watch(true, now)
    }

    fn watch(&mut self, begin: bool, now: u64) -> Result<()> {
        if self.box_reading()? == BoxReading::Off {
            return Ok(());
        }
        if begin && self.boxes.watch_at.is_none() {
            // not twice at once, if it was switched on just now
            let read = self.boxes.reading.as_ref().is_some_and(|r| !r.by_itself);
            self.boxes.watch_at = Some(if read { now + WATCH_EVERY_MS } else { now });
        }
        self.box_tick(now)
    }

    /// Asks for today's slots of my box.
    fn read_box(&mut self, now: u64, by_itself: bool) {
        let seeds = slot_seeds(&self.npub).to_vec();
        let mut left = BTreeMap::new();
        let kinds: &[(FloodfillKind, u8)] = if by_itself {
            // The short records on Java floodfills are for those who wait.
            &[(FloodfillKind::I2pd, READ_FLOODFILLS)]
        } else {
            &[
                (FloodfillKind::I2pd, READ_FLOODFILLS),
                (FloodfillKind::Java, READ_FLOODFILLS_JAVA),
            ]
        };
        let mut ask = Vec::new();
        for (kind, floodfills) in kinds {
            self.boxes.token += 1;
            let token = self.boxes.token;
            left.insert(token, usize::from(BOX_SLOTS));
            ask.push(NetdbAction::Fetch {
                token,
                seeds: seeds.clone(),
                day: day_of(now),
                kind: *kind,
                floodfills: *floodfills,
            });
        }
        self.boxes.reading = Some(Reading {
            left,
            until: now + ANSWER_MS,
            answered: false,
            asked: false,
            by_itself,
        });
        for a in ask {
            self.boxes.ask(a, true, now);
        }
        self.boxes.own_at = Some(now);
        self.bump(if by_itself {
            "box_read_by_itself"
        } else {
            "box_read"
        });
    }

    /// An answer of the transport to A8 or A9 (ADR-025 E10, E11).
    pub fn on_netdb_event(&mut self, ev: NetdbEvent, now: u64) -> Result<()> {
        self.begin(now)?;
        let token = ev.token();
        self.boxes.answered(token);
        let mine = self
            .boxes
            .reading
            .as_mut()
            .is_some_and(|r| r.left.contains_key(&token));
        if mine {
            if let NetdbEvent::Fetched {
                copies,
                asked,
                answered_none,
                ..
            } = &ev
            {
                if let Some(r) = self.boxes.reading.as_mut() {
                    r.asked |= *asked > 0;
                }
                self.box_answer(token, copies, *answered_none, now)?;
            }
            return self.pump(now);
        }
        let ids: Vec<[u8; 16]> = self.boxes.keepers.keys().copied().collect();
        for id in ids {
            let mut taken = false;
            self.with_keeper(&id, now, |k, now, env| taken = k.on_event(&ev, now, env))?;
            if taken {
                return self.pump(now);
            }
        }
        self.bump("netdb_late_answer");
        Ok(())
    }

    fn box_answer(
        &mut self,
        token: u64,
        copies: &[NetdbCopy],
        answered_none: u8,
        now: u64,
    ) -> Result<()> {
        let Some(r) = self.boxes.reading.as_mut() else {
            return Ok(());
        };
        if let Some(n) = r.left.get_mut(&token) {
            *n -= 1;
            if *n == 0 {
                r.left.remove(&token);
            }
        }
        let first = !r.answered && (answered_none > 0 || !copies.is_empty());
        r.answered |= first;
        let over = r.left.is_empty();
        if first {
            // The day's reading: a floodfill has seen it.
            self.db.tx(|c| Db::set_box_read_at(c, now))?;
        }
        for c in copies {
            self.read_record(&c.payload, now)?;
        }
        if over {
            self.reading_over(now)?;
        }
        Ok(())
    }

    fn reading_over(&mut self, now: u64) -> Result<()> {
        let Some(r) = self.boxes.reading.take() else {
            return Ok(());
        };
        if r.answered {
            self.boxes.tries = 0;
        } else if r.by_itself {
            self.boxes.tries += 1;
            if self.boxes.tries < READ_TRIES {
                self.boxes.read_at = Some(now + REPEAT_MS);
                return Ok(());
            }
            if !r.asked {
                // no floodfill knows of it: not given up for the day
                self.boxes.read_at = Some(now + HOUR_MS);
                return Ok(());
            }
            self.boxes.tries = 0;
            // Not before tomorrow.
            self.boxes.read_at = Some(midnight(now) + u64::from(below(MIDNIGHT_MS as u32)));
            return Ok(());
        }
        if !r.answered && !r.asked && self.boxes.watch_at.is_some() {
            // somebody sits at the screen, and the router has no tunnels yet
            self.boxes.watch_at = Some(now + UNASKED_MS);
        }
        self.plan_reading(now)
    }

    fn read_record(&mut self, payload: &[u8], now: u64) -> Result<()> {
        let Ok(rec) = BoxRecord::decode(payload) else {
            self.bump("box_record_shape");
            return Ok(());
        };
        for cell in rec.occupied() {
            let Some(sealed) = cell.sealed() else {
                // of a later version (ADR-024 "The format")
                self.bump("box_cell_unknown");
                continue;
            };
            let hash: [u8; 32] = Sha256::digest(sealed).into();
            if self.boxes.junk.contains(&hash) {
                continue;
            }
            let request = open(sealed, &self.secret())
                .map(Zeroizing::new)
                .and_then(|p| BoxRequest::unpack(&p))
                .and_then(|r| r.verify(&self.npub).map(|()| r));
            match request {
                Ok(r) => self.on_box_request(&r, now)?,
                Err(e) => {
                    self.bump(match e.category() {
                        "signature" => "box_signature",
                        "protocol_mismatch" => "box_protocol_mismatch",
                        _ => "box_request_shape",
                    });
                    if self.boxes.junk.len() >= JUNK_MAX {
                        self.boxes.junk.clear();
                    }
                    self.boxes.junk.insert(hash);
                }
            }
        }
        Ok(())
    }

    /// A request sealed to me and signed for me.
    fn on_box_request(&mut self, r: &BoxRequest, now: u64) -> Result<()> {
        let now_s = now / 1000;
        if r.npub == self.npub {
            self.bump("box_own");
            return Ok(());
        }
        if let Err(e) = r.check_time(now_s) {
            self.bump(match e.category() {
                "expired" => "box_expired",
                _ => "box_future",
            });
            return Ok(());
        }
        if self.db.is_blocked(&r.npub)? {
            self.bump("box_blocked");
            return Ok(());
        }
        if let Some(known) = self.db.box_request(&r.npub, &r.id)? {
            self.bump("box_duplicate");
            if known.state == PENDING && self.box_consent(&r.npub, &r.id, r.created_at, now)? {
                self.accept_waiting_in_box(&r.npub, now)?;
            }
            return Ok(());
        }
        let theirs: Vec<BoxRequestRow> = self
            .db
            .box_requests()?
            .into_iter()
            .filter(|x| x.npub == r.npub)
            .collect();
        if theirs.iter().any(|x| x.created_at >= r.created_at) {
            // Replaced by a newer one that I have seen.
            self.bump("box_stale");
            return Ok(());
        }
        match self.standing_in_box(&r.npub, r.created_at, now_s)? {
            Standing::New => {}
            // Written before we met: it did its work or was not needed.
            Standing::Met => {
                self.bump("box_already_contact");
                return Ok(());
            }
            Standing::GivenUp | Standing::LostMe => self.bump("box_asks_again"),
        }
        if self.db.box_arrivals_since(now_s.saturating_sub(3_599))? >= BOX_RATE_PER_HOUR {
            // Not remembered: it comes up at the next reading.
            self.bump("box_rate");
            return Ok(());
        }
        let bytes = r.encode().map_err(|e| refused(&e))?;
        let queue: Vec<BoxRequestRow> = self
            .db
            .box_requests()?
            .into_iter()
            .filter(|x| x.state == PENDING && x.npub != r.npub)
            .collect();
        self.db.tx(|c| {
            for x in theirs.iter().filter(|x| x.state != USED) {
                Db::delete_box_request(c, &x.npub, &x.id)?;
            }
            if queue.len() >= MAX_BOX_QUEUE
                && let Some(x) = queue.first()
            {
                Db::delete_box_request(c, &x.npub, &x.id)?;
            }
            Db::insert_box_request(
                c,
                &BoxRequestRow {
                    npub: r.npub,
                    id: r.id,
                    request: Some(Zeroizing::new(bytes)),
                    created_at: r.created_at,
                    expires_at: r.expires_at,
                    state: PENDING.into(),
                    received_at: now_s,
                },
            )?;
            Db::add_box_arrival(c, now_s, now_s.saturating_sub(3_599))
        })?;
        if queue.len() >= MAX_BOX_QUEUE {
            self.bump("box_queue_evicted");
        }
        self.bump(if theirs.is_empty() {
            "box_request_queued"
        } else {
            "box_request_replaced"
        });
        self.hit(CrashPoint::BoxAfterRequestPersisted)?;
        let consent = self.box_consent(&r.npub, &r.id, r.created_at, now)?;
        if !(consent && self.accept_waiting_in_box(&r.npub, now)?) {
            self.box_queue_changed()?;
        }
        self.refresh_enroll_wake()
    }

    /// Whether a request of `npub` written at `created_at` needs no decision
    /// of mine: I look for `npub`, or asked it before it wrote (it does not
    /// have my request, or it would have answered it), or we had both agreed
    /// and it gave that up before it was finished.
    fn box_consent(&self, npub: &Npub, id: &[u8; 16], created_at: u64, now: u64) -> Result<bool> {
        match self.standing_in_box(npub, created_at, now / 1000)? {
            Standing::New => {}
            // each of us wants the other again (patch P5.5)
            Standing::LostMe if self.wanted_again(npub)? => {}
            s => return Ok(s == Standing::GivenUp),
        }
        Ok(match self.asked_at(npub)? {
            Some((mine, _)) if mine == *id => false,
            Some((_, t)) => t < created_at,
            None => self.looks_for(npub)?,
        })
    }

    fn box_queue_changed(&mut self) -> Result<()> {
        let waiting = self.box_queue()?.len();
        self.tell(NodeEvent::BoxRequests { waiting });
        Ok(())
    }

    /// The pending requests of my box, for [`Node::enrollment_requests`],
    /// with the time each was written.
    pub(super) fn box_queue(&self) -> Result<Vec<(u64, EnrollRequestView)>> {
        let mut out = Vec::new();
        for x in self.db.box_requests()? {
            let Some(b) = &x.request else { continue };
            let standing = self.standing_in_box(&x.npub, x.created_at, 0)?;
            if ![Standing::New, Standing::LostMe].contains(&standing)
                || self.answers_by_itself(&x.npub, x.created_at)?
            {
                // We are about to meet another way.
                continue;
            }
            if let Ok(r) = BoxRequest::decode(b) {
                out.push((
                    x.created_at,
                    EnrollRequestView {
                        id: x.id,
                        link: false,
                        npub: x.npub,
                        name: r.name,
                        note: r.note,
                        received_at: x.received_at,
                        by_npub: true,
                        again: standing == Standing::LostMe,
                        expires_at: Some(x.expires_at),
                    },
                ));
            }
        }
        Ok(out)
    }

    /// Whether `npub` has a request of mine that is later than one it wrote
    /// at `t`: if it still looks for me it answers mine by itself, and if
    /// not, its own is dead and mine waits for its decision.
    fn answers_by_itself(&self, npub: &Npub, t: u64) -> Result<bool> {
        let there = self
            .open_request(npub)?
            .is_some_and(|r| r.state == super::enroll::IN_ACK);
        Ok(there && self.asked_at(npub)?.is_some_and(|(_, mine)| mine >= t))
    }

    /// Accepts a request from my box: I use the invitation in it. If its
    /// seeker is a contact of mine, that contact has lost me: the old access
    /// is revoked first, as [`Node::revoke_contact`] does.
    pub(super) fn accept_box_request(
        &mut self,
        npub: &Npub,
        id: &[u8; 16],
        now: u64,
    ) -> Result<()> {
        let bytes = match self.db.box_request(npub, id)?.map(|x| x.request) {
            Some(Some(b)) => b,
            _ => return Err(NodeError::Refused("no_pending_request")),
        };
        let r = BoxRequest::decode(&bytes).map_err(|e| refused(&e))?;
        if r.check_time(now / 1000).is_err() {
            return Err(NodeError::Refused("invitation_expired"));
        }
        if self.db.is_blocked(npub)? {
            return Err(NodeError::Refused("blocked"));
        }
        if self.answers_by_itself(npub, r.created_at)? {
            return Err(NodeError::Refused("enrollment_pending"));
        }
        match self.standing_in_box(npub, r.created_at, now / 1000)? {
            // Every lane full: said before anything is given up.
            Standing::New => drop(self.place()?),
            Standing::GivenUp => self.drop_half_made(npub, now)?,
            Standing::LostMe => {
                self.revoke_inner(npub, now)?;
                self.bump("enroll_old_contact_revoked");
                self.hit(CrashPoint::AgainAfterOldRevoked)?;
            }
            Standing::Met => return Err(NodeError::Refused("already_contact")),
        }
        if let Some(old) = self.open_request(npub)?
            && old.id != *id
        {
            self.end_request(&old, Some(REPLACED), now)?;
        }
        self.use_checked(r.invitation(), None, None, false, now)?;
        self.db.tx(|c| Db::settle_box_request(c, npub, id, USED))?;
        self.bump("box_request_accepted");
        self.box_queue_changed()?;
        self.refresh_enroll_wake()
    }

    /// The request of `npub` in my box is accepted because I look for it or
    /// asked it myself; whether there was one that could be.
    pub(super) fn accept_waiting_in_box(&mut self, npub: &Npub, now: u64) -> Result<bool> {
        let Some(x) = self
            .db
            .box_requests()?
            .into_iter()
            .find(|x| x.npub == *npub && x.state == PENDING)
        else {
            return Ok(false);
        };
        if let Some((_, t)) = self.asked_at(npub)?
            && t >= x.created_at
        {
            // My request is the later one: it is answered by itself.
            return Ok(false);
        }
        match self.accept_box_request(npub, &x.id, now) {
            Ok(()) => {
                self.bump("box_consented");
                Ok(true)
            }
            Err(NodeError::Refused(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub(super) fn reject_box_request(&mut self, npub: &Npub, id: &[u8; 16]) -> Result<()> {
        if !self
            .db
            .box_request(npub, id)?
            .is_some_and(|x| x.state == PENDING)
        {
            return Err(NodeError::Refused("no_pending_request"));
        }
        self.db
            .tx(|c| Db::settle_box_request(c, npub, id, REJECTED))?;
        self.bump("box_rejected");
        self.box_queue_changed()
    }

    /// `npub` is a contact: its requests in my box have done their work.
    pub(super) fn box_requests_met(&mut self, npub: &Npub) -> Result<()> {
        let mut any = false;
        for x in self.db.box_requests()? {
            if x.npub == *npub && x.state == PENDING {
                self.db
                    .tx(|c| Db::settle_box_request(c, npub, &x.id, USED))?;
                any = true;
            }
        }
        if any {
            self.box_queue_changed()?;
        }
        Ok(())
    }

    /// Every request of a blocked npub goes, and my search for it ends.
    pub(super) fn box_block(&mut self, npub: &Npub, now: u64) -> Result<()> {
        let mut any = false;
        for x in self.db.box_requests()? {
            if x.npub == *npub {
                any |= x.state == PENDING;
                self.db.tx(|c| Db::delete_box_request(c, npub, &x.id))?;
            }
        }
        if any {
            self.box_queue_changed()?;
        }
        if let Some(s) = self.db.open_search(npub)? {
            self.withdraw_search(&s.id, now)?;
        }
        Ok(())
    }

    /// Requests whose term is over leave my box, the decided ones too.
    pub(super) fn box_requests_expire(&mut self, now: u64) -> Result<()> {
        let mut any = false;
        for x in self.db.box_requests()? {
            if now / 1000 > x.expires_at + EXPIRY_SKEW_S {
                any |= x.state == PENDING;
                self.db.tx(|c| Db::delete_box_request(c, &x.npub, &x.id))?;
                self.bump("box_request_expired");
            }
        }
        if any {
            self.box_queue_changed()?;
        }
        Ok(())
    }

    // -------------------------------------------------------------- clock

    /// What the transport must ask or put in the network database (ADR-025
    /// A8, A9), in order.
    pub fn take_netdb_actions(&mut self) -> Vec<NetdbAction> {
        std::mem::take(&mut self.boxes.go)
    }

    /// The router's tunnels are ready (the first E5 of the run): what is due
    /// today begins in a minute or two, the two kinds of boxes minutes
    /// apart, the one that waited longer first.
    pub(super) fn boxes_ready(&mut self, now: u64) -> Result<()> {
        if self.boxes.ready {
            return Ok(());
        }
        self.boxes.ready = true;
        self.plan_reading(now)?;
        self.plan_searches(now)?;
        let first = now + about(START_MS);
        let own = self.boxes.read_at.is_some_and(|t| t <= now);
        let others = self.boxes.searches_at.is_some_and(|t| t <= now);
        let second = first + about(APART_MS);
        let read_day = self.db.box_reading()?.1.map(day_of);
        let checked = self
            .db
            .searches()?
            .iter()
            .filter(|s| self.boxes.keepers.contains_key(&s.id))
            .map(|s| s.checked_day)
            .min()
            .flatten();
        let own_first = !others || read_day <= checked;
        if own {
            self.boxes.read_at = Some(if own_first { first } else { second });
        }
        if others {
            self.boxes.searches_at = Some(if own && own_first { second } else { first });
        }
        Ok(())
    }

    /// Sets the next reading of my box by itself.
    fn plan_reading(&mut self, now: u64) -> Result<()> {
        let (mode, read_at) = self.db.box_reading()?;
        self.boxes.read_at = match mode {
            _ if !self.boxes.ready => None,
            BoxReading::Off => None,
            BoxReading::Daily if read_at.map(day_of) != Some(day_of(now)) => {
                // Due by a new day while the node runs, or never read yet.
                Some(self.boxes.read_at.map_or(now, |t| t.max(now)))
            }
            BoxReading::Daily => Some(midnight(now) + u64::from(below(MIDNIGHT_MS as u32))),
            BoxReading::Hourly => Some(read_at.map_or(now, |t| {
                (t + HOUR_MS - HOUR_MS / 6 + u64::from(below((HOUR_MS / 3) as u32))).max(now)
            })),
        };
        Ok(())
    }

    /// Sets the next look after my searches, not later than it was set.
    pub(super) fn plan_searches(&mut self, now: u64) -> Result<()> {
        if !self.boxes.ready || self.boxes.keepers.is_empty() {
            self.boxes.searches_at = None;
            return Ok(());
        }
        let before = self.boxes.searches_at;
        self.boxes.searches_at = if self.boxes.keepers.values().any(|k| k.due(now)) {
            Some(before.unwrap_or(now))
        } else {
            self.boxes
                .keepers
                .values()
                .map(|k| k.due_at(now))
                .min()
                .map(|t| t.max(now) + about(MIDNIGHT_MS / 2))
                .into_iter()
                .chain(before)
                .min()
        };
        Ok(())
    }

    /// The timers of both sides.
    pub(super) fn box_tick(&mut self, now: u64) -> Result<()> {
        // answers that never came
        if self.boxes.reading.as_ref().is_some_and(|r| r.until <= now) {
            self.reading_over(now)?;
        }
        // somebody waits at the screen
        if self.boxes.watch_at.is_some_and(|t| t <= now) {
            if now >= self.boxes.watch_until() {
                self.boxes.watch_at = None;
                self.plan_reading(now)?;
            } else {
                self.boxes.watch_at = Some(now + WATCH_EVERY_MS);
                self.read_box(now, false);
            }
        }
        // by itself, apart from the boxes of others
        if self.boxes.read_at.is_some_and(|t| t <= now) {
            let apart = self.boxes.others_at.map(|t| t + APART_MS);
            let theirs = self.boxes.keepers.values().any(Keeper::busy);
            if self.boxes.watch_at.is_some() || self.boxes.reading.is_some() {
                // read by hand just now: that is today's reading
                self.boxes.read_at = None;
            } else if theirs || apart.is_some_and(|t| now < t) {
                self.boxes.read_at = Some(now + about(APART_MS));
            } else {
                self.boxes.read_at = None;
                self.read_box(now, true);
            }
        }
        if self.boxes.searches_at.is_some_and(|t| t <= now) {
            let apart = self.boxes.own_at.map(|t| t + APART_MS);
            let mine = self.boxes.watch_at.is_some()
                || self.boxes.reading.is_some()
                || apart.is_some_and(|t| now < t);
            if mine && self.boxes.put_off < PUT_OFF_MAX {
                self.boxes.put_off += 1;
                self.boxes.searches_at = Some(now + about(APART_MS));
            } else {
                self.boxes.put_off = 0;
                self.look_after_searches(now)?;
            }
        }
        let due: Vec<[u8; 16]> = self
            .boxes
            .keepers
            .iter()
            .filter(|(_, k)| k.wake().is_some_and(|t| t <= now))
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            self.with_keeper(&id, now, |k, now, env| k.tick(now, env))?;
        }
        Ok(())
    }

    /// The searches due are looked after, one or two at a time.
    fn look_after_searches(&mut self, now: u64) -> Result<()> {
        self.boxes.searches_at = None;
        let busy = self.boxes.keepers.values().filter(|k| k.busy()).count();
        let mut due: Vec<(Option<u32>, [u8; 16])> = Vec::new();
        for s in self.db.searches()? {
            if self.boxes.keepers.get(&s.id).is_some_and(|k| k.due(now)) {
                due.push((s.checked_day, s.id));
            }
        }
        due.sort();
        for (_, id) in due.iter().take(2usize.saturating_sub(busy)) {
            let over = self.db.search(id)?.is_none_or(|s| s.request.is_none());
            self.with_keeper(id, now, |k, now, env| {
                if over {
                    k.wipe(now, env);
                } else {
                    k.start(now, env);
                }
            })?;
        }
        if due.len() + busy > 2 || due.len() > 2 {
            // the others in half a minute
            self.boxes.searches_at = Some(now + about(20_000));
            return Ok(());
        }
        self.plan_searches(now)?;
        if self.boxes.searches_at == Some(now) {
            self.boxes.searches_at = Some(now + about(60_000));
        }
        Ok(())
    }

    /// After a start: what was asked before is forgotten; the searches that
    /// are open or not wiped yet go on, and a request accepted just before a
    /// crash is settled.
    pub(super) fn box_resume(&mut self, now: u64) -> Result<()> {
        for s in self.db.searches()? {
            if s.request.is_none() && s.to_wipe && s.state == "expired" {
                self.db.tx(|c| Db::search_wiped(c, &s.id))?;
                continue;
            }
            if (s.request.is_some() || s.to_wipe) && !self.boxes.keepers.contains_key(&s.id) {
                self.load_keeper(&s.id)?;
            }
            if s.request.is_some() && now < s.live_until {
                // still within the half hour after it was made
                self.with_keeper(&s.id, now, |k, now, env| k.live(now, s.live_until, env))?;
            }
        }
        for x in self.db.box_requests()? {
            if x.state != PENDING {
                continue;
            }
            if self.db.invite_in(&x.id, &x.npub)?.is_some() {
                self.db
                    .tx(|c| Db::settle_box_request(c, &x.npub, &x.id, USED))?;
            } else if self.box_consent(&x.npub, &x.id, x.created_at, now)? {
                self.accept_waiting_in_box(&x.npub, now)?;
            }
        }
        Ok(())
    }
}

fn midnight(now: u64) -> u64 {
    (u64::from(day_of(now)) + 1) * DAY_S * 1000
}

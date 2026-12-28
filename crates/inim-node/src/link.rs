//! Frame layer of the node (p3-binding §3, §4, §6): outbound frames per peer
//! with retry, backoff and datagram kinds, per-peer pacing and window,
//! selective retransmit of fragments, retries to a silent peer in send
//! order, and a group's messages never further ahead of the oldest one the
//! peer has not taken than MLS can read them (Phase 5 patch 1). A peer that
//! does not answer is asked with one unit now and then, and gets the rest
//! when it is heard; what has to wait is kept without its bytes (patch 2).
//! No engine and no I/O: the node feeds it frames and ACKs and takes the
//! datagrams it emits.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use inim_wire::{AckEntry, AckLevel, FrameType, split};
use sha2::{Digest, Sha256};

use crate::answers::{Answers, Diag};
use crate::pace::Pace;
use crate::ways::WaysReader;
use crate::{
    AWAY_ATTEMPTS, AWAY_LONG_FACTOR, AWAY_LONG_MS, AWAY_NEW_MS, AWAY_NEW_SHARE_MS, AWAY_PROBE_MS,
    AWAY_SHARE_MS, AWAY_SOON_GAP_MS, AWAY_SOON_MS, COLD_GAP_MS, DatagramKind, ENROLL_EAGER_MS,
    FIRST_RETRY_MS, HELD_PROBE_MS, IGNORED_ATTEMPTS, LOST_PROBE_MS, LOST_PROBES, LOST_WAY_MS, Npub,
    ORDER_WINDOW, PAST_EPOCHS, PATIENCE, RETRY_CAP_MS, TIMEOUT_MAX_MS, TIMES_KEPT, WAY_PLACES,
};

/// What an outbound frame carries, for the node to act on its ACK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum What {
    /// A group message (commit, proposal or app message): its transport id
    /// and group.
    Group { id: [u8; 32], group: Vec<u8> },
    /// A Welcome: its transport id and group.
    Welcome { id: [u8; 32], group: Vec<u8> },
    /// A `KP_FETCH` (frame id = request id).
    KpFetch,
    /// An `OFFER_STATE` with the author's state of the offer whose Welcome
    /// has this transport id (ADR-021 item 9).
    Offer { welcome: [u8; 32] },
    /// An `OFFER_STATE` query for that offer, to its author.
    OfferQuery { welcome: [u8; 32] },
    /// A `RECOVERY` step of the request `request` for `group` (ADR-021
    /// item 10); a newer step of it replaces an older one.
    Recovery { group: Vec<u8>, request: [u8; 32] },
    /// An `ENROLL_REQ` for the invitation `id` of `inviter` (ADR-005 step 3).
    EnrollReq { id: [u8; 16], inviter: Npub },
    /// An `ENROLL_RESP` to `claimant`'s request for the invitation `id`.
    EnrollResp { id: [u8; 16], claimant: Npub },
    /// Another member's offer relayed to its target as the very `EVENT`
    /// (its transport id; patch C2).
    Relay { id: [u8; 32] },
    /// A `SYNC_REQ` for `group` (Phase 5 patch P5.4).
    Sync { group: Vec<u8> },
    /// A `HELLO` of a lane that opened at `since` (patch D3): first in its
    /// peer's queue, done on the peer's `ACK` (RECEIVED) of it, given up
    /// once the peer is heard after `since` or after
    /// [`crate::HELLO_ATTEMPTS`].
    Hello { since: u64 },
}

/// Where a group message stands among those this device made for its group
/// (Phase 5 patch 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Order {
    pub group: Vec<u8>,
    /// Its place: every message, commit and proposal this device made for
    /// the group counts one, whoever got it.
    pub no: u64,
    /// The epoch it was made in.
    pub epoch: u64,
    /// An application message (a commit or a proposal otherwise).
    pub app: bool,
    /// It says how to reach this device or this device its peer (a key of a
    /// lane, a card): the peer may not be able to answer anything before it
    /// has it. It goes ahead of all others.
    pub way: bool,
}

/// The messages of one group on their way to one peer, by their place.
#[derive(Debug, Default)]
struct Lineup {
    /// place → (frame, epoch, application message).
    on_way: BTreeMap<u64, ([u8; 16], u64, bool)>,
    /// Application messages that have to wait for older ones, not sent yet.
    waiting: BTreeSet<u64>,
    /// Commits and proposals that have to.
    changes: BTreeSet<u64>,
    /// Those the peer holds unopened.
    held: BTreeSet<u64>,
}

impl Lineup {
    /// Whether the message at `no` may leave: MLS reads a message as long as
    /// fewer than [`crate::OUT_OF_ORDER`] later ones of its sender were
    /// read, and as long as the reader is at most [`PAST_EPOCHS`] epochs
    /// further. So nothing leaves that would take the peer further than that
    /// from a message it has not got.
    ///
    /// What the peer holds unopened never holds up a change of the group: it
    /// may be what the peer lacks to read it. Nor do messages that wait for
    /// such a one; should the peer be too far on when they leave, they are
    /// encrypted again.
    fn may_leave(&self, no: u64, epoch: u64, app: bool) -> bool {
        let Some(first) = self.on_way.keys().next() else {
            return true;
        };
        if app {
            return no <= first.saturating_add(ORDER_WINDOW);
        }
        let stuck = self.held.contains(first);
        // a commit takes the peer to the next epoch
        self.on_way
            .range(..no)
            .filter(|(k, (_, _, a))| {
                *a && !self.held.contains(k) && !(stuck && self.waiting.contains(k))
            })
            .map(|(_, (_, e, _))| *e)
            .min()
            .is_none_or(|oldest| epoch < oldest.saturating_add(PAST_EPOCHS))
    }
}

/// What an `ACK` entry said of an outbound frame ([`Link::on_ack`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    /// `DELIVERED`: done, the frame is gone from the link.
    Delivered(What),
    /// `UNREADABLE`: the peer will never read it; gone from the link too.
    Unreadable(What),
    /// `RECEIVED` of the whole frame: the peer holds it and has not opened
    /// it. It stays, asked about again now and then.
    Held(What),
}

/// The attempts of a frame so far, and when the first of them left.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Tries {
    attempts: u32,
    since: Option<u64>,
}

impl Tries {
    /// Whether these are `n` attempts, and as long as `n` take at the pace a
    /// link begins with ([`retry_delay_ms`]): a way that answers within a
    /// second has not been tried enough after ten.
    pub fn enough(self, n: u32, now: u64) -> bool {
        let least = FIRST_RETRY_MS * 4 / 5 * ((1u64 << n.min(20)) - 1);
        self.attempts >= n && self.since.is_some_and(|t| now >= t + least)
    }
}

/// Outbound frames, all or one peer's.
type Frames<'a> = Box<dyn Iterator<Item = (&'a (Npub, [u8; 16]), &'a Outbound)> + 'a>;

/// When a unit left, the last [`TIMES_KEPT`] times, and how often. One that
/// left longer ago than any answer takes ([`crate::TIMEOUT_MAX_MS`]) counts no
/// more: the peer was away.
#[derive(Debug, Clone, Default)]
struct Gone {
    at: VecDeque<u64>,
    times: u32,
}

impl Gone {
    /// It leaves; `old`: how long an earlier time counts.
    fn leaves(&mut self, now: u64, old: u64) {
        if self.last().is_none_or(|t| t.saturating_add(old) < now) {
            *self = Gone::default();
        }
        if self.at.len() == TIMES_KEPT {
            self.at.pop_front();
        }
        self.at.push_back(now);
        self.times += 1;
    }

    fn last(&self) -> Option<u64> {
        self.at.back().copied()
    }

    /// The time before the last.
    fn before(&self) -> Option<u64> {
        self.at.iter().rev().nth(1).copied()
    }
}

/// One frame to one peer.
#[derive(Debug)]
pub(crate) struct Outbound {
    pub what: What,
    /// Encoded datagrams; index = fragment index (one entry if unfragmented).
    units: Vec<Vec<u8>>,
    /// When each left.
    gone: Vec<Gone>,
    fragmented: bool,
    /// Fragments the peer reported RECEIVED (its latest report).
    received: BTreeSet<u16>,
    /// Attempts started (1 = the first send).
    pub attempt: u32,
    /// When the first of them left.
    since: Option<u64>,
    /// Units of the current attempt not yet handed out.
    units_left: usize,
    /// When the next attempt is due; `None` while the current one is still
    /// being paced out (the timer starts with its last unit).
    pub next_due: Option<u64>,
    /// Send order among this link's frames (assigned at enqueue).
    seq: u64,
    /// When the current attempt's last unit left.
    sent_at: Option<u64>,
    /// Its units go first in the peer's queue (a `HELLO`, patch D3, or
    /// [`Order::way`]).
    first: bool,
    /// Its place among its group's messages, if it is one.
    order: Option<Order>,
    /// The peer said it holds the whole frame unopened: a retry only asks
    /// (one unit).
    held: bool,
    /// What the peer lacks to read it has to come from elsewhere
    /// ([`Link::park`]).
    parked: bool,
    /// Attempts in a row after which the peer was heard, but of this frame
    /// nothing.
    ignored: Tries,
    /// Those behind it wait for it no longer.
    passed: bool,
    /// Attempts in a row after which nothing at all came from the peer.
    silent: u32,
    /// How often the wait after an attempt has doubled for silence. While it
    /// is 0, the frame goes again as soon as later ones have overtaken it.
    grown: u32,
    /// Attempts since the peer last said something of this frame, more than
    /// that it is of no use yet: from [`crate::PATIENCE`] on the wait doubles
    /// with each, whatever else the peer says. A peer that comes back leaves
    /// that many.
    tried: u32,
    /// When the peer last said that it has the frame and can do nothing with
    /// it yet: that one goes out again was not lost.
    word: Option<u64>,
    /// The peer is away: this frame goes when it is heard.
    deferred: bool,
    /// A unit of it has left in this run.
    left: bool,
}

impl Outbound {
    /// Its retries begin anew: nothing of the silence so far counts.
    fn start_anew(&mut self) {
        self.attempt = 0;
        self.since = None;
        self.ignored = Tries::default();
        self.silent = 0;
        self.grown = 0;
        self.tried = 0;
    }

    /// A frame that has not left, without its bytes.
    fn new(what: What, seq: u64, order: Option<Order>) -> Outbound {
        Outbound {
            what,
            units: Vec::new(),
            gone: Vec::new(),
            fragmented: false,
            received: BTreeSet::new(),
            attempt: 0,
            since: None,
            units_left: 0,
            next_due: None,
            seq,
            sent_at: None,
            first: false,
            order,
            held: false,
            parked: false,
            ignored: Tries::default(),
            passed: false,
            silent: 0,
            grown: 0,
            tried: 0,
            word: None,
            deferred: false,
            left: false,
        }
    }

    fn set_units(
        &mut self,
        t: FrameType,
        frame: [u8; 16],
        body: &[u8],
    ) -> Result<(), inim_wire::WireError> {
        self.units = split(t, frame, body)?
            .iter()
            .map(|f| f.encode())
            .collect::<Result<Vec<_>, _>>()?;
        self.gone = vec![Gone::default(); self.units.len()];
        self.fragmented = self.units.len() > 1;
        Ok(())
    }

    /// Its place among its peer's frames: a first frame ahead of all, then
    /// send order (the head of a silent peer's retries, patch D3).
    fn rank(&self) -> (bool, u64) {
        (!self.first, self.seq)
    }
}

/// A unit waiting for the peer's window.
#[derive(Debug, Clone)]
struct Queued {
    frame: [u8; 16],
    kind: DatagramKind,
}

#[derive(Debug, Default)]
struct PeerLink {
    /// A frame from this peer arrived since start, or since its session was
    /// new again ([`Link::fresh_session`]) (E-3: a New Session is
    /// established only then).
    warm: bool,
    /// Datagrams that are not frames of this link (an `ACK`, a control
    /// frame): sent before its frame units and, to a cold peer, under the
    /// same gap (patch D3: a router takes one New Session per 200 ms).
    ctl: VecDeque<(DatagramKind, Vec<u8>)>,
    /// What it is owed as answers.
    answers: Answers,
    /// (frame id, fragment index) → when it left.
    in_flight: BTreeMap<([u8; 16], u16), u64>,
    /// The way to it and back.
    pace: Pace,
    last_unit_ms: Option<u64>,
    /// Units by their frame's place ([`Outbound::rank`]) and index: a retry
    /// of an older frame goes ahead of a newer frame's first attempt.
    queue: BTreeMap<((bool, u64), u16), Queued>,
    /// When a datagram from this peer last arrived.
    heard_ms: Option<u64>,
    /// It has not answered [`AWAY_ATTEMPTS`] attempts in a row, or not been
    /// heard since the start: only [`Self::prober`] goes on being tried,
    /// with one unit, and after it one unit of another frame, each in turn,
    /// until the peer is heard.
    away: bool,
    /// Since when.
    away_since: Option<u64>,
    /// The first of the frames that wait for it, asking for all of them.
    prober: Option<[u8; 16]>,
    /// Whose turn it is to go with it.
    turn: usize,
}

impl PeerLink {
    /// It was there a little while ago, and is not heard any more.
    fn lost_way(&self, now: u64) -> bool {
        self.away && self.heard_ms.is_some_and(|t| now < t + LOST_WAY_MS)
    }
}

/// A message of a group that has to wait for older ones: its bytes stay with
/// the engine until it leaves.
#[derive(Debug, Clone)]
struct Waiting {
    what: What,
    order: Order,
    seq: u64,
}

/// A unit handed out by [`Link::pump`].
#[derive(Debug)]
pub(crate) struct Unit {
    pub peer: Npub,
    pub kind: DatagramKind,
    pub bytes: Vec<u8>,
    /// The first unit of a group message (its transport id) to this peer in
    /// this run: that it left is noted before it does.
    pub begins: Option<[u8; 32]>,
}

#[derive(Debug, Default)]
pub(crate) struct Link {
    out: BTreeMap<(Npub, [u8; 16]), Outbound>,
    peers: BTreeMap<Npub, PeerLink>,
    /// The messages of each group on their way to each peer.
    lineups: BTreeMap<(Npub, Vec<u8>), Lineup>,
    /// Those that have to wait for older ones.
    waits: BTreeMap<(Npub, [u8; 16]), Waiting>,
    /// Those that have to wait no longer: the node supplies their bytes
    /// ([`Link::take_wanted`], [`Link::supply`]).
    wanted: Vec<(Npub, [u8; 16])>,
    next_seq: u64,
    /// Peers that are away and asked, when units left last.
    absent: u64,
    /// What the application may read of the ways.
    ways: WaysReader,
    /// Peers whose lane is not open: nothing is handed out for them, and no
    /// attempt begins (Phase 5 patch P5.5).
    shut: BTreeSet<Npub>,
    /// Every attempt as Datagram2: the enrollment link, whose first unit
    /// goes to a peer that may not hold the sender's LeaseSet (§7.4).
    d2_only: bool,
}

/// Datagram kind of an attempt (ADR-002): Datagram3 first, Datagram2 on the
/// first retry, then alternating.
pub fn kind_of_attempt(attempt: u32) -> DatagramKind {
    if attempt % 2 == 1 {
        DatagramKind::D3
    } else {
        DatagramKind::D2
    }
}

/// Delay after attempt `attempt` (1-based) before the next one: 3 s × 2^(n−1)
/// with ±20 % jitter derived from the frame, the peer and the attempt (so a
/// rerun of the same frame keeps its schedule), capped at 10 min.
pub fn retry_delay_ms(frame: &[u8; 16], peer: &Npub, attempt: u32) -> u64 {
    let base = FIRST_RETRY_MS.saturating_mul(1u64 << attempt.saturating_sub(1).min(20));
    // factor in [0.8, 1.2]: 800 + r·400/255 per mille
    let per_mille = 800 + spread(frame, peer, attempt) * 400 / 255;
    (base.saturating_mul(per_mille) / 1000).min(RETRY_CAP_MS)
}

/// 0..=255, the same for the same attempt of the same frame.
fn spread(frame: &[u8; 16], peer: &Npub, attempt: u32) -> u64 {
    let mut h = Sha256::new();
    h.update(b"INIM/retry-jitter/v1");
    h.update(frame);
    h.update(peer);
    h.update(attempt.to_be_bytes());
    u64::from(h.finalize()[0])
}

/// How long after attempt `attempt` its answer is waited for: the peer's
/// timeout, doubled `grown` times. While no round trip has been measured,
/// [`retry_delay_ms`]'s spread of ± 20 %; then none is shorter than the
/// timeout (0 to 25 % longer).
fn wait_ms(frame: &[u8; 16], peer: &Npub, attempt: u32, grown: u32, pace: &Pace) -> u64 {
    let base = pace.timeout().saturating_mul(1u64 << grown.min(20));
    let r = spread(frame, peer, attempt);
    let per_mille = if pace.measured() {
        1000 + r * 250 / 255
    } else {
        800 + r * 400 / 255
    };
    (base.saturating_mul(per_mille) / 1000).min(RETRY_CAP_MS)
}

impl Link {
    /// A link that sends every attempt as Datagram2 (§7.4: enrollment).
    pub fn d2_only() -> Link {
        Link {
            d2_only: true,
            ..Link::default()
        }
    }

    /// Nothing on its way. A frame its peer holds and cannot read before
    /// something else reaches it is asked about now and then, and is not on
    /// its way ([`Self::park`]); nor are those that wait for such a one.
    pub fn is_idle(&self) -> bool {
        self.out.values().all(|o| o.parked)
            && self
                .lineups
                .iter()
                .all(|((p, _), l)| self.waits_for_others(p, l))
            && self
                .peers
                .values()
                .all(|p| p.queue.is_empty() && p.ctl.is_empty() && p.answers.due().is_none())
    }

    /// Whether what waits in `l` cannot get further before something that is
    /// not mine to send reaches `peer`.
    fn waits_for_others(&self, peer: &Npub, l: &Lineup) -> bool {
        l.waiting.is_empty() && l.changes.is_empty()
            || l.on_way
                .values()
                .next()
                .and_then(|(f, _, _)| self.out.get(&(*peer, *f)))
                .is_some_and(|first| first.parked)
    }

    /// Whether the link has frames that are not done.
    pub fn has_frames(&self) -> bool {
        !self.out.is_empty()
    }

    /// Whether one more message of `group` could leave for `peer` now: its
    /// window is not full (patch 2).
    pub fn has_room(&self, peer: &Npub, group: &[u8]) -> bool {
        self.lineups
            .get(&(*peer, group.to_vec()))
            .and_then(|l| l.on_way.keys().next().zip(l.on_way.keys().next_back()))
            .is_none_or(|(first, last)| last - first < ORDER_WINDOW)
    }

    /// The peer holds `frame` and lacks something that is not mine to send
    /// (a change of the group, its user's consent): until it says otherwise
    /// nothing is on its way.
    pub fn park(&mut self, peer: &Npub, frame: &[u8; 16]) {
        if let Some(o) = self.out.get_mut(&(*peer, *frame)) {
            o.parked = o.held;
        }
    }

    fn parked<'a>(
        &'a mut self,
        peer: Option<&'a Npub>,
        group: &'a [u8],
    ) -> impl Iterator<Item = &'a mut Outbound> {
        self.out
            .iter_mut()
            .filter(move |((p, _), o)| {
                o.parked
                    && peer.is_none_or(|x| x == p)
                    && matches!(&o.what, What::Group { group: g, .. } if g == group)
            })
            .map(|(_, o)| o)
    }

    pub fn has_parked(&mut self, peer: &Npub, group: &[u8]) -> bool {
        self.parked(Some(peer), group).next().is_some()
    }

    /// What parked frames of `group` (to `peer`, or to all) waited for may
    /// have come: they are on their way again, and asked about soon.
    pub fn unpark(&mut self, peer: Option<&Npub>, group: &[u8], now: u64) {
        for o in self.parked(peer, group) {
            o.parked = false;
            if o.deferred {
                continue;
            }
            let soon = now + HELD_PROBE_MS;
            o.next_due = Some(o.next_due.map_or(soon, |d| d.min(soon)));
        }
    }

    /// A datagram to `peer` that is not a frame of this link (an `ACK`, a
    /// control frame): it leaves before the peer's frame units, and to a
    /// cold peer no sooner than [`COLD_GAP_MS`] after the previous unit
    /// (patch D3).
    pub fn push_control(&mut self, peer: Npub, kind: DatagramKind, bytes: Vec<u8>) {
        self.peers
            .entry(peer)
            .or_default()
            .ctl
            .push_back((kind, bytes));
    }

    /// `e` is this device's answer to a frame of `peer`: it leaves with the
    /// next `ACK` to it ([`Self::take_answers`]).
    pub fn answer(&mut self, peer: Npub, e: AckEntry, diag: Diag) {
        self.peers.entry(peer).or_default().answers.owe(e, diag);
    }

    /// The `ACK`s that are due. None is while another control frame to the
    /// peer has not left yet (a cold peer gets one unit per
    /// [`COLD_GAP_MS`]).
    pub fn take_answers(&mut self, now: u64) -> Vec<(Npub, Vec<AckEntry>, Diag)> {
        let mut out = Vec::new();
        for (peer, pl) in &mut self.peers {
            if pl.ctl.is_empty() {
                out.extend((pl.answers.take(now).into_iter()).map(|(es, diag)| (*peer, es, diag)));
            }
        }
        out
    }

    /// The peer's session is new (its `HELLO` reset it here, or our lane
    /// opened again, patch D3): it is cold again (one unit per
    /// [`COLD_GAP_MS`] until it is heard), nothing is in flight, and every
    /// frame to it but a `HELLO` starts its retries anew (what it sent
    /// before went into the old session).
    pub fn fresh_session(&mut self, peer: &Npub) {
        let pl = self.peers.entry(*peer).or_default();
        pl.warm = false;
        pl.in_flight.clear();
        pl.pace = Pace::default();
        for (_, o) in self
            .out
            .range_mut((*peer, [0u8; 16])..=(*peer, [0xffu8; 16]))
        {
            if !matches!(o.what, What::Hello { .. }) {
                o.start_anew();
            }
        }
    }

    /// This device is in another network (Phase 5 patch P5.5): what was
    /// measured of the ways, and all silence so far, says nothing any more.
    /// Everybody something waits for is asked now, and from the beginning
    /// ([`FIRST_RETRY_MS`], doubled each time); whoever is away with one unit,
    /// as always, and whoever has been for a day as much more seldom after
    /// that as before. Nobody else hears a word. The sessions stay: a `HELLO`
    /// keeps its attempts, and what a peer holds unopened its time.
    pub fn network_changed(&mut self, now: u64) {
        for pl in self.peers.values_mut() {
            pl.pace = Pace::default();
            pl.in_flight.clear();
        }
        for ((peer, _), o) in &mut self.out {
            if matches!(o.what, What::Hello { .. }) {
                continue;
            }
            o.start_anew();
            let away = self.peers.get(peer).is_some_and(|p| p.away);
            if let Some(d) = o.next_due.as_mut().filter(|_| away || !o.held) {
                *d = (*d).min(now);
            }
        }
    }

    /// Whether a datagram from `peer` arrived after `since`.
    pub fn heard_after(&self, peer: &Npub, since: u64) -> bool {
        self.peers
            .get(peer)
            .and_then(|p| p.heard_ms)
            .is_some_and(|h| h > since)
    }

    /// Adds a frame that goes first in `peer`'s queue, at every attempt (a
    /// `HELLO`, patch D3): it is the peer's oldest frame for the retries to
    /// a silent peer. A first frame already outbound to `peer` is replaced.
    pub fn enqueue_first(
        &mut self,
        peer: Npub,
        t: FrameType,
        frame: [u8; 16],
        body: &[u8],
        what: What,
    ) -> Result<(), inim_wire::WireError> {
        let old: Vec<[u8; 16]> = self
            .out
            .range((peer, [0u8; 16])..=(peer, [0xffu8; 16]))
            .filter(|(_, o)| matches!(o.what, What::Hello { .. }))
            .map(|((_, f), _)| *f)
            .collect();
        for f in old {
            self.remove(&peer, &f);
        }
        let mut o = Outbound::new(what, 0, None);
        o.first = true;
        o.set_units(t, frame, body)?;
        self.out.insert((peer, frame), o);
        self.asks_now(&peer, &frame);
        self.start_attempt(&peer, &frame);
        Ok(())
    }

    /// The frames that have not to wait for others.
    pub fn outbound(&self) -> impl Iterator<Item = (&(Npub, [u8; 16]), &Outbound)> {
        self.out.iter()
    }

    /// What `frame` to `peer` carries, and its attempts so far.
    pub fn frame(&self, peer: &Npub, frame: &[u8; 16]) -> Option<(&What, Tries)> {
        self.out.get(&(*peer, *frame)).map(|o| {
            let tries = Tries {
                attempts: o.attempt,
                since: o.since,
            };
            (&o.what, tries)
        })
    }

    /// Every frame to `peer`, those that have to wait among them.
    pub fn frames_to(&self, peer: &Npub) -> Vec<([u8; 16], What)> {
        let all = (*peer, [0u8; 16])..=(*peer, [0xffu8; 16]);
        self.out
            .range(all.clone())
            .map(|((_, f), o)| (*f, o.what.clone()))
            .chain(
                self.waits
                    .range(all)
                    .map(|((_, f), w)| (*f, w.what.clone())),
            )
            .collect()
    }

    /// A datagram from `peer` arrived: the peer is warm and not silent. If
    /// it was silent, every frame to it whose last attempt left longer ago
    /// than an answer takes ([`Pace::timeout`]) is due now, so the next tick
    /// resends them all at once in send order (frames sent more recently may
    /// still be on their way and keep their timers).
    pub fn heard(&mut self, peer: &Npub, now: u64) {
        let was_silent = self.silent_heads_of(Some(peer)).contains_key(peer);
        let pl = self.peers.entry(*peer).or_default();
        pl.warm = true;
        if pl.away && !pl.lost_way(now) {
            // the way of before says nothing of this one
            pl.pace = Pace::default();
        }
        pl.heard_ms = Some(pl.heard_ms.map_or(now, |h| h.max(now)));
        self.ways.heard(peer);
        let wait = pl.pace.timeout();
        if pl.away {
            self.back(peer, now);
        } else if was_silent {
            for (_, o) in self
                .out
                .range_mut((*peer, [0u8; 16])..=(*peer, [0xffu8; 16]))
            {
                let old = o.sent_at.is_some_and(|t| t.saturating_add(wait) <= now);
                if let Some(d) = o.next_due.as_mut()
                    && old
                {
                    *d = (*d).min(now);
                }
            }
        }
    }

    /// `peer` does not answer: of the frames to it only the first goes on
    /// being tried, with one unit (patch 2). The others wait until the peer
    /// is heard.
    fn leave_alone(&mut self, peer: &Npub, now: u64) {
        let pl = self.peers.entry(*peer).or_default();
        if pl.away || self.d2_only {
            return;
        }
        self.ways.away(peer);
        pl.away = true;
        pl.away_since = Some(now);
        pl.queue.clear();
        pl.in_flight.clear();
        pl.pace.rest();
        for (_, o) in self
            .out
            .range_mut((*peer, [0u8; 16])..=(*peer, [0xffu8; 16]))
        {
            o.next_due = None;
            o.units_left = 0;
            o.deferred = true;
        }
        self.pick_prober(peer, None);
    }

    /// The first of the frames to a peer that is away asks for them all: one
    /// that it holds unopened only if there is no other. `asked`: when, and
    /// how often, the one before it did, which is not on its way any more.
    fn pick_prober(&mut self, peer: &Npub, asked: Option<(u64, u32, u32)>) {
        let first = self
            .out
            .range((*peer, [0u8; 16])..=(*peer, [0xffu8; 16]))
            .min_by_key(|(_, o)| (o.parked, o.rank()))
            .map(|((_, f), _)| *f);
        self.peers.entry(*peer).or_default().prober = first;
        let Some(f) = first else {
            return;
        };
        match (asked, self.out.get_mut(&(*peer, f))) {
            (Some((t, n, g)), Some(o)) => {
                o.deferred = false;
                o.attempt = o.attempt.max(n);
                o.grown = o.grown.max(g);
                o.next_due = Some(t.saturating_add(AWAY_PROBE_MS));
            }
            _ => self.start_attempt(peer, &f),
        }
    }

    /// A start: nobody was heard yet. To every peer the first of its frames
    /// asks, with one unit, and the others follow when it answers.
    pub fn ask_first(&mut self, now: u64) {
        let peers: BTreeSet<Npub> = self.out.keys().map(|(p, _)| *p).collect();
        for p in peers {
            if self.peers.get(&p).is_none_or(|pl| pl.heard_ms.is_none()) {
                self.leave_alone(&p, now);
            }
        }
    }

    /// Whether `peer` is taken to be away.
    pub fn is_away(&self, peer: &Npub) -> bool {
        self.peers.get(peer).is_some_and(|p| p.away)
    }

    /// `peer` was away and is heard: everything that waited for it is due,
    /// in send order, with its retries begun anew.
    fn back(&mut self, peer: &Npub, now: u64) {
        let pl = self.peers.entry(*peer).or_default();
        pl.away = false;
        pl.away_since = None;
        pl.prober = None;
        pl.turn = 0;
        let wait = pl.pace.timeout();
        for (_, o) in self
            .out
            .range_mut((*peer, [0u8; 16])..=(*peer, [0xffu8; 16]))
        {
            o.silent = 0;
            o.grown = 0;
            o.tried = o.tried.min(PATIENCE);
            if std::mem::take(&mut o.deferred) {
                o.next_due = Some(if o.held { now + HELD_PROBE_MS } else { now });
            } else if let Some(d) = o.next_due.as_mut() {
                // the one that asked: this may be its answer, and it left
                // with one unit only
                let left = o.sent_at.unwrap_or(0).saturating_add(wait);
                let soon = if o.units.len() > 1 {
                    now
                } else {
                    left.max(now)
                };
                *d = (*d).min(soon);
            }
            if !matches!(o.what, What::Hello { .. }) {
                o.attempt = 0;
                o.since = None;
            }
        }
    }

    /// Every frame to `peer` waiting for a retry is due now, but a `HELLO`
    /// (patch D3: the peer's `HELLO` reset its sessions, so what left before
    /// it is lost). A frame whose attempt is still being paced out goes with
    /// it anyway.
    pub fn due_now(&mut self, peer: &Npub, now: u64) {
        for (_, o) in self
            .out
            .range_mut((*peer, [0u8; 16])..=(*peer, [0xffu8; 16]))
            .filter(|(_, o)| !matches!(o.what, What::Hello { .. }))
        {
            if let Some(d) = o.next_due.as_mut() {
                *d = (*d).min(now);
            }
        }
    }

    /// For each silent peer, when its oldest frame waiting for a retry is
    /// due (a `HELLO` counts as older than any, patch D3). A peer is silent
    /// when it has sent nothing since that frame's last attempt left
    /// (offline, or the network is split). Retries to a silent peer go out
    /// only with this frame's, in send order (p3-binding §6): fewer retries
    /// while the peer is away, and when it is back it gets the frames in the
    /// order they were sent.
    ///
    /// Once its round trip is known, a peer that was heard after the oldest
    /// frame's last attempt but one is not silent yet, only because that
    /// frame has just left again: the others keep their time (Phase 5
    /// patch 3).
    fn silent_heads(&self) -> BTreeMap<Npub, u64> {
        self.silent_heads_of(None)
    }

    /// [`Self::silent_heads`] for one peer, or for all (`None`).
    fn silent_heads_of(&self, only: Option<&Npub>) -> BTreeMap<Npub, u64> {
        let frames: Frames<'_> = match only {
            Some(p) => Box::new(self.out.range((*p, [0u8; 16])..=(*p, [0xffu8; 16]))),
            None => Box::new(self.out.iter()),
        };
        // the rank, when it is due, when it left, whether an answer came
        // before it left again
        type Head = ((bool, u64), u64, u64, bool);
        let mut heads: BTreeMap<Npub, Head> = BTreeMap::new();
        for ((peer, _), o) in frames {
            let (Some(due), Some(sent), false) = (o.next_due, o.sent_at, o.held) else {
                continue;
            };
            let head = (o.rank(), due, sent, o.attempt > 1 && o.silent == 0);
            let e = heads.entry(*peer).or_insert(head);
            if head.0 < e.0 {
                *e = head;
            }
        }
        heads
            .into_iter()
            .filter(|(peer, (_, _, sent, answered))| {
                self.peers.get(peer).is_none_or(|p| {
                    p.heard_ms.is_none_or(|h| h < *sent) && !(*answered && p.pace.measured())
                })
            })
            .map(|(peer, (_, due, _, _))| (peer, due))
            .collect()
    }

    /// Adds a frame for `peer` and starts its first attempt. A frame already
    /// outbound to that peer is left as it is (its schedule continues).
    /// Errors when the body does not fit in 64 fragments.
    pub fn enqueue(
        &mut self,
        peer: Npub,
        t: FrameType,
        frame: [u8; 16],
        body: &[u8],
        what: What,
    ) -> Result<(), inim_wire::WireError> {
        self.enqueue_in(peer, t, frame, body, what, None)
    }

    /// [`Self::enqueue`] for a message of a group with its place in it: it
    /// waits, unsent, while the peer lacks one too far behind it.
    pub fn enqueue_in(
        &mut self,
        peer: Npub,
        t: FrameType,
        frame: [u8; 16],
        body: &[u8],
        what: What,
        order: Option<Order>,
    ) -> Result<(), inim_wire::WireError> {
        if self.has_frame(&peer, &frame) {
            return Ok(());
        }
        // (0 is a `HELLO`'s: before all that go first)
        let seq = self.next_seq + 1;
        let mut out = Outbound::new(what, seq, order.clone());
        out.first = order.as_ref().is_some_and(|o| o.way);
        out.set_units(t, frame, body)?;
        self.next_seq += 1;
        if let Some(o) = order {
            let l = self.lineups.entry((peer, o.group.clone())).or_default();
            l.on_way.insert(o.no, (frame, o.epoch, o.app));
            let ahead = if o.way { WAY_PLACES } else { 0 };
            if !l.may_leave(o.no.saturating_sub(ahead), o.epoch, o.app) {
                if o.app {
                    l.waiting.insert(o.no);
                } else {
                    l.changes.insert(o.no);
                }
                self.waits.insert(
                    (peer, frame),
                    Waiting {
                        what: out.what,
                        order: o,
                        seq,
                    },
                );
                return Ok(());
            }
        }
        if out.first {
            self.out.insert((peer, frame), out);
            self.asks_now(&peer, &frame);
        } else {
            self.out.insert((peer, frame), out);
            self.hasten(&peer);
        }
        self.start_attempt(&peer, &frame);
        Ok(())
    }

    /// `frame` goes first: to a peer that is away it asks for all the others,
    /// at once, whatever asked until now.
    fn asks_now(&mut self, peer: &Npub, frame: &[u8; 16]) {
        let pl = self.peers.entry(*peer).or_default();
        if !pl.away {
            return;
        }
        let before = pl.prober.replace(*frame);
        pl.queue.clear();
        if let Some(o) = before.and_then(|b| self.out.get_mut(&(*peer, b))) {
            o.next_due = None;
            o.units_left = 0;
            o.deferred = true;
        }
    }

    /// Something new for a peer that is away: it is asked soon, if it was
    /// not just now.
    fn hasten(&mut self, peer: &Npub) {
        let gap = (self.absent * AWAY_NEW_SHARE_MS).clamp(AWAY_NEW_MS, AWAY_PROBE_MS);
        let Some(f) = self.peers.get(peer).and_then(|p| p.prober) else {
            return;
        };
        if let Some(o) = self.out.get_mut(&(*peer, f))
            && let (Some(d), Some(sent)) = (o.next_due.as_mut(), o.sent_at)
        {
            *d = (*d).min(sent.saturating_add(gap));
        }
    }

    /// The messages that may leave now and whose bytes the link has not got.
    pub fn take_wanted(&mut self) -> Vec<(Npub, [u8; 16], What)> {
        std::mem::take(&mut self.wanted)
            .into_iter()
            .filter_map(|(p, f)| self.out.get(&(p, f)).map(|o| (p, f, o.what.clone())))
            .collect()
    }

    /// The bytes of a message [`Self::take_wanted`] asked for: it leaves.
    pub fn supply(
        &mut self,
        peer: &Npub,
        t: FrameType,
        frame: [u8; 16],
        body: &[u8],
    ) -> Result<(), inim_wire::WireError> {
        if let Some(o) = self.out.get_mut(&(*peer, frame))
            && o.units.is_empty()
        {
            o.set_units(t, frame, body)?;
            self.start_attempt(peer, &frame);
        }
        Ok(())
    }

    /// Sends the messages of `group` to `peer` that no longer have to wait.
    fn release(&mut self, peer: &Npub, group: &[u8]) {
        let key = (*peer, group.to_vec());
        let Some(l) = self.lineups.get_mut(&key) else {
            return;
        };
        // the messages in the window, then the changes, each in its order
        let end = l
            .on_way
            .keys()
            .next()
            .map_or(0, |f| f.saturating_add(ORDER_WINDOW));
        let mut go: Vec<u64> = l.waiting.range(..=end).copied().collect();
        l.waiting.retain(|no| *no > end);
        for no in l.changes.clone() {
            let epoch = l.on_way.get(&no).map_or(0, |(_, e, _)| *e);
            if !l.may_leave(no, epoch, false) {
                break;
            }
            l.changes.remove(&no);
            go.push(no);
        }
        let frames: Vec<[u8; 16]> = go
            .iter()
            .filter_map(|no| l.on_way.get(no).map(|(f, _, _)| *f))
            .collect();
        for frame in frames {
            if let Some(w) = self.waits.remove(&(*peer, frame)) {
                let mut o = Outbound::new(w.what, w.seq, Some(w.order));
                o.first = o.order.as_ref().is_some_and(|o| o.way);
                self.out.insert((*peer, frame), o);
                self.wanted.push((*peer, frame));
            }
        }
        if self.lineups.get(&key).is_some_and(|l| l.on_way.is_empty()) {
            self.lineups.remove(&key);
        }
    }

    /// The message at `order` holds up those behind it no longer (it is
    /// done, or the peer keeps passing it over).
    fn step_aside(&mut self, peer: &Npub, order: &Order) {
        if let Some(l) = self.lineups.get_mut(&(*peer, order.group.clone())) {
            l.on_way.remove(&order.no);
            l.waiting.remove(&order.no);
            l.changes.remove(&order.no);
            l.held.remove(&order.no);
        }
        self.release(peer, &order.group);
    }

    /// How many messages wait, unsent, for older ones to reach `peer`.
    #[cfg(any(test, feature = "sim"))]
    pub fn waiting(&self, peer: &Npub) -> usize {
        self.lineups
            .iter()
            .filter(|((p, _), _)| p == peer)
            .map(|(_, l)| l.waiting.len() + l.changes.len())
            .sum()
    }

    /// The frames on their way.
    #[cfg(feature = "sim")]
    pub fn busy_for_test(&self) -> String {
        self.out
            .iter()
            .filter(|(_, o)| !o.parked)
            .map(|((p, f), o)| {
                format!(
                    "{} to {}: {}, place {:?}, attempt {}, held {}, ignored {}, deferred {}; ",
                    hex::encode(&f[..4]),
                    hex::encode(&p[..4]),
                    match &o.what {
                        What::Group { .. } => "group message",
                        What::Welcome { .. } => "Welcome",
                        _ => "other",
                    },
                    o.order.as_ref().map(|x| (x.no, x.epoch, x.app)),
                    o.attempt,
                    o.held,
                    o.ignored.attempts,
                    o.deferred
                )
            })
            .chain(
                self.lineups
                    .iter()
                    .filter(|((p, _), l)| !self.waits_for_others(p, l))
                    .map(|((p, _), l)| {
                        format!(
                            "{} wait to {}; ",
                            l.waiting.len() + l.changes.len(),
                            hex::encode(&p[..4])
                        )
                    }),
            )
            .collect()
    }

    pub fn has_frame(&self, peer: &Npub, frame: &[u8; 16]) -> bool {
        self.out.contains_key(&(*peer, *frame)) || self.waits.contains_key(&(*peer, *frame))
    }

    /// Whether a unit of `frame` to `peer` has left.
    pub fn has_left(&self, peer: &Npub, frame: &[u8; 16]) -> bool {
        self.out
            .get(&(*peer, *frame))
            .is_some_and(|o| o.sent_at.is_some())
    }

    /// Starts the next attempt: the first sends every unit; a retry only
    /// the fragments not RECEIVED, or every unit when the peer holds them
    /// all but has not delivered the frame.
    fn start_attempt(&mut self, peer: &Npub, frame: &[u8; 16]) {
        let Some(ob) = self.out.get_mut(&(*peer, *frame)) else {
            return;
        };
        if ob.units.is_empty() {
            // its bytes come first
            self.wanted.push((*peer, *frame));
            return;
        }
        let pl = self.peers.entry(*peer).or_default();
        let asks = pl.away && *pl.prober.get_or_insert(*frame) == *frame;
        ob.deferred = pl.away && !asks;
        if ob.deferred {
            ob.next_due = None;
            return;
        }
        let rank = ob.rank();
        ob.attempt += 1;
        ob.tried += 1;
        let kind = if self.d2_only {
            DatagramKind::D2
        } else {
            kind_of_attempt(ob.attempt)
        };
        let all: Vec<u16> = (0..ob.units.len() as u16).collect();
        let mut send: Vec<u16> = all
            .iter()
            .copied()
            .filter(|i| !ob.received.contains(i))
            .collect();
        if ob.held {
            // the peer has it all: one unit asks what became of it
            send = vec![0];
        } else if send.is_empty() || !ob.fragmented {
            send = all;
        }
        if asks {
            send.truncate(1);
        }
        ob.units_left = send.len();
        ob.next_due = None;
        // Forget what of this frame was in flight: it is resent now.
        pl.in_flight.retain(|(f, _), _| f != frame);
        pl.queue.retain(|_, q| &q.frame != frame);
        for index in send {
            pl.queue.insert(
                (rank, index),
                Queued {
                    frame: *frame,
                    kind,
                },
            );
        }
        if asks {
            self.take_along(peer, frame);
        }
    }

    /// One unit of another frame goes with the one that asks a peer that is
    /// away, each frame in its turn: the peer may be there and have nothing
    /// to say to the first (a message of a group it has yet to be invited
    /// to, say).
    fn take_along(&mut self, peer: &Npub, asking: &[u8; 16]) {
        let mut others: Vec<((bool, u64), [u8; 16])> = self
            .out
            .range((*peer, [0u8; 16])..=(*peer, [0xffu8; 16]))
            .filter(|((_, f), o)| f != asking && !o.units.is_empty())
            .map(|((_, f), o)| (o.rank(), *f))
            .collect();
        others.sort_unstable();
        let pl = self.peers.entry(*peer).or_default();
        // one that goes first goes along each time
        let (rank, frame) = match others.first() {
            None => return,
            Some(o) if !o.0.0 => *o,
            _ => {
                pl.turn = pl.turn.wrapping_add(1);
                others[(pl.turn - 1) % others.len()]
            }
        };
        let Some(o) = self.out.get_mut(&(*peer, frame)) else {
            return;
        };
        o.attempt += 1;
        o.tried += 1;
        let index = (0..o.units.len() as u16)
            .find(|i| !o.received.contains(i))
            .unwrap_or(0);
        pl.queue.insert(
            (rank, index),
            Queued {
                frame,
                kind: kind_of_attempt(o.attempt),
            },
        );
    }

    /// The peers whose lane is not open, all of them. Their frames keep their
    /// place, as they are: a transport that is down would only lose them.
    pub fn set_shut(&mut self, shut: BTreeSet<Npub>) {
        self.shut = shut;
    }

    /// Hands out every unit the windows allow, at most `limit`.
    pub fn pump(&mut self, now: u64, limit: usize, out: &mut Vec<Unit>) {
        let mut handed = 0;
        let peers: Vec<Npub> = (self.peers.keys().copied())
            .filter(|p| !self.shut.contains(p))
            .collect();
        let away = (self.peers.values()).filter(|p| p.away && p.prober.is_some());
        self.absent = away.clone().count() as u64;
        let heard = away.filter(|p| p.heard_ms.is_some()).count() as u64;
        let soon = AWAY_SOON_GAP_MS.max(heard * AWAY_SHARE_MS);
        for peer in peers {
            self.again(&peer, now);
            loop {
                if handed >= limit {
                    return;
                }
                let Some(pl) = self.peers.get_mut(&peer) else {
                    break;
                };
                let wait = pl.pace.timeout();
                pl.in_flight.retain(|_, at| now.saturating_sub(*at) < wait);
                if pl.in_flight.is_empty() && pl.last_unit_ms.is_none_or(|t| t + wait <= now) {
                    pl.pace.rest();
                }
                // To a cold peer one unit per gap, whatever it carries
                // (patch D3: the peer's router takes one New Session per
                // 200 ms, `INCOMING_SESSIONS_MINIMAL_INTERVAL`).
                let gap_ok = pl
                    .last_unit_ms
                    .is_none_or(|t| now.saturating_sub(t) >= COLD_GAP_MS);
                if !pl.ctl.is_empty() {
                    if !(pl.warm || gap_ok) {
                        break;
                    }
                    let Some((kind, bytes)) = pl.ctl.pop_front() else {
                        break;
                    };
                    pl.last_unit_ms = Some(now);
                    out.push(Unit {
                        peer,
                        kind,
                        bytes,
                        begins: None,
                    });
                    handed += 1;
                    continue;
                }
                let Some(((rank, index), q)) =
                    pl.queue.first_key_value().map(|(k, q)| (*k, q.clone()))
                else {
                    break;
                };
                let may = if pl.warm {
                    pl.in_flight.len() < pl.pace.window()
                } else {
                    gap_ok
                };
                if !may {
                    break;
                }
                pl.queue.remove(&(rank, index));
                let Some(ob) = self.out.get_mut(&(peer, q.frame)) else {
                    continue; // finished meanwhile
                };
                let Some(bytes) = ob.units.get(usize::from(index)).cloned() else {
                    continue;
                };
                pl.in_flight.insert((q.frame, index), now);
                pl.last_unit_ms = Some(now);
                let g = &mut ob.gone[usize::from(index)];
                // (to a peer that is away the questions are up to a minute
                // apart: the last one was not answered)
                let old = if pl.away {
                    AWAY_PROBE_MS
                } else {
                    TIMEOUT_MAX_MS
                };
                g.leaves(now, old);
                let unheard = !ob.held && g.before().is_some_and(|b| ob.word.is_none_or(|w| w < b));
                self.ways.left(&peer, pl.away, unheard);
                ob.since.get_or_insert(now);
                ob.units_left = ob.units_left.saturating_sub(1);
                let begins = match &ob.what {
                    What::Group { id, .. } if !std::mem::replace(&mut ob.left, true) => Some(*id),
                    _ => None,
                };
                if ob.deferred {
                    // it went along with the one that asks
                    ob.sent_at = Some(now);
                } else if ob.units_left == 0 {
                    let grown = ob.grown.max(ob.tried.saturating_sub(PATIENCE));
                    let mut delay = wait_ms(&q.frame, &peer, ob.attempt, grown, &pl.pace);
                    if pl.lost_way(now) && ob.tried <= PATIENCE + LOST_PROBES {
                        delay = delay.min(LOST_PROBE_MS.max(pl.pace.timeout()));
                    }
                    if pl.heard_ms.is_some()
                        && pl.away_since.is_some_and(|t| now < t + AWAY_SOON_MS)
                    {
                        let less = spread(&q.frame, &peer, ob.attempt) * soon / (5 * 255);
                        delay = delay.min(soon - less);
                    }
                    if pl.away_since.is_some_and(|t| now >= t + AWAY_LONG_MS) {
                        delay = delay.saturating_mul(AWAY_LONG_FACTOR);
                    }
                    if self.d2_only && ob.since.is_some_and(|t| now < t + ENROLL_EAGER_MS) {
                        delay = delay.min(TIMEOUT_MAX_MS);
                    }
                    ob.next_due = Some(now + delay);
                    ob.sent_at = Some(now);
                }
                out.push(Unit {
                    peer,
                    kind: q.kind,
                    bytes,
                    begins,
                });
                handed += 1;
            }
        }
    }

    /// Whether a fragmented frame has units waiting (for the crash point
    /// "between fragments").
    pub fn fragmented_queued(&self) -> bool {
        self.peers.iter().any(|(peer, pl)| {
            pl.queue.values().any(|q| {
                self.out
                    .get(&(*peer, q.frame))
                    .is_some_and(|o| o.fragmented)
            })
        })
    }

    /// Frames whose retry timer expired, per peer in send order. To a
    /// silent peer none goes before the oldest waiting frame is due; then
    /// every expired one goes with it.
    pub fn due(&self, now: u64) -> Vec<(Npub, [u8; 16])> {
        let mut due: Vec<(Npub, (bool, u64), [u8; 16])> = self
            .out
            .iter()
            .filter(|((p, _), o)| o.next_due.is_some_and(|d| d <= now) && !self.shut.contains(p))
            .map(|((p, f), o)| (*p, o.rank(), *f))
            .collect();
        due.sort();
        let heads = self.silent_heads();
        due.retain(|(p, _, _)| heads.get(p).is_none_or(|d| *d <= now));
        due.into_iter().map(|(p, _, f)| (p, f)).collect()
    }

    pub fn retry(&mut self, peer: &Npub, frame: &[u8; 16], now: u64) {
        let heard = self.peers.get(peer).and_then(|p| p.heard_ms);
        let mut passed_over = None;
        if let Some(ob) = self.out.get_mut(&(*peer, *frame)) {
            let answered = heard.zip(ob.sent_at).is_some_and(|(h, s)| h >= s);
            if answered || ob.sent_at.is_none() {
                ob.silent = 0;
                ob.grown = if ob.held { ob.grown + 1 } else { 0 };
                if let Some(pl) = self.peers.get_mut(peer) {
                    pl.pace.lost(now);
                }
            } else {
                ob.silent += 1;
                // one that was there just now: the way may be broken
                let known = self.peers.get(peer).is_some_and(|p| p.pace.measured());
                let lost_way = self.peers.get(peer).is_some_and(|p| p.lost_way(now));
                if !(known && ob.silent == 1 || lost_way) {
                    ob.grown += 1;
                }
            }
            if ob.silent >= AWAY_ATTEMPTS && !self.d2_only && !self.is_away(peer) {
                self.leave_alone(peer, now);
                return;
            }
        }
        if let Some(ob) = self.out.get_mut(&(*peer, *frame)) {
            // The peer is there and says nothing of this frame, time after
            // time: the ones behind it wait no longer (it goes on being
            // retried).
            if !ob.held && heard.zip(ob.sent_at).is_some_and(|(h, s)| h > s) {
                ob.ignored.attempts += 1;
                ob.ignored.since = ob.ignored.since.or(ob.sent_at);
                if !ob.passed && ob.ignored.enough(IGNORED_ATTEMPTS, now) {
                    ob.passed = true;
                    passed_over = ob.order.clone();
                }
            } else {
                ob.ignored = Tries::default();
            }
        }
        self.start_attempt(peer, frame);
        if let Some(o) = passed_over {
            self.step_aside(peer, &o);
        }
    }

    /// Whether any frame to `peer` is outbound.
    pub fn has_peer(&self, peer: &Npub) -> bool {
        self.out
            .range((*peer, [0u8; 16])..=(*peer, [0xffu8; 16]))
            .next()
            .is_some()
    }

    /// Relays to peers that are away: the sender's own resend covers a longer
    /// silence (patch C2).
    pub fn vain_relays(&self) -> Vec<(Npub, [u8; 16])> {
        self.out
            .iter()
            .filter(|((p, _), o)| matches!(o.what, What::Relay { .. }) && self.is_away(p))
            .map(|(k, _)| *k)
            .collect()
    }

    /// The numbers of the way to each peer, as they are when somebody asks.
    pub fn ways(&self) -> &WaysReader {
        &self.ways
    }

    /// Forgets a `HELLO` to `peer`: there is nobody to say it to any more.
    pub fn forget_hello(&mut self, peer: &Npub) {
        let all = (*peer, [0u8; 16])..=(*peer, [0xffu8; 16]);
        let hellos: Vec<[u8; 16]> = self
            .out
            .range(all)
            .filter(|(_, o)| matches!(o.what, What::Hello { .. }))
            .map(|((_, f), _)| *f)
            .collect();
        for f in hellos {
            self.remove(peer, &f);
        }
    }

    /// Forgets a frame; what it carried, if there was one.
    pub fn remove(&mut self, peer: &Npub, frame: &[u8; 16]) -> Option<What> {
        if let Some(w) = self.waits.remove(&(*peer, *frame)) {
            self.step_aside(peer, &w.order);
            return Some(w.what);
        }
        let mut asked = false;
        if let Some(pl) = self.peers.get_mut(peer) {
            pl.in_flight.retain(|(f, _), _| f != frame);
            pl.queue.retain(|_, q| &q.frame != frame);
            asked = pl.prober == Some(*frame);
        }
        let ob = self.out.remove(&(*peer, *frame))?;
        if asked {
            // the next one asks
            self.pick_prober(peer, ob.sent_at.map(|t| (t, ob.attempt, ob.grown)));
        }
        if let Some(o) = &ob.order {
            self.step_aside(peer, o);
        }
        Some(ob.what)
    }

    /// One ACK entry from `peer` at `now`: what it says of a frame of this
    /// link; `None` when nothing is to be done (a fragment's `RECEIVED`, a
    /// frame that is not outbound any more).
    ///
    /// `fresh`: the entry is what the `ACK` was made for, the first in it.
    pub fn on_ack(&mut self, peer: &Npub, e: &AckEntry, fresh: bool, now: u64) -> Option<Answer> {
        self.peers.entry(*peer).or_default().warm = true;
        self.measure(peer, e, fresh, now);
        if e.level == AckLevel::Received
            && e.frags.as_ref().is_none_or(Vec::is_empty)
            && let Some(o) = self.out.get_mut(&(*peer, e.id))
        {
            o.word = Some(now);
        }
        let what = self.out.get(&(*peer, e.id)).map(|o| o.what.clone())?;
        match (e.level, &e.frags) {
            (AckLevel::Delivered, _) => {
                self.remove(peer, &e.id);
                Some(Answer::Delivered(what))
            }
            (AckLevel::Unreadable, _) => {
                self.remove(peer, &e.id);
                Some(Answer::Unreadable(what))
            }
            (AckLevel::Received, _) if matches!(what, What::Hello { .. }) => {
                // a `HELLO` is done when its peer took it
                self.remove(peer, &e.id);
                Some(Answer::Delivered(what))
            }
            (AckLevel::Received, Some(f)) => {
                let ob = self.out.get_mut(&(*peer, e.id))?;
                ob.received = f.iter().copied().collect();
                if f.is_empty() {
                    // it is there and can do nothing with it yet: no use in
                    // asking as often as the way allows
                    let again = retry_delay_ms(&e.id, peer, ob.tried.max(1));
                    if let (Some(d), Some(t)) = (ob.next_due.as_mut(), ob.sent_at) {
                        *d = (*d).max(t + again);
                    }
                    ob.grown = ob.grown.max(1);
                } else {
                    ob.ignored = Tries::default();
                    ob.tried = 0;
                }
                if ob.held {
                    // it lost what it held (it started again): all of it goes
                    // out again
                    ob.held = false;
                    ob.parked = false;
                    let wait = self.peers.entry(*peer).or_default().pace.timeout();
                    ob.next_due = ob.next_due.map(|d| d.min(now + wait));
                    if let Some(o) = &ob.order
                        && let Some(l) = self.lineups.get_mut(&(*peer, o.group.clone()))
                    {
                        l.held.remove(&o.no);
                    }
                }
                if let Some(pl) = self.peers.get_mut(peer) {
                    pl.in_flight
                        .retain(|(fr, i), _| !(fr == &e.id && (f.is_empty() || f.contains(i))));
                }
                None
            }
            (AckLevel::Received, None) => {
                if let Some(pl) = self.peers.get_mut(peer) {
                    pl.in_flight.retain(|(fr, _), _| fr != &e.id);
                    pl.queue.retain(|_, q| q.frame != e.id);
                }
                let ob = self.out.get_mut(&(*peer, e.id))?;
                ob.held = true;
                ob.parked = false;
                ob.ignored = Tries::default();
                ob.grown = 0;
                ob.tried = 0;
                ob.units_left = 0;
                ob.sent_at.get_or_insert(now);
                let again = retry_delay_ms(&e.id, peer, ob.attempt.max(1));
                ob.next_due = Some(now + again.max(HELD_PROBE_MS));
                if let Some(o) = ob.order.clone() {
                    let new = self
                        .lineups
                        .get_mut(&(*peer, o.group.clone()))
                        .is_some_and(|l| l.on_way.contains_key(&o.no) && l.held.insert(o.no));
                    if new {
                        self.release(peer, &o.group);
                    }
                }
                Some(Answer::Held(what))
            }
        }
    }

    /// What the entry says of the way: how long the answer took, how many
    /// units are no longer on it, which ones they have overtaken.
    fn measure(&mut self, peer: &Npub, e: &AckEntry, fresh: bool, now: u64) {
        let Some(ob) = self.out.get(&(*peer, e.id)) else {
            if fresh
                && let Some(pl) = self.peers.get_mut(peer)
                && pl.pace.answered_twice(&e.id, now)
            {
                self.ways.twice(peer);
            }
            return;
        };
        let new = |i: &u16| match (e.level, &e.frags) {
            (AckLevel::Received, Some(f)) if f.is_empty() => true,
            (AckLevel::Received, Some(f)) => f.contains(i) && !ob.received.contains(i),
            _ => !ob.received.contains(i),
        };
        let last = (0..ob.gone.len() as u16)
            .filter(new)
            .map(|i| &ob.gone[usize::from(i)])
            .filter_map(|g| g.last().map(|t| (t, g)))
            .max_by_key(|(t, _)| *t);
        let Some(pl) = self.peers.get_mut(peer) else {
            return;
        };
        let full = pl.in_flight.len() >= pl.pace.window();
        let n = pl
            .in_flight
            .keys()
            .filter(|(f, i)| *f == e.id && new(i))
            .count();
        let Some((left, g)) = last else { return };
        if fresh {
            let after = now.saturating_sub(left);
            if g.times == 1 {
                pl.pace.sample(after, now);
                self.ways.took(peer, after);
            } else {
                let before = g.before().map(|b| now.saturating_sub(b));
                if e.level != AckLevel::Received && !ob.held {
                    pl.pace
                        .answered_once(e.id, now, g.at.iter().copied().collect());
                }
                pl.pace
                    .ambiguous(after, before, g.times, ob.attempt > 1, now);
            }
        }
        pl.pace.answered(if g.times == 1 {
            left
        } else {
            g.before().unwrap_or(0)
        });
        if full {
            pl.pace.grow(n);
        }
        // Those that left before it and are not answered wait only a little
        // longer.
        let soon = pl.pace.overtaken();
        for (_, o) in self
            .out
            .range_mut((*peer, [0u8; 16])..=(*peer, [0xffu8; 16]))
        {
            if let (Some(d), Some(t), false) = (o.next_due.as_mut(), o.sent_at, o.held)
                && !o.deferred
                && !o.fragmented
                && pl.pace.passed(t)
                && o.grown == 0
            {
                *d = (*d).min((t + soon).max(now));
            }
        }
    }

    /// Units of a frame still being handed out that later ones have
    /// overtaken go again with it.
    fn again(&mut self, peer: &Npub, now: u64) {
        let Some(pl) = self.peers.get_mut(peer) else {
            return;
        };
        let soon = pl.pace.overtaken();
        let gone: Vec<([u8; 16], u16)> = pl
            .in_flight
            .iter()
            .filter(|(_, t)| pl.pace.passed(**t) && **t + soon <= now)
            .map(|(k, _)| *k)
            .collect();
        for (f, i) in gone {
            let Some(o) = self.out.get_mut(&(*peer, f)) else {
                continue;
            };
            if !o.fragmented || o.held || o.deferred || o.received.contains(&i) {
                continue;
            }
            pl.in_flight.remove(&(f, i));
            pl.pace.lost(now);
            let times = o.gone[usize::from(i)].times;
            let q = Queued {
                frame: f,
                kind: if self.d2_only {
                    DatagramKind::D2
                } else {
                    kind_of_attempt(times + 1)
                },
            };
            if pl.queue.insert((o.rank(), i), q).is_none() {
                o.units_left += 1;
                o.next_due = None;
            }
        }
    }

    /// When the link next needs a tick.
    pub fn next_wake(&self) -> Option<u64> {
        let mut wake: Option<u64> = None;
        let mut arm = |t: u64| wake = Some(wake.map_or(t, |w| w.min(t)));
        let heads = self.silent_heads();
        for ((peer, _), o) in &self.out {
            if let Some(d) = o.next_due.filter(|_| !self.shut.contains(peer)) {
                // A silent peer's retries wait for its oldest frame's.
                arm(heads.get(peer).map_or(d, |h| d.max(*h)));
            }
        }
        // When each peer's window next lets a unit go: the same conditions
        // as `pump`, so a wake always makes progress.
        for (peer, pl) in &self.peers {
            if self.shut.contains(peer) {
                continue;
            }
            let soon = pl.pace.overtaken();
            for ((f, i), t) in &pl.in_flight {
                // (as in `again`)
                if pl.pace.passed(*t)
                    && self.out.get(&(*peer, *f)).is_some_and(|o| {
                        o.fragmented && !o.held && !o.deferred && !o.received.contains(i)
                    })
                {
                    arm(t + soon);
                }
            }
            if let Some(t) = pl.answers.due().filter(|_| pl.ctl.is_empty()) {
                arm(t);
            }
            if pl.queue.is_empty() && pl.ctl.is_empty() {
                continue;
            }
            let wait = pl.pace.timeout();
            let expiry = pl.in_flight.values().min().map(|t| t + wait);
            let t = if pl.warm {
                if !pl.ctl.is_empty() || pl.in_flight.len() < pl.pace.window() {
                    0
                } else {
                    expiry.unwrap_or(0)
                }
            } else {
                pl.last_unit_ms.map_or(0, |t| t + COLD_GAP_MS)
            };
            arm(t);
        }
        wake
    }
}

#[cfg(test)]
#[path = "link_model.rs"]
mod model;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_within_bounds_and_capped() {
        let f = [7u8; 16];
        let p = [9u8; 32];
        for a in 1..=12u32 {
            let base = FIRST_RETRY_MS << (a - 1);
            let d = retry_delay_ms(&f, &p, a);
            assert!(d >= (base * 8 / 10).min(RETRY_CAP_MS) && d <= RETRY_CAP_MS);
            assert!(d <= base * 12 / 10);
        }
        assert_eq!(kind_of_attempt(1), DatagramKind::D3);
        assert_eq!(kind_of_attempt(2), DatagramKind::D2);
        assert_eq!(kind_of_attempt(3), DatagramKind::D3);
    }

    /// Drives the link like the node does: retries due frames, then pumps.
    fn tick(l: &mut Link, t: u64, sent: &mut Vec<(u64, [u8; 16])>) {
        for (p, f) in l.due(t) {
            l.retry(&p, &f, t);
        }
        for (p, f, _) in l.take_wanted() {
            l.supply(&p, FrameType::Event, f, &[1; 100]).expect("bytes");
        }
        let mut out = Vec::new();
        l.pump(t, 100, &mut out);
        for u in out {
            sent.push((t, inim_wire::Frame::decode(&u.bytes).expect("frame").id));
        }
    }

    /// PC13, the other half (Phase 5 patch P5.5): a hundred contacts that are
    /// really away, texts for each, and the device goes to another network.
    /// Each is asked at once (one datagram, and one with another text, as
    /// always), and after an hour it is no more than if nobody had said
    /// anything.
    #[test]
    fn pc13_another_network_and_nobody_there() {
        const HOUR: u64 = 3_600_000;
        let run = |told: bool| -> Vec<u64> {
            let mut l = Link::default();
            let mut sent = Vec::new();
            for k in 0..100u8 {
                let peer = [k + 1; 32];
                l.heard(&peer, 0);
                for f in 0..3u8 {
                    l.enqueue(
                        peer,
                        FrameType::Event,
                        [k + 1, f, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
                        &[1; 100],
                        What::KpFetch,
                    )
                    .expect("a frame");
                }
            }
            // one that is away and is owed nothing
            l.heard(&[200; 32], 0);
            let step = |l: &mut Link, t: u64, sent: &mut Vec<(u64, [u8; 16])>| {
                tick(l, t, sent);
                l.next_wake().map_or(t + HOUR, |w| w.max(t + 50))
            };
            let mut t = 0;
            while t < 30 * HOUR {
                t = step(&mut l, t, &mut sent);
            }
            assert!((1..=100u8).all(|k| l.is_away(&[k; 32])));
            if told {
                l.network_changed(t);
            }
            let (from, end) = (t, t + 6 * HOUR);
            sent.clear();
            while t < end {
                t = step(&mut l, t, &mut sent);
            }
            // in the first second, minute, hour, and in the five after it
            let until = |a: u64, b: u64| {
                sent.iter()
                    .filter(|s| s.0 >= from + a && s.0 < from + b)
                    .count() as u64
            };
            vec![
                until(0, 1_000),
                until(0, 60_000),
                until(0, HOUR),
                until(HOUR, 6 * HOUR),
            ]
        };
        let (told, not) = (run(true), run(false));
        println!("PC13 a hundred away: told {told:?}, not told {not:?}");
        assert_eq!(told[0], 200, "{told:?}");
        assert!(told[1] <= 3 * 200, "{told:?}");
        assert!(told[2] <= 10 * 200, "{told:?}");
        assert!(told[3] <= not[3] * 11 / 10, "{told:?} {not:?}");
    }

    /// PC13: everybody is asked from the beginning, and nothing measured on
    /// the way of before counts (Phase 5 patch P5.5).
    #[test]
    fn pc13_another_network_from_the_beginning() {
        let run = |l: &mut Link, from: u64, to: u64| -> Vec<(u64, [u8; 16])> {
            let (mut t, mut sent) = (from, Vec::new());
            while t < to {
                tick(l, t, &mut sent);
                t = l.next_wake().map_or(to, |w| w.clamp(t + 50, to));
            }
            sent
        };
        // the answers of the one take 14 s
        let (mut l, near, t) = known_way(14_000);
        assert!(l.peers[&near].pace.timeout() > 14_000);
        // the other has been away for hours, and a text waits for it
        let far = [2; 32];
        l.heard(&far, t);
        put(&mut l, far, 31, 1, true);
        run(&mut l, t, t + 10_000_000);
        assert!(l.is_away(&far));
        // one for the first is on its way when the network is another one
        let t = t + 10_000_000;
        put(&mut l, near, 32, 1, true);
        assert_eq!(run(&mut l, t, t + 500).len(), 1);
        let t = t + 500;
        l.network_changed(t);
        let sent = run(&mut l, t, t + 12_000);
        for no in [31, 32] {
            let at: Vec<u64> = (sent.iter())
                .filter(|(_, f)| *f == frame_of(no))
                .map(|(at, _)| at - t)
                .collect();
            // now, and in a few seconds again
            assert!(at.len() >= 2 && at[0] == 0, "{no}: {at:?}");
            assert!((2_000..=9_000).contains(&at[1]), "{no}: {at:?}");
        }
    }

    /// B6: to a silent peer no retry goes ahead of an older frame's; when
    /// the peer is heard again, every waiting frame goes at once, in send
    /// order.
    #[test]
    fn retries_in_send_order_after_silence() {
        let peer = [1u8; 32];
        let (a, b) = ([0xaau8; 16], [0xbbu8; 16]);
        let mut l = Link::default();
        l.heard(&peer, 0);
        let mut sent = Vec::new();
        l.enqueue(peer, FrameType::Event, a, &[1; 100], What::KpFetch)
            .expect("a");
        tick(&mut l, 1_000, &mut sent);
        l.enqueue(peer, FrameType::Event, b, &[2; 100], What::KpFetch)
            .expect("b");
        // Silence for ten minutes.
        for t in (2_000..600_000).step_by(100) {
            tick(&mut l, t, &mut sent);
        }
        assert_eq!(sent[0], (1_000, a));
        assert_eq!(sent[1], (2_000, b));
        let retries_b: Vec<u64> = sent[2..].iter().filter(|s| s.1 == b).map(|s| s.0).collect();
        // some 45 s: then the peer is taken to be away, and only the oldest
        // goes on asking
        assert!(retries_b.len() >= 2, "{sent:?}");
        for t in &retries_b {
            let i = sent.iter().position(|s| s == &(*t, b)).expect("b");
            assert_eq!(
                sent[i - 1],
                (*t, a),
                "a retry of b without a before it: {sent:?}"
            );
        }
        // The peer answers: both go now, a first, though neither is due.
        let n = sent.len();
        l.heard(&peer, 600_000);
        tick(&mut l, 600_000, &mut sent);
        assert_eq!(&sent[n..], &[(600_000, a), (600_000, b)], "{sent:?}");
        assert!(
            !l.silent_heads().contains_key(&peer),
            "heard after the last send"
        );
        // A frame sent less than a retry interval before the peer is heard
        // is on its way: not resent (a slow round trip is not silence).
        l.remove(&peer, &a);
        l.remove(&peer, &b);
        let other = [2u8; 32];
        let c = [0xccu8; 16];
        l.enqueue(other, FrameType::Event, c, &[3; 100], What::KpFetch)
            .expect("c");
        let n = sent.len();
        tick(&mut l, 700_000, &mut sent);
        l.heard(&other, 702_000);
        tick(&mut l, 702_000, &mut sent);
        assert_eq!(&sent[n..], &[(700_000, c)], "{sent:?}");
    }

    fn place(no: u64, epoch: u64, app: bool) -> Option<Order> {
        Some(Order {
            group: vec![7],
            no,
            epoch,
            app,
            way: false,
        })
    }

    fn frame_of(no: u64) -> [u8; 16] {
        let mut f = [0u8; 16];
        f[..8].copy_from_slice(&no.to_be_bytes());
        f
    }

    fn put(l: &mut Link, peer: Npub, no: u64, epoch: u64, app: bool) {
        l.enqueue_in(
            peer,
            FrameType::Event,
            frame_of(no),
            &[1; 100],
            What::KpFetch,
            place(no, epoch, app),
        )
        .expect("enqueue");
    }

    fn word(no: u64, level: AckLevel) -> AckEntry {
        AckEntry {
            id: frame_of(no),
            level,
            frags: None,
        }
    }

    /// DL17: nothing leaves more than the window ahead of the oldest message
    /// the peer has not taken, whatever is lost; and everything gets there.
    #[test]
    fn window_over_the_oldest_not_taken() {
        let peer = [1u8; 32];
        for loss in [0u64, 10, 40] {
            let mut l = Link::default();
            l.heard(&peer, 0);
            let n = 1_000u64;
            for no in 1..=n {
                put(&mut l, peer, no, 1, true);
            }
            // a small generator of its own: what is lost does not depend on
            // the link
            let mut x = 0x9E37_79B9_7F4A_7C15u64 ^ loss;
            let mut lost = || {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x % 100 < loss
            };
            let mut taken: BTreeSet<u64> = BTreeSet::new();
            let mut tries: BTreeMap<u64, u32> = BTreeMap::new();
            let mut newest = 0u64;
            let mut t = 1_000u64;
            while !l.is_idle() {
                t = l.next_wake().map_or(t, |w| w.max(t)) + 1;
                assert!(t < 40_000_000, "loss {loss}: {} of {n}", taken.len());
                let mut sent = Vec::new();
                tick(&mut l, t, &mut sent);
                for (_, f) in sent {
                    let no = u64::from_be_bytes(f[..8].try_into().expect("8"));
                    *tries.entry(no).or_default() += 1;
                    // but for those the peer passed over too often
                    let oldest = (1..)
                        .find(|k| {
                            !taken.contains(k)
                                && tries.get(k).is_none_or(|n| *n <= IGNORED_ATTEMPTS)
                        })
                        .expect("one");
                    assert!(
                        no <= oldest + ORDER_WINDOW,
                        "loss {loss}: {no} left while {oldest} is owed"
                    );
                    if lost() {
                        continue;
                    }
                    if taken.insert(no) {
                        newest = newest.max(no);
                    }
                    if !lost() {
                        l.heard(&peer, t);
                        l.on_ack(&peer, &word(no, AckLevel::Delivered), true, t);
                    }
                }
            }
            assert_eq!(taken.len() as u64, n);
            assert_eq!(newest, n);
            assert!(l.lineups.is_empty(), "nothing left over");
        }
    }

    /// DL18: a commit does not take the peer further than
    /// [`PAST_EPOCHS`] from an application message it has not taken; the
    /// application messages of those epochs go ahead.
    #[test]
    fn commits_wait_for_old_messages() {
        let peer = [1u8; 32];
        let mut l = Link::default();
        l.heard(&peer, 0);
        put(&mut l, peer, 1, 3, true);
        // epochs 3 .. 9 end with a commit each, one message in every epoch
        let mut no = 1;
        for epoch in 3..=9u64 {
            no += 1;
            put(&mut l, peer, no, epoch, false);
            no += 1;
            put(&mut l, peer, no, epoch + 1, true);
        }
        let mut sent = Vec::new();
        for t in 0..30u64 {
            tick(&mut l, 1_000 + 10 * t, &mut sent);
            for (_, f) in sent.clone() {
                let k = u64::from_be_bytes(f[..8].try_into().expect("8"));
                if k != 1 {
                    l.on_ack(&peer, &word(k, AckLevel::Delivered), true, 1_000 + 10 * t);
                }
            }
        }
        let went: BTreeSet<u64> = sent
            .iter()
            .map(|(_, f)| u64::from_be_bytes(f[..8].try_into().expect("8")))
            .collect();
        // the commits of the epochs 3 .. 7 took the peer to epoch 8; the
        // messages behind the other two go ahead (the peer holds them)
        assert_eq!(went, (1..=15).filter(|n| ![12, 14].contains(n)).collect());
        assert_eq!(l.waiting(&peer), 2);
        l.on_ack(&peer, &word(1, AckLevel::Delivered), true, 2_000);
        assert_eq!(l.waiting(&peer), 0, "the rest goes");
        // another peer and another group are not held up
        let other = [2u8; 32];
        put(&mut l, other, 200, 9, false);
        assert_eq!(l.waiting(&other), 0);
    }

    /// DL18: what the peer holds unopened holds up no change of the group,
    /// even when the window is full behind it: the change may be what the
    /// peer lacks to read it, and each would wait for the other for ever.
    #[test]
    fn a_change_does_not_wait_for_what_is_held() {
        let peer = [1u8; 32];
        let mut l = Link::default();
        l.heard(&peer, 0);
        // 100 messages of epoch 3, of which the peer holds the first; then
        // eight changes, a message after each
        for no in 1..=100 {
            put(&mut l, peer, no, 3, true);
        }
        for k in 0..8 {
            put(&mut l, peer, 101 + 2 * k, 3 + k, false);
            put(&mut l, peer, 102 + 2 * k, 4 + k, true);
        }
        // the changes of 3 .. 7 may go, 35 + 8 messages and 3 changes wait
        assert_eq!(l.waiting(&peer), 100 - 1 - ORDER_WINDOW as usize + 8 + 3);
        let mut sent = Vec::new();
        for t in 0..60u64 {
            let from = sent.len();
            tick(&mut l, 1_000 + 10 * t, &mut sent);
            for (_, f) in sent[from..].iter().copied() {
                let k = u64::from_be_bytes(f[..8].try_into().expect("8"));
                let level = if k <= 65 {
                    AckLevel::Received
                } else {
                    AckLevel::Delivered
                };
                l.on_ack(&peer, &word(k, level), true, 1_000 + 10 * t);
            }
        }
        let went = |sent: &[(u64, [u8; 16])]| -> BTreeSet<u64> {
            sent.iter()
                .map(|(_, f)| u64::from_be_bytes(f[..8].try_into().expect("8")))
                .collect()
        };
        assert!(
            (0..8).all(|k| went(&sent).contains(&(101 + 2 * k))),
            "every change went"
        );
        assert!(!went(&sent).contains(&66), "the window holds for messages");
        // it read the first: the next goes, and is held like the others; it
        // started again and lost the second: a change waits for that one
        // once more
        l.on_ack(&peer, &word(1, AckLevel::Delivered), true, 5_000);
        assert_eq!(l.waiting(&peer), 100 - 2 - ORDER_WINDOW as usize + 8);
        l.on_ack(&peer, &word(66, AckLevel::Received), true, 5_000);
        put(&mut l, peer, 199, 11, false);
        assert_eq!(
            l.waiting(&peer),
            100 - 2 - ORDER_WINDOW as usize + 8,
            "all it has not read, it holds"
        );
        let part = AckEntry {
            id: frame_of(2),
            level: AckLevel::Received,
            frags: Some(vec![]),
        };
        l.on_ack(&peer, &part, true, 5_000);
        let before = l.waiting(&peer);
        put(&mut l, peer, 200, 11, false);
        assert_eq!(l.waiting(&peer), before + 1);

        // the word "held" itself lets a waiting change go
        let mut l = Link::default();
        l.heard(&peer, 0);
        put(&mut l, peer, 1, 3, true);
        put(&mut l, peer, 2, 9, false);
        assert_eq!(l.waiting(&peer), 1);
        l.on_ack(&peer, &word(1, AckLevel::Received), true, 1_000);
        assert_eq!(l.waiting(&peer), 0);
    }

    /// DL19: a frame the peer passes over, though it is there, holds up the
    /// ones behind it for [`IGNORED_ATTEMPTS`] attempts, not for ever; one it
    /// holds unopened keeps its place and is asked about with one unit.
    #[test]
    fn a_frame_passed_over_steps_aside() {
        let peer = [1u8; 32];
        let mut l = Link::default();
        l.heard(&peer, 0);
        let n = ORDER_WINDOW + 10;
        for no in 1..=n {
            put(&mut l, peer, no, 1, true);
        }
        assert_eq!(l.waiting(&peer) as u64, n - 1 - ORDER_WINDOW);
        let mut sent = Vec::new();
        let mut t = 1_000;
        while l.waiting(&peer) > 0 {
            t += 500;
            assert!(t < 4_000_000, "still {} waiting", l.waiting(&peer));
            let from = sent.len();
            tick(&mut l, t, &mut sent);
            for (_, f) in sent[from..].iter().copied() {
                l.heard(&peer, t + 1);
                if f != frame_of(1) {
                    let k = u64::from_be_bytes(f[..8].try_into().expect("8"));
                    l.on_ack(&peer, &word(k, AckLevel::Delivered), true, t + 1);
                }
            }
            l.heard(&peer, t + 2);
        }
        let tries = sent.iter().filter(|(_, f)| *f == frame_of(1)).count() as u32;
        // the peer answers at once, so the attempts follow each other fast;
        // the frame is given as long as at the pace a link begins with
        assert!((IGNORED_ATTEMPTS + 1..=20).contains(&tries), "{tries}");
        assert!((612_000..1_400_000).contains(&t), "{t}");
        assert!(l.out.contains_key(&(peer, frame_of(1))), "it goes on");

        // held: the window stays where it is
        let mut l = Link::default();
        l.heard(&peer, 0);
        l.enqueue_in(
            peer,
            FrameType::Event,
            frame_of(1),
            &[1; 60_000],
            What::KpFetch,
            place(1, 1, true),
        )
        .expect("long");
        for no in 2..=n {
            put(&mut l, peer, no, 1, true);
        }
        let mut sent = Vec::new();
        for t in 0..200u64 {
            tick(&mut l, 1_000 + 100 * t, &mut sent);
            for k in 2..=1 + ORDER_WINDOW {
                l.on_ack(&peer, &word(k, AckLevel::Delivered), true, 1_000 + 100 * t);
            }
            l.on_ack(&peer, &word(1, AckLevel::Received), true, 1_000 + 100 * t);
        }
        assert!(!l.is_idle(), "it may be read any moment");
        l.park(&peer, &frame_of(1));
        let n0 = sent.len();
        for t in (60_000..3_600_000).step_by(1_000) {
            let before = sent.len();
            tick(&mut l, t, &mut sent);
            if sent.len() > before {
                l.heard(&peer, t);
                l.on_ack(&peer, &word(1, AckLevel::Received), true, t);
            }
        }
        let asked = sent.len() - n0;
        assert!((4..=20).contains(&asked), "asked {asked} times in an hour");
        assert_eq!(l.waiting(&peer) as u64, n - 1 - ORDER_WINDOW);
        // it started again and lost what it held: all of it goes out again
        let part = AckEntry {
            id: frame_of(1),
            level: AckLevel::Received,
            frags: Some(vec![0]),
        };
        assert_eq!(l.on_ack(&peer, &part, true, 3_600_000), None);
        let n1 = sent.len();
        for t in (3_600_000..3_700_000).step_by(100) {
            tick(&mut l, t, &mut sent);
        }
        assert!(sent.len() - n1 > 1);
        l.on_ack(&peer, &word(1, AckLevel::Unreadable), true, 3_700_000);
        assert_eq!(l.waiting(&peer), 0, "done, whatever became of it");
    }

    /// OB22: a peer that is away: the oldest frame asks, with one unit, and
    /// one unit of another goes with it, each in its turn; the pause grows to
    /// ten minutes, after a day to an hour; a new frame makes it ask, not
    /// more often than every half minute. A peer that is there and has
    /// nothing to say to the first frame is found out all the same. When it
    /// is heard everything goes, in order.
    #[test]
    fn a_peer_that_is_away() {
        let peer = [1u8; 32];
        let mut l = Link::default();
        l.heard(&peer, 0);
        let long = vec![7; 40_000];
        for no in 1..=5u64 {
            l.enqueue(peer, FrameType::Event, frame_of(no), &long, What::KpFetch)
                .expect("long");
        }
        let units = |sent: &[(u64, [u8; 16])]| sent.len();
        let run = |l: &mut Link, from: u64, to: u64, step: u64| {
            let mut sent = Vec::new();
            for t in (from..to).step_by(step as usize) {
                tick(l, t, &mut sent);
            }
            sent
        };
        let first = run(&mut l, 1_000, 200_000, 50);
        assert!(l.is_away(&peer));
        assert!(units(&first) > 5 * 9, "each went out whole before");
        // an hour of it
        let hour = run(&mut l, 3_600_000, 7_200_000, 100);
        assert!((10..=16).contains(&units(&hour)), "{hour:?}");
        for pair in hour.chunks(2) {
            assert_eq!(pair[0].1, frame_of(1), "the oldest first: {hour:?}");
            assert_ne!(pair[1].1, frame_of(1));
        }
        let along: BTreeSet<[u8; 16]> = hour.iter().map(|(_, f)| *f).collect();
        assert_eq!(along.len(), 5, "each has its turn");
        // after a day
        let day = 86_400_000;
        let later = run(&mut l, 3 * day, 4 * day, 10_000);
        assert!((40..=70).contains(&units(&later)), "{}", units(&later));
        // something new
        let t = 4 * day + 1_000_000;
        let quiet = run(&mut l, 4 * day, t, 10_000);
        let asked = quiet.last().map_or(0, |(t, _)| *t);
        assert!(t - asked > AWAY_PROBE_MS, "between two questions");
        for no in 6..=30u64 {
            l.enqueue(
                peer,
                FrameType::Event,
                frame_of(no),
                &[1; 50],
                What::KpFetch,
            )
            .expect("new");
        }
        let soon = run(&mut l, t, t + AWAY_PROBE_MS - 1_000, 100);
        assert_eq!(units(&soon), 2, "asked at once, and once: {soon:?}");
        // it is there, and says nothing to the first frame
        let mut sent = Vec::new();
        let mut heard = None;
        for k in 0..200_000u64 {
            let now = t + AWAY_PROBE_MS + k * 1_000;
            let from = sent.len();
            tick(&mut l, now, &mut sent);
            if sent[from..].iter().any(|(_, f)| *f == frame_of(4)) {
                l.heard(&peer, now);
                l.on_ack(&peer, &word(4, AckLevel::Delivered), true, now);
                heard = Some((now, sent.len()));
                break;
            }
        }
        let (now, from) = heard.expect("the fourth had its turn");
        assert!(!l.is_away(&peer));
        for k in 1..=6_000u64 {
            let at = now + k * 10;
            let n = sent.len();
            tick(&mut l, at, &mut sent);
            // the network takes them
            for (_, f) in sent[n..].iter().copied().collect::<BTreeSet<_>>() {
                l.heard(&peer, at);
                let no = u64::from_be_bytes(f[..8].try_into().expect("8"));
                if no > 5 {
                    l.on_ack(&peer, &word(no, AckLevel::Delivered), true, at);
                }
            }
        }
        let order: Vec<u64> = sent[from..]
            .iter()
            .map(|(_, f)| u64::from_be_bytes(f[..8].try_into().expect("8")))
            .collect();
        let mut firsts: Vec<u64> = Vec::new();
        for no in &order {
            if !firsts.contains(no) {
                firsts.push(*no);
            }
        }
        assert_eq!(
            firsts.get(..4),
            Some(&[1, 2, 3, 5][..]),
            "in the order they were sent: {firsts:?}"
        );
    }

    /// What is withdrawn while its peer is away makes the next frame ask, at
    /// its time, not once for each.
    #[test]
    fn withdrawn_while_the_peer_is_away() {
        let peer = [1u8; 32];
        let mut l = Link::default();
        l.heard(&peer, 0);
        for no in 1..=40u64 {
            l.enqueue(
                peer,
                FrameType::Event,
                frame_of(no),
                &[1; 50],
                What::KpFetch,
            )
            .expect("frame");
        }
        let mut sent = Vec::new();
        // (two hours: the first of them it is asked once a minute)
        for t in (1_000..7_200_000).step_by(100) {
            tick(&mut l, t, &mut sent);
        }
        assert!(l.is_away(&peer));
        sent.clear();
        for no in 1..=30u64 {
            l.remove(&peer, &frame_of(no));
        }
        for t in (7_200_000..7_200_000 + 10 * AWAY_PROBE_MS).step_by(100) {
            tick(&mut l, t, &mut sent);
        }
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_eq!(sent[0].1, frame_of(31));
        l.heard(&peer, 7_600_000);
        let n = sent.len();
        for t in (7_600_000..7_610_000).step_by(100) {
            tick(&mut l, t, &mut sent);
        }
        let all: BTreeSet<[u8; 16]> = sent[n..].iter().map(|(_, f)| *f).collect();
        assert_eq!(all.len(), 10);
    }

    /// A link that knows its peer's round trip: `rtt`, twenty answers.
    fn known_way(rtt: u64) -> (Link, Npub, u64) {
        let peer = [1u8; 32];
        let mut l = Link::default();
        l.heard(&peer, 0);
        let mut t = 1_000;
        for no in 1..=20 {
            put(&mut l, peer, no, 1, true);
            let mut sent = Vec::new();
            tick(&mut l, t, &mut sent);
            assert_eq!(sent.len(), 1);
            t += rtt;
            l.heard(&peer, t);
            l.on_ack(&peer, &word(no, AckLevel::Delivered), true, t);
        }
        (l, peer, t)
    }

    /// PC1: a message that says how to reach this device goes to a peer that
    /// is away at once, before all that waits, and is what it is asked with
    /// from then on.
    #[test]
    fn pc1_what_the_way_needs() {
        let (mut l, peer, t) = known_way(1_000);
        for no in 21..=40 {
            put(&mut l, peer, no, 1, true);
        }
        let mut sent = Vec::new();
        for at in (t..t + 1_800_000).step_by(100) {
            tick(&mut l, at, &mut sent);
        }
        assert!(l.is_away(&peer));
        let order = place(41, 1, true).map(|o| Order { way: true, ..o });
        let t = t + 1_800_000;
        l.enqueue_in(
            peer,
            FrameType::Event,
            frame_of(41),
            &[1; 100],
            What::KpFetch,
            order,
        )
        .expect("enqueue");
        let mut sent = Vec::new();
        for at in (t..t + 1_800_000).step_by(100) {
            tick(&mut l, at, &mut sent);
        }
        assert_eq!(sent[0], (t, frame_of(41)), "{sent:?}");
        let mut asked: BTreeMap<u64, Vec<[u8; 16]>> = BTreeMap::new();
        for (at, f) in sent {
            asked.entry(at).or_default().push(f);
        }
        assert!(asked.len() >= 3, "{asked:?}");
        for (at, fs) in asked {
            assert!(fs.contains(&frame_of(41)), "{at}: {fs:?}");
        }
    }

    /// PC12: many that are away together are asked no more often than one in
    /// [`AWAY_SHARE_MS`], one alone about once a minute for an hour.
    #[test]
    fn pc12_the_absent_share() {
        for (peers, most) in [(1u8, 75), (10, 750), (100, 1_100)] {
            let mut l = Link::default();
            let mut n = 0;
            for p in 1..=peers {
                l.heard(&[p; 32], 0);
                put(&mut l, [p; 32], 1, 1, true);
            }
            for t in (0..3_600_000).step_by(100) {
                let mut sent = Vec::new();
                tick(&mut l, t, &mut sent);
                n += if t >= 180_000 { sent.len() } else { 0 };
            }
            assert!((most / 2..=most).contains(&n), "{peers}: {n}");
        }
    }

    /// PC12: something new for a peer that is away asks at once, or
    /// [`AWAY_NEW_MS`] after the last question; the more are away, the later,
    /// up to [`AWAY_PROBE_MS`].
    #[test]
    fn pc12_something_new() {
        for (peers, gap) in [(1u8, 8_000), (20, 20_000), (100, 30_000)] {
            let mut l = Link::default();
            for p in 1..=peers {
                l.heard(&[p; 32], 0);
                put(&mut l, [p; 32], u64::from(p), 1, true);
            }
            // when the first of them is asked next, from `t` on
            let next = |l: &mut Link, t: u64| {
                (t..).step_by(100).find(|t| {
                    let mut sent = Vec::new();
                    tick(l, *t, &mut sent);
                    sent.iter().any(|(_, f)| *f == frame_of(1))
                })
            };
            let mut asked = 0;
            while asked < 1_200_000 {
                asked = next(&mut l, asked + 100).expect("asked");
            }
            assert!(l.is_away(&[1; 32]));
            for (no, after, wait) in [(31, 3_000, gap), (32, 35_000, 35_000)] {
                for t in (asked + 100..asked + after).step_by(100) {
                    tick(&mut l, t, &mut Vec::new());
                }
                put(&mut l, [1; 32], no, 1, true);
                let t = next(&mut l, asked + after).expect("asked");
                assert_eq!(t - asked, wait, "{peers}: {no}");
                asked = t;
            }
        }
    }

    /// PC1: what left before an absence says nothing of the way: two answers
    /// to the question that found the peer back are those to it, not to the
    /// first unit an hour earlier.
    #[test]
    fn pc1_units_of_before_an_absence() {
        let (mut l, peer, t) = known_way(1_000);
        put(&mut l, peer, 21, 1, true);
        let mut sent = Vec::new();
        for at in (t..t + 3_600_000).step_by(100) {
            tick(&mut l, at, &mut sent);
        }
        assert!(l.is_away(&peer));
        let n = sent.len();
        let mut at = t + 3_600_000;
        while sent.len() == n {
            tick(&mut l, at, &mut sent);
            at += 100;
        }
        let back = at + 1_000;
        for _ in 0..2 {
            l.heard(&peer, back);
            l.on_ack(&peer, &word(21, AckLevel::Delivered), true, back);
        }
        let wait = l.peers[&peer].pace.timeout();
        assert!((1_000..=3_000).contains(&wait), "{wait}");
    }

    /// PC1 (row HD2 of F-14): the way is gone for 2 to 70 s and comes back a
    /// little shorter; the peer says so itself (a `HELLO`) or not; how long
    /// it is was known before or not. What waited is answered, some of it
    /// twice: the wait for an answer then is as short as before, not as long
    /// as the absence.
    #[test]
    fn pc1_the_wait_after_an_absence() {
        let mut n = 0;
        for gone in (2_000..70_000).step_by(1_300) {
            for hello in [None, Some(20), Some(400)] {
                for (known, most) in [(true, 1_500), (false, 6_000)] {
                    let (mut l, peer, t) = known_way(140);
                    if !known {
                        l.peers.entry(peer).or_default().pace = Pace::default();
                    }
                    let (away, wait) = after_an_absence(&mut l, peer, t, gone, hello);
                    assert!(wait <= most, "{gone} {hello:?} {known}: {wait}");
                    if away && hello.is_some() {
                        n += 1;
                        assert!(wait <= 3_000, "{gone} {hello:?} {known}: {wait}");
                    }
                }
            }
        }
        assert!(n > 50, "{n}");
    }

    /// Ten frames wait while the way is gone for `gone` ms; whether the peer
    /// was taken to be away when it said `hello`, and the wait for an answer
    /// a minute after all of them were answered, 90 ms after they left.
    fn after_an_absence(
        l: &mut Link,
        peer: Npub,
        t: u64,
        gone: u64,
        hello: Option<u64>,
    ) -> (bool, u64) {
        for no in 21..=30 {
            put(l, peer, no, 1, true);
        }
        let (back, mut away) = (t + gone, false);
        let mut sent = Vec::new();
        let mut answers: Vec<(u64, [u8; 16])> = Vec::new();
        for at in (t..back + 70_000).step_by(10) {
            if hello.is_some_and(|h| at == back + h) {
                away = l.is_away(&peer);
                l.heard(&peer, at);
            }
            for (_, id) in answers.extract_if(.., |(due, _)| *due <= at) {
                l.heard(&peer, at);
                let (level, frags) = (AckLevel::Delivered, None);
                l.on_ack(&peer, &AckEntry { id, level, frags }, true, at);
            }
            let from = sent.len();
            tick(l, at, &mut sent);
            let left = sent[from..].iter().filter(|(at, _)| *at >= back);
            answers.extend(left.map(|(at, f)| (at + 90, *f)));
        }
        assert!(l.out.is_empty(), "{gone}: all there");
        (away, l.peers[&peer].pace.timeout())
    }

    /// PC1: a unit that later ones have overtaken goes again as soon as its
    /// own answer is due, the others wait their time.
    #[test]
    fn pc1_overtaken() {
        let (mut l, peer, t) = known_way(4_000);
        for no in 21..=30 {
            put(&mut l, peer, no, 1, true);
        }
        let mut sent = Vec::new();
        tick(&mut l, t, &mut sent);
        assert_eq!(sent.len(), 10);
        // 21 and 30 are lost; the answers to the others come one by one
        for no in 22..=29 {
            l.heard(&peer, t + 4_000 + no);
            l.on_ack(&peer, &word(no, AckLevel::Delivered), true, t + 4_000 + no);
        }
        let mut again = BTreeMap::new();
        for at in (t + 4_050..t + 12_000).step_by(50) {
            let mut sent = Vec::new();
            tick(&mut l, at, &mut sent);
            for (_, f) in sent {
                again.entry(f).or_insert(at - t);
            }
        }
        // (they left at the same moment, so none has overtaken another)
        let first = again[&frame_of(21)];
        assert!((5_000..=6_300).contains(&first), "{first}");

        // the same with 21 a little older than the others
        let (mut l, peer, t) = known_way(4_000);
        put(&mut l, peer, 21, 1, true);
        tick(&mut l, t, &mut Vec::new());
        for no in 22..=30 {
            put(&mut l, peer, no, 1, true);
        }
        tick(&mut l, t + 100, &mut Vec::new());
        l.heard(&peer, t + 4_100);
        l.on_ack(&peer, &word(22, AckLevel::Delivered), true, t + 4_100);
        let mut again = BTreeMap::new();
        for at in (t + 4_100..t + 12_000).step_by(50) {
            let mut sent = Vec::new();
            tick(&mut l, at, &mut sent);
            for (_, f) in sent {
                again.entry(f).or_insert(at - t);
            }
        }
        let (first, next) = (again[&frame_of(21)], again[&frame_of(23)]);
        assert!((4_500..=4_600).contains(&first), "{first}");
        assert!((5_100..=6_400).contains(&next), "{next}");
    }

    /// PC1: fragments that later ones have overtaken go again before the
    /// others are through, and only they.
    #[test]
    fn pc1_overtaken_fragments() {
        let (mut l, peer, t) = known_way(4_000);
        l.enqueue(
            peer,
            FrameType::Event,
            frame_of(99),
            &[1; 60_000],
            What::KpFetch,
        )
        .expect("enqueue");
        let of = |units: &[Unit]| -> Vec<u16> {
            units
                .iter()
                .map(|u| inim_wire::Frame::decode(&u.bytes).expect("frame"))
                .map(|f| f.frag.expect("a fragment").0)
                .collect()
        };
        let mut units = Vec::new();
        l.pump(t, 1, &mut units);
        l.pump(t + 50, usize::MAX, &mut units);
        assert_eq!(of(&units), (0..10).collect::<Vec<_>>());
        // 0 is lost, 1 … 9 are there
        l.heard(&peer, t + 4_050);
        let part = AckEntry {
            id: frame_of(99),
            level: AckLevel::Received,
            frags: Some((1..10).collect()),
        };
        l.on_ack(&peer, &part, true, t + 4_050);
        let mut units = Vec::new();
        l.pump(t + 4_400, usize::MAX, &mut units);
        assert!(units.is_empty());
        assert!(l.next_wake().is_some_and(|w| w <= t + 4_600));
        l.pump(t + 4_600, usize::MAX, &mut units);
        assert_eq!(of(&units), [0]);
    }

    /// PC1: a peer that was there just now and falls silent is asked every
    /// quarter of a minute for two minutes and a half (a tunnel that broke is
    /// replaced within one), then once a minute for an hour, then ever more
    /// seldom.
    #[test]
    fn pc1_a_way_that_broke() {
        let (mut l, peer, t) = known_way(1_000);
        put(&mut l, peer, 21, 1, true);
        let mut sent = Vec::new();
        for at in (t..t + 3 * 3_600_000).step_by(100) {
            tick(&mut l, at, &mut sent);
        }
        let at: Vec<u64> = sent.iter().map(|(a, _)| a - t).collect();
        let gaps: Vec<u64> = at.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(l.is_away(&peer));
        assert!(at[3] < 10_000, "{at:?}");
        for (a, g) in at.iter().zip(&gaps) {
            if *a < 140_000 {
                assert!(*g <= 19_000, "{gaps:?}");
            } else if *a < 3_600_000 {
                assert!(*g <= 60_000, "{gaps:?}");
            }
        }
        assert!(gaps.last().is_some_and(|g| *g >= 480_000), "{gaps:?}");
        assert!((70..=110).contains(&at.len()), "{at:?}");
    }
}

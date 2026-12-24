//! Frame layer of the node (p3-binding §3, §4, §6): outbound frames per peer
//! with retry, backoff and datagram kinds, per-peer pacing and window,
//! selective retransmit of fragments, retries to a silent peer in send
//! order, and a group's messages never further ahead of the oldest one the
//! peer has not taken than MLS can read them (Phase 5 patch 1). No engine
//! and no I/O: the node feeds it frames and ACKs and takes the datagrams it
//! emits.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use inim_wire::{AckEntry, AckLevel, FrameType, split};
use sha2::{Digest, Sha256};

use crate::{
    COLD_GAP_MS, DatagramKind, FIRST_RETRY_MS, HELD_PROBE_MS, IGNORED_ATTEMPTS,
    INFLIGHT_TIMEOUT_MS, Npub, ORDER_WINDOW, PAST_EPOCHS, RETRY_CAP_MS, WINDOW,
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

/// Outbound frames, all or one peer's.
type Frames<'a> = Box<dyn Iterator<Item = (&'a (Npub, [u8; 16]), &'a Outbound)> + 'a>;

/// One frame to one peer.
#[derive(Debug)]
pub(crate) struct Outbound {
    pub what: What,
    /// Encoded datagrams; index = fragment index (one entry if unfragmented).
    units: Vec<Vec<u8>>,
    fragmented: bool,
    /// Fragments the peer reported RECEIVED (its latest report).
    received: BTreeSet<u16>,
    /// Attempts started (1 = the first send).
    pub attempt: u32,
    /// Units of the current attempt not yet handed out.
    units_left: usize,
    /// When the next attempt is due; `None` while the current one is still
    /// being paced out (the timer starts with its last unit).
    pub next_due: Option<u64>,
    /// Send order among this link's frames (assigned at enqueue).
    seq: u64,
    /// When the current attempt's last unit left.
    sent_at: Option<u64>,
    /// Its units go first in the peer's queue (a `HELLO`, patch D3).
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
    ignored: u32,
}

impl Outbound {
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
    /// (frame id, fragment index) → when it left.
    in_flight: BTreeMap<([u8; 16], u16), u64>,
    last_unit_ms: Option<u64>,
    /// Units by their frame's place ([`Outbound::rank`]) and index: a retry
    /// of an older frame goes ahead of a newer frame's first attempt.
    queue: BTreeMap<((bool, u64), u16), Queued>,
    /// When a datagram from this peer last arrived.
    heard_ms: Option<u64>,
}

/// A unit handed out by [`Link::pump`].
#[derive(Debug)]
pub(crate) struct Unit {
    pub peer: Npub,
    pub kind: DatagramKind,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Default)]
pub(crate) struct Link {
    out: BTreeMap<(Npub, [u8; 16]), Outbound>,
    peers: BTreeMap<Npub, PeerLink>,
    /// The messages of each group on their way to each peer.
    lineups: BTreeMap<(Npub, Vec<u8>), Lineup>,
    next_seq: u64,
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
    let mut h = Sha256::new();
    h.update(b"INIM/retry-jitter/v1");
    h.update(frame);
    h.update(peer);
    h.update(attempt.to_be_bytes());
    let r = u64::from(h.finalize()[0]); // 0..=255
    // factor in [0.8, 1.2]: 800 + r·400/255 per mille
    let per_mille = 800 + r * 400 / 255;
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
        self.out
            .iter()
            .all(|((p, _), o)| self.waits_for_others(p, o))
            && self
                .peers
                .values()
                .all(|p| p.queue.is_empty() && p.ctl.is_empty())
    }

    /// Whether `o` cannot get further before something that is not mine to
    /// send reaches `peer`.
    fn waits_for_others(&self, peer: &Npub, o: &Outbound) -> bool {
        o.parked
            || o.attempt == 0
                && o.order.as_ref().is_some_and(|x| {
                    self.lineups
                        .get(&(*peer, x.group.clone()))
                        .and_then(|l| l.on_way.values().next())
                        .and_then(|(f, _, _)| self.out.get(&(*peer, *f)))
                        .is_some_and(|first| first.parked)
                })
    }

    /// Whether the link has frames that are not done.
    pub fn has_frames(&self) -> bool {
        !self.out.is_empty()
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

    /// The peer's session is new (its `HELLO` reset it here, or our lane
    /// opened again, patch D3): it is cold again (one unit per
    /// [`COLD_GAP_MS`] until it is heard), nothing is in flight, and every
    /// frame to it but a `HELLO` starts its retries anew (what it sent
    /// before went into the old session).
    pub fn fresh_session(&mut self, peer: &Npub) {
        let pl = self.peers.entry(*peer).or_default();
        pl.warm = false;
        pl.in_flight.clear();
        for (_, o) in self
            .out
            .range_mut((*peer, [0u8; 16])..=(*peer, [0xffu8; 16]))
        {
            if !matches!(o.what, What::Hello { .. }) {
                o.attempt = 0;
                o.ignored = 0;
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
            .filter(|(_, o)| o.first)
            .map(|((_, f), _)| *f)
            .collect();
        for f in old {
            self.remove(&peer, &f);
        }
        let units = split(t, frame, body)?
            .iter()
            .map(|f| f.encode())
            .collect::<Result<Vec<_>, _>>()?;
        let fragmented = units.len() > 1;
        self.out.insert(
            (peer, frame),
            Outbound {
                what,
                units,
                fragmented,
                received: BTreeSet::new(),
                attempt: 0,
                units_left: 0,
                next_due: None,
                seq: 0,
                sent_at: None,
                first: true,
                order: None,
                held: false,
                parked: false,
                ignored: 0,
            },
        );
        self.start_attempt(&peer, &frame);
        Ok(())
    }

    pub fn outbound(&self) -> impl Iterator<Item = (&(Npub, [u8; 16]), &Outbound)> {
        self.out.iter()
    }

    /// A datagram from `peer` arrived: the peer is warm and not silent. If
    /// it was silent, every frame to it whose last attempt left at least
    /// [`FIRST_RETRY_MS`] ago is due now, so the next tick resends them all
    /// at once in send order (frames sent more recently may still be on
    /// their way and keep their timers).
    pub fn heard(&mut self, peer: &Npub, now: u64) {
        let was_silent = self.silent_heads_of(Some(peer)).contains_key(peer);
        let pl = self.peers.entry(*peer).or_default();
        pl.warm = true;
        pl.heard_ms = Some(pl.heard_ms.map_or(now, |h| h.max(now)));
        if was_silent {
            for (_, o) in self
                .out
                .range_mut((*peer, [0u8; 16])..=(*peer, [0xffu8; 16]))
            {
                let old = o
                    .sent_at
                    .is_some_and(|t| t.saturating_add(FIRST_RETRY_MS) <= now);
                if let Some(d) = o.next_due.as_mut()
                    && old
                {
                    *d = (*d).min(now);
                }
            }
        }
    }

    /// Every frame to `peer` waiting for a retry is due now (patch D3: the
    /// peer's `HELLO` reset its sessions, so what left before it is lost).
    /// A frame whose attempt is still being paced out goes with it anyway.
    pub fn due_now(&mut self, peer: &Npub, now: u64) {
        for (_, o) in self
            .out
            .range_mut((*peer, [0u8; 16])..=(*peer, [0xffu8; 16]))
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
    fn silent_heads(&self) -> BTreeMap<Npub, u64> {
        self.silent_heads_of(None)
    }

    /// [`Self::silent_heads`] for one peer, or for all (`None`).
    fn silent_heads_of(&self, only: Option<&Npub>) -> BTreeMap<Npub, u64> {
        let frames: Frames<'_> = match only {
            Some(p) => Box::new(self.out.range((*p, [0u8; 16])..=(*p, [0xffu8; 16]))),
            None => Box::new(self.out.iter()),
        };
        let mut heads: BTreeMap<Npub, ((bool, u64), u64, u64)> = BTreeMap::new();
        for ((peer, _), o) in frames {
            let (Some(due), Some(sent), false) = (o.next_due, o.sent_at, o.held) else {
                continue;
            };
            let e = heads.entry(*peer).or_insert((o.rank(), due, sent));
            if o.rank() < e.0 {
                *e = (o.rank(), due, sent);
            }
        }
        heads
            .into_iter()
            .filter(|(peer, (_, _, sent))| {
                self.peers
                    .get(peer)
                    .and_then(|p| p.heard_ms)
                    .is_none_or(|h| h < *sent)
            })
            .map(|(peer, (_, due, _))| (peer, due))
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
        if self.out.contains_key(&(peer, frame)) {
            return Ok(());
        }
        let frames = split(t, frame, body)?;
        let fragmented = frames.len() > 1;
        let units = frames
            .iter()
            .map(|f| f.encode())
            .collect::<Result<Vec<_>, _>>()?;
        let seq = self.next_seq;
        self.next_seq += 1;
        self.out.insert(
            (peer, frame),
            Outbound {
                what,
                units,
                fragmented,
                received: BTreeSet::new(),
                attempt: 0,
                units_left: 0,
                next_due: None,
                seq,
                sent_at: None,
                first: false,
                order: order.clone(),
                held: false,
                parked: false,
                ignored: 0,
            },
        );
        if let Some(o) = order {
            let l = self.lineups.entry((peer, o.group)).or_default();
            l.on_way.insert(o.no, (frame, o.epoch, o.app));
            if !l.may_leave(o.no, o.epoch, o.app) {
                if o.app {
                    l.waiting.insert(o.no);
                } else {
                    l.changes.insert(o.no);
                }
                return Ok(());
            }
        }
        self.start_attempt(&peer, &frame);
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
            self.start_attempt(peer, &frame);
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
            .filter(|((p, _), o)| !self.waits_for_others(p, o))
            .map(|((p, f), o)| {
                format!(
                    "{} to {}: {}, place {:?}, attempt {}, held {}, ignored {}; ",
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
                    o.ignored
                )
            })
            .collect()
    }

    pub fn has_frame(&self, peer: &Npub, frame: &[u8; 16]) -> bool {
        self.out.contains_key(&(*peer, *frame))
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
        let rank = ob.rank();
        ob.attempt += 1;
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
        ob.units_left = send.len();
        ob.next_due = None;
        let pl = self.peers.entry(*peer).or_default();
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
    }

    /// Hands out every unit the windows allow, at most `limit`.
    pub fn pump(&mut self, now: u64, limit: usize, out: &mut Vec<Unit>) {
        let mut handed = 0;
        let peers: Vec<Npub> = self.peers.keys().copied().collect();
        for peer in peers {
            loop {
                if handed >= limit {
                    return;
                }
                let Some(pl) = self.peers.get_mut(&peer) else {
                    break;
                };
                pl.in_flight
                    .retain(|_, at| now.saturating_sub(*at) < INFLIGHT_TIMEOUT_MS);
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
                    out.push(Unit { peer, kind, bytes });
                    handed += 1;
                    continue;
                }
                let Some(((rank, index), q)) =
                    pl.queue.first_key_value().map(|(k, q)| (*k, q.clone()))
                else {
                    break;
                };
                let may = if pl.warm {
                    pl.in_flight.len() < WINDOW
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
                ob.units_left = ob.units_left.saturating_sub(1);
                if ob.units_left == 0 {
                    ob.next_due = Some(now + retry_delay_ms(&q.frame, &peer, ob.attempt));
                    ob.sent_at = Some(now);
                }
                out.push(Unit {
                    peer,
                    kind: q.kind,
                    bytes,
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
            .filter(|(_, o)| o.next_due.is_some_and(|d| d <= now))
            .map(|((p, f), o)| (*p, o.rank(), *f))
            .collect();
        due.sort();
        let heads = self.silent_heads();
        due.retain(|(p, _, _)| heads.get(p).is_none_or(|d| *d <= now));
        due.into_iter().map(|(p, _, f)| (p, f)).collect()
    }

    pub fn retry(&mut self, peer: &Npub, frame: &[u8; 16]) {
        let heard = self.peers.get(peer).and_then(|p| p.heard_ms);
        let mut passed_over = None;
        if let Some(ob) = self.out.get_mut(&(*peer, *frame)) {
            // The peer is there and says nothing of this frame, time after
            // time: the ones behind it wait no longer (it goes on being
            // retried).
            if !ob.held && heard.zip(ob.sent_at).is_some_and(|(h, s)| h > s) {
                ob.ignored += 1;
                if ob.ignored == IGNORED_ATTEMPTS {
                    passed_over = ob.order.clone();
                }
            } else {
                ob.ignored = 0;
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

    pub fn remove(&mut self, peer: &Npub, frame: &[u8; 16]) -> Option<Outbound> {
        if let Some(pl) = self.peers.get_mut(peer) {
            pl.in_flight.retain(|(f, _), _| f != frame);
            pl.queue.retain(|_, q| &q.frame != frame);
        }
        let ob = self.out.remove(&(*peer, *frame))?;
        if let Some(o) = &ob.order {
            self.step_aside(peer, o);
        }
        Some(ob)
    }

    /// One ACK entry from `peer` at `now`: what it says of a frame of this
    /// link; `None` when nothing is to be done (a fragment's `RECEIVED`, a
    /// frame that is not outbound any more).
    pub fn on_ack(&mut self, peer: &Npub, e: &AckEntry, now: u64) -> Option<Answer> {
        self.peers.entry(*peer).or_default().warm = true;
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
                ob.ignored = 0;
                if ob.held {
                    // it lost what it held (it started again): all of it goes
                    // out again
                    ob.held = false;
                    ob.parked = false;
                    ob.next_due = ob.next_due.map(|d| d.min(now + FIRST_RETRY_MS));
                    if let Some(o) = &ob.order
                        && let Some(l) = self.lineups.get_mut(&(*peer, o.group.clone()))
                    {
                        l.held.remove(&o.no);
                    }
                }
                if let Some(pl) = self.peers.get_mut(peer) {
                    pl.in_flight
                        .retain(|(fr, i), _| !(fr == &e.id && f.contains(i)));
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
                ob.ignored = 0;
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

    /// When the link next needs a tick.
    pub fn next_wake(&self) -> Option<u64> {
        let mut wake: Option<u64> = None;
        let mut arm = |t: u64| wake = Some(wake.map_or(t, |w| w.min(t)));
        let heads = self.silent_heads();
        for ((peer, _), o) in &self.out {
            if let Some(d) = o.next_due {
                // A silent peer's retries wait for its oldest frame's.
                arm(heads.get(peer).map_or(d, |h| d.max(*h)));
            }
        }
        // When each peer's window next lets a unit go: the same conditions
        // as `pump`, so a wake always makes progress.
        for pl in self.peers.values() {
            if pl.queue.is_empty() && pl.ctl.is_empty() {
                continue;
            }
            let expiry = pl.in_flight.values().min().map(|t| t + INFLIGHT_TIMEOUT_MS);
            let t = if pl.warm {
                if !pl.ctl.is_empty() || pl.in_flight.len() < WINDOW {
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
            l.retry(&p, &f);
        }
        let mut out = Vec::new();
        l.pump(t, 100, &mut out);
        for u in out {
            sent.push((t, inim_wire::Frame::decode(&u.bytes).expect("frame").id));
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
        assert!(retries_b.len() >= 3, "{sent:?}");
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
                        l.on_ack(&peer, &word(no, AckLevel::Delivered), t);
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
                    l.on_ack(&peer, &word(k, AckLevel::Delivered), 1_000 + 10 * t);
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
        l.on_ack(&peer, &word(1, AckLevel::Delivered), 2_000);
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
                l.on_ack(&peer, &word(k, level), 1_000 + 10 * t);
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
        l.on_ack(&peer, &word(1, AckLevel::Delivered), 5_000);
        assert_eq!(l.waiting(&peer), 100 - 2 - ORDER_WINDOW as usize + 8);
        l.on_ack(&peer, &word(66, AckLevel::Received), 5_000);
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
        l.on_ack(&peer, &part, 5_000);
        let before = l.waiting(&peer);
        put(&mut l, peer, 200, 11, false);
        assert_eq!(l.waiting(&peer), before + 1);

        // the word "held" itself lets a waiting change go
        let mut l = Link::default();
        l.heard(&peer, 0);
        put(&mut l, peer, 1, 3, true);
        put(&mut l, peer, 2, 9, false);
        assert_eq!(l.waiting(&peer), 1);
        l.on_ack(&peer, &word(1, AckLevel::Received), 1_000);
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
                    l.on_ack(&peer, &word(k, AckLevel::Delivered), t + 1);
                }
            }
            l.heard(&peer, t + 2);
        }
        let tries = sent.iter().filter(|(_, f)| *f == frame_of(1)).count();
        assert_eq!(tries as u32, IGNORED_ATTEMPTS + 1);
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
                l.on_ack(&peer, &word(k, AckLevel::Delivered), 1_000 + 100 * t);
            }
            l.on_ack(&peer, &word(1, AckLevel::Received), 1_000 + 100 * t);
        }
        assert!(!l.is_idle(), "it may be read any moment");
        l.park(&peer, &frame_of(1));
        let n0 = sent.len();
        for t in (60_000..3_600_000).step_by(1_000) {
            let before = sent.len();
            tick(&mut l, t, &mut sent);
            if sent.len() > before {
                l.heard(&peer, t);
                l.on_ack(&peer, &word(1, AckLevel::Received), t);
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
        assert_eq!(l.on_ack(&peer, &part, 3_600_000), None);
        let n1 = sent.len();
        for t in (3_600_000..3_700_000).step_by(100) {
            tick(&mut l, t, &mut sent);
        }
        assert!(sent.len() - n1 > 1);
        l.on_ack(&peer, &word(1, AckLevel::Unreadable), 3_700_000);
        assert_eq!(l.waiting(&peer), 0, "done, whatever became of it");
    }
}

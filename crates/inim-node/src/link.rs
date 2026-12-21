//! Frame layer of the node (p3-binding §3, §4, §6): outbound frames per peer
//! with retry, backoff and datagram kinds, per-peer pacing and window,
//! selective retransmit of fragments, retries to a silent peer in send
//! order. No engine and no I/O: the node feeds it frames and ACKs and takes
//! the datagrams it emits.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use inim_wire::{AckEntry, AckLevel, FrameType, split};
use sha2::{Digest, Sha256};

use crate::{
    COLD_GAP_MS, DatagramKind, FIRST_RETRY_MS, INFLIGHT_TIMEOUT_MS, Npub, RETRY_CAP_MS, WINDOW,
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
    index: u16,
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
    queue: VecDeque<Queued>,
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

    pub fn is_idle(&self) -> bool {
        self.out.is_empty()
            && self
                .peers
                .values()
                .all(|p| p.queue.is_empty() && p.ctl.is_empty())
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
            let (Some(due), Some(sent)) = (o.next_due, o.sent_at) else {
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
            },
        );
        self.start_attempt(&peer, &frame);
        Ok(())
    }

    /// Starts the next attempt: the first sends every unit; a retry only
    /// the fragments not RECEIVED, or every unit when the peer holds them
    /// all but has not delivered the frame.
    fn start_attempt(&mut self, peer: &Npub, frame: &[u8; 16]) {
        let Some(ob) = self.out.get_mut(&(*peer, *frame)) else {
            return;
        };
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
        if send.is_empty() || !ob.fragmented {
            send = all;
        }
        ob.units_left = send.len();
        ob.next_due = None;
        let first = ob.first;
        let pl = self.peers.entry(*peer).or_default();
        // Forget what of this frame was in flight: it is resent now.
        pl.in_flight.retain(|(f, _), _| f != frame);
        if first {
            pl.queue.retain(|q| &q.frame != frame);
            for index in send.into_iter().rev() {
                pl.queue.push_front(Queued {
                    frame: *frame,
                    index,
                    kind,
                });
            }
        } else {
            for index in send {
                pl.queue.push_back(Queued {
                    frame: *frame,
                    index,
                    kind,
                });
            }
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
                let Some(q) = pl.queue.front().cloned() else {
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
                pl.queue.pop_front();
                let Some(ob) = self.out.get_mut(&(peer, q.frame)) else {
                    continue; // finished meanwhile
                };
                let Some(bytes) = ob.units.get(usize::from(q.index)).cloned() else {
                    continue;
                };
                pl.in_flight.insert((q.frame, q.index), now);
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
            pl.queue.iter().any(|q| {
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
        self.start_attempt(peer, frame);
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
            pl.queue.retain(|q| &q.frame != frame);
        }
        self.out.remove(&(*peer, *frame))
    }

    /// One ACK entry from `peer`. Returns the frame when it is DELIVERED
    /// (removed from the outbound set) or when a RECEIVED completes a
    /// control frame (`PING`).
    pub fn on_ack(&mut self, peer: &Npub, e: &AckEntry) -> Option<Outbound> {
        let pl = self.peers.entry(*peer).or_default();
        pl.warm = true;
        match e.level {
            AckLevel::Delivered => self.remove(peer, &e.id),
            AckLevel::Received => {
                if self
                    .out
                    .get(&(*peer, e.id))
                    .is_some_and(|o| matches!(o.what, What::Hello { .. }))
                {
                    // a `HELLO` is done when its peer took it
                    return self.remove(peer, &e.id);
                }
                let ob = self.out.get_mut(&(*peer, e.id))?;
                match &e.frags {
                    Some(f) => {
                        ob.received = f.iter().copied().collect();
                        pl.in_flight
                            .retain(|(fr, i), _| !(fr == &e.id && f.contains(i)));
                    }
                    None => {
                        pl.in_flight.retain(|(fr, _), _| fr != &e.id);
                    }
                }
                None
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
}

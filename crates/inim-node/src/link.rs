//! Frame layer of the node (p3-binding §3, §4, §6): outbound frames per peer
//! with retry, backoff and datagram kinds, per-peer pacing and window,
//! selective retransmit of fragments. No engine and no I/O: the node feeds
//! it frames and ACKs and takes the datagrams it emits.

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
}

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
    /// A frame from this peer arrived since start (E-3: a New Session is
    /// established only then).
    warm: bool,
    /// (frame id, fragment index) → when it left.
    in_flight: BTreeMap<([u8; 16], u16), u64>,
    last_unit_ms: Option<u64>,
    queue: VecDeque<Queued>,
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
    pub fn is_idle(&self) -> bool {
        self.out.is_empty() && self.peers.values().all(|p| p.queue.is_empty())
    }

    pub fn outbound(&self) -> impl Iterator<Item = (&(Npub, [u8; 16]), &Outbound)> {
        self.out.iter()
    }

    pub fn mark_warm(&mut self, peer: &Npub) {
        self.peers.entry(*peer).or_default().warm = true;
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
        let kind = kind_of_attempt(ob.attempt);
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
        let pl = self.peers.entry(*peer).or_default();
        // Forget what of this frame was in flight: it is resent now.
        pl.in_flight.retain(|(f, _), _| f != frame);
        for index in send {
            pl.queue.push_back(Queued {
                frame: *frame,
                index,
                kind,
            });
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
                let Some(q) = pl.queue.front().cloned() else {
                    break;
                };
                let may = if pl.warm {
                    pl.in_flight.len() < WINDOW
                } else {
                    pl.in_flight.is_empty()
                        || pl
                            .last_unit_ms
                            .is_none_or(|t| now.saturating_sub(t) >= COLD_GAP_MS)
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

    /// Frames whose retry timer expired.
    pub fn due(&self, now: u64) -> Vec<(Npub, [u8; 16])> {
        self.out
            .iter()
            .filter(|(_, o)| o.next_due.is_some_and(|d| d <= now))
            .map(|(k, _)| *k)
            .collect()
    }

    pub fn retry(&mut self, peer: &Npub, frame: &[u8; 16]) {
        self.start_attempt(peer, frame);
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
        for o in self.out.values() {
            if let Some(d) = o.next_due {
                arm(d);
            }
        }
        // When each peer's window next lets a unit go: the same conditions
        // as `pump`, so a wake always makes progress.
        for pl in self.peers.values() {
            if pl.queue.is_empty() {
                continue;
            }
            let expiry = pl.in_flight.values().min().map(|t| t + INFLIGHT_TIMEOUT_MS);
            let t = if pl.warm {
                if pl.in_flight.len() < WINDOW {
                    0
                } else {
                    expiry.unwrap_or(0)
                }
            } else if pl.in_flight.is_empty() {
                0
            } else {
                let gap = pl.last_unit_ms.map_or(0, |t| t + COLD_GAP_MS);
                expiry.map_or(gap, |e| e.min(gap))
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
}

//! Fragmentation and reassembly (design `p3-binding.md` §3).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use crate::frame::{Frame, FrameType};
use crate::{FRAME_SIZE, MAX_FRAGMENTS, WireError};

/// The largest body that fits one fragment at the worst-case header
/// (index 63, count 64): every fragment body has this size except the last.
pub fn max_fragment_body() -> usize {
    static CACHE: OnceLock<usize> = OnceLock::new();
    *CACHE.get_or_init(|| largest_body(Some((MAX_FRAGMENTS as u16 - 1, MAX_FRAGMENTS as u16))))
}

/// The largest body an unfragmented frame can carry.
pub fn max_single_body() -> usize {
    static CACHE: OnceLock<usize> = OnceLock::new();
    *CACHE.get_or_init(|| largest_body(None))
}

fn largest_body(frag: Option<(u16, u16)>) -> usize {
    let fits = |len: usize| {
        let f = Frame {
            t: FrameType::Event,
            id: [0; 16],
            frag,
            body: vec![0; len],
        };
        f.encoded_len().map(|l| l <= FRAME_SIZE).unwrap_or(false)
    };
    let (mut lo, mut hi) = (0usize, FRAME_SIZE);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(mid) { lo = mid } else { hi = mid - 1 }
    }
    lo
}

/// Cuts a body into frames of at most [`FRAME_SIZE`] bytes each: one frame
/// when it fits, else fragments of [`max_fragment_body`] bytes (the last one
/// shorter). More than [`MAX_FRAGMENTS`] → `frame_too_large`.
pub fn split(t: FrameType, id: [u8; 16], body: &[u8]) -> Result<Vec<Frame>, WireError> {
    if body.len() <= max_single_body() {
        return Ok(vec![Frame::new(t, id, body.to_vec())]);
    }
    let piece = max_fragment_body();
    let n = body.len().div_ceil(piece);
    if n > MAX_FRAGMENTS {
        return Err(WireError::FrameTooLarge);
    }
    Ok(body
        .chunks(piece)
        .enumerate()
        .map(|(i, c)| Frame {
            t,
            id,
            frag: Some((i as u16, n as u16)),
            body: c.to_vec(),
        })
        .collect())
}

/// Reassembly limits (design §3).
#[derive(Debug, Clone, Copy)]
pub struct ReassemblyLimits {
    pub per_peer: usize,
    pub total_bytes: usize,
    pub timeout_ms: u64,
}

impl Default for ReassemblyLimits {
    fn default() -> Self {
        ReassemblyLimits {
            per_peer: 8,
            total_bytes: 4 * 1024 * 1024,
            timeout_ms: 120_000,
        }
    }
}

/// What [`Reassembler::insert`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Insert {
    /// All fragments are here: the whole body, in order.
    Complete(Vec<u8>),
    /// Fragments held so far (ascending), for a RECEIVED ack.
    Partial(Vec<u16>),
    /// Refused (counted by the caller): the reason.
    Refused(&'static str),
}

#[derive(Debug)]
struct Pending {
    t: FrameType,
    count: u16,
    pieces: BTreeMap<u16, Vec<u8>>,
    bytes: usize,
    last_ms: u64,
}

/// Fragment buffers keyed by (peer, frame id). `P` is the peer key (the
/// sender's Destination hash in the node).
#[derive(Debug)]
pub struct Reassembler<P: Ord + Clone> {
    limits: ReassemblyLimits,
    pending: BTreeMap<(P, [u8; 16]), Pending>,
    bytes: usize,
}

impl<P: Ord + Clone> Reassembler<P> {
    pub fn new(limits: ReassemblyLimits) -> Self {
        Reassembler {
            limits,
            pending: BTreeMap::new(),
            bytes: 0,
        }
    }

    pub fn total_bytes(&self) -> usize {
        self.bytes
    }

    pub fn in_progress(&self) -> usize {
        self.pending.len()
    }

    /// Adds one fragment (`frame.frag` must be set).
    pub fn insert(&mut self, peer: &P, frame: &Frame, now_ms: u64) -> Insert {
        self.expire(now_ms);
        let Some((i, n)) = frame.frag else {
            return Insert::Refused("not a fragment");
        };
        let key = (peer.clone(), frame.id);
        if !self.pending.contains_key(&key) {
            let peer_count = self.pending.keys().filter(|(p, _)| p == peer).count();
            if peer_count >= self.limits.per_peer {
                return Insert::Refused("too many frames in progress for this peer");
            }
            self.pending.insert(
                key.clone(),
                Pending {
                    t: frame.t,
                    count: n,
                    pieces: BTreeMap::new(),
                    bytes: 0,
                    last_ms: now_ms,
                },
            );
        }
        let p = self.pending.get_mut(&key).expect("present");
        if p.count != n || p.t != frame.t {
            return Insert::Refused("fragment count or type differs");
        }
        p.last_ms = now_ms;
        if let std::collections::btree_map::Entry::Vacant(slot) = p.pieces.entry(i) {
            if self.bytes + frame.body.len() > self.limits.total_bytes {
                return Insert::Refused("reassembly memory limit");
            }
            slot.insert(frame.body.clone());
            p.bytes += frame.body.len();
            self.bytes += frame.body.len();
        }
        if p.pieces.len() == usize::from(n) {
            let p = self.pending.remove(&key).expect("present");
            self.bytes -= p.bytes;
            let mut body = Vec::with_capacity(p.bytes);
            for piece in p.pieces.into_values() {
                body.extend_from_slice(&piece);
            }
            Insert::Complete(body)
        } else {
            Insert::Partial(p.pieces.keys().copied().collect())
        }
    }

    /// Drops buffers idle for longer than the timeout; returns how many.
    pub fn expire(&mut self, now_ms: u64) -> usize {
        let timeout = self.limits.timeout_ms;
        let old: BTreeSet<(P, [u8; 16])> = self
            .pending
            .iter()
            .filter(|(_, p)| now_ms.saturating_sub(p.last_ms) > timeout)
            .map(|(k, _)| k.clone())
            .collect();
        for k in &old {
            if let Some(p) = self.pending.remove(k) {
                self.bytes -= p.bytes;
            }
        }
        old.len()
    }
}

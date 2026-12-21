//! `HELLO` when a lane opens, and the reset it brings (Phase 4 WP4 patch D3;
//! ADR-005 "Implementation notes (patch D3)").
//!
//! A lane that opened — at the node's start (also an unlock), or again after
//! the transport reported it down (the router restarted, or the connection
//! to it was lost) — is a new Destination at the router with no ECIES
//! session. A contact's router may still hold a session with the lane's
//! static key from before and send on it: nothing of that reaches the lane
//! until that session ends (i2pd replaces it only when a New Session comes
//! and the old one is older than 120 s). After such a lane's first E3 each
//! contact placed in it that has not been heard on the lane since it opened
//! is owed a `HELLO`, one every [`HELLO_GAP_MS`] for the whole node: a
//! contact heard since then reaches the new lane, and a reset would end a
//! session that works while our side of it lives on (p4-results D3 finding
//! 12). A `HELLO` is a frame of the frame layer that goes first in its
//! contact's queue: it is sent again with the frame layer's delays until the
//! contact acknowledges it (`ACK` RECEIVED of its frame id), until the
//! contact is heard on the lane after the opening, or [`HELLO_ATTEMPTS`]
//! times. The contacts of a lane that opened are cold again, so every
//! datagram to them leaves [`crate::COLD_GAP_MS`] after the previous one:
//! until the contact's router replies, each is a New Session there, and a
//! router takes one New Session per 200 ms.
//!
//! The contact, on a `HELLO` from a contact of its lane, hands A6 for that
//! contact's lane (fork patch 0001: the router ends its sessions with the
//! contact's statics and forgets its LeaseSet) and then A5 with the
//! credential it holds for it; the contact is cold again and every frame
//! waiting for it is due at once, its retries anew; then the `HELLO` is
//! acknowledged. The transport runs A6, A5 and the sends in that order, so
//! they leave on a new session, one unit per gap. A retry of a `HELLO` that
//! reset (the same frame id) is acknowledged only. A `HELLO` within
//! [`HELLO_RESET_MIN_MS`] of a reset is neither taken nor acknowledged: its
//! retry, once that time is over, resets (unless its contact heard from us
//! in between and stopped it). The answers to a reset's A6 (E9, or E8
//! naming the contact) are the reset's, never a revocation's: a revocation
//! of that contact started before they came takes only its own.
//!
//! Nothing here is persisted: after a start every lane opens anew.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use inim_transport_api::{LocalId, Role};
use inim_wire::{AckEntry, AckLevel, FRAME_SIZE, FrameType, HelloBody};

use super::{Node, random16};
use crate::link::What;
use crate::{Dest, HELLO_ATTEMPTS, HELLO_GAP_MS, HELLO_RESET_MIN_MS, HELLO_VERSION, Npub, Result};

/// The `HELLO` state of a node (memory only).
#[derive(Debug, Default)]
pub(super) struct Hello {
    /// Lanes that opened: their next E3 sends `HELLO`s.
    due: BTreeSet<LocalId>,
    /// Contacts of a lane that opened not heard on it since.
    quiet: BTreeSet<Npub>,
    /// `(lane, contact)` in the order they go.
    queue: VecDeque<(LocalId, Npub)>,
    /// When the next `HELLO` may go.
    at: u64,
    /// When each contact's `HELLO` last reset its sessions.
    reset_at: BTreeMap<Npub, u64>,
    /// The frame id of each contact's `HELLO` that last reset (a retry
    /// reuses it).
    last_id: BTreeMap<Npub, [u8; 16]>,
    /// A6s handed for a reset whose answer has not come, by `(lane,
    /// contact's lane)`.
    pending: BTreeMap<(LocalId, Dest), u32>,
}

impl Hello {
    pub(super) fn idle(&self) -> bool {
        self.queue.is_empty()
    }

    pub(super) fn wake(&self) -> Option<u64> {
        (!self.queue.is_empty()).then_some(self.at)
    }
}

impl Node {
    /// A lane opened (the start, or the transport reported it down): its
    /// next E3 sends `HELLO`s to its contacts not heard before it.
    pub(super) fn hello_lane_opened(&mut self, id: LocalId) {
        if matches!(self.role_of(id), Some(Role::Lane { .. })) {
            self.hello.due.insert(id);
            let peers: Vec<Npub> = self
                .lane_of
                .iter()
                .filter(|(_, l)| **l == id)
                .map(|(p, _)| *p)
                .collect();
            self.hello.quiet.extend(peers);
        }
    }

    /// A datagram of `peer` came to the lane it is placed in.
    pub(super) fn hello_peer_heard(&mut self, peer: &Npub) {
        self.hello.quiet.remove(peer);
    }

    /// E3 of `id`: if it opened since its last E3, each contact placed in
    /// it and not heard on it since is cold again, what waits for it goes
    /// out anew, and it is owed a `HELLO`.
    pub(super) fn hello_on_verified(&mut self, id: LocalId, now: u64) {
        if !self.hello.due.remove(&id) {
            return;
        }
        let peers: Vec<Npub> = self
            .dest_of
            .keys()
            .copied()
            .filter(|p| self.hello_peer_of(p, id))
            .collect();
        for p in peers {
            if !self.hello.quiet.remove(&p) {
                self.bump("hello_not_needed");
                continue;
            }
            self.link.fresh_session(&p);
            self.link.due_now(&p, now);
            if !self.hello.queue.contains(&(id, p)) {
                self.hello.queue.push_back((id, p));
            }
        }
    }

    /// Whether `peer` is a contact placed in lane `id` (made by enrollment
    /// or met by offers; not a Phase 3 peer authorized by hash) that may be
    /// sent to.
    fn hello_peer_of(&self, peer: &Npub, id: LocalId) -> bool {
        self.dest_of.contains_key(peer)
            && !self.refused.contains(peer)
            && self.lane_of.get(peer) == Some(&id)
    }

    /// Puts the next owed `HELLO` first in its contact's queue when its time
    /// has come (from `pump`, before the frame layer hands out units).
    pub(super) fn send_hellos(&mut self, now: u64) {
        while let Some(&(id, peer)) = self.hello.queue.front() {
            if now < self.hello.at {
                return;
            }
            self.hello.queue.pop_front();
            if !self.hello_peer_of(&peer, id) || !self.open_dests.contains(&id) {
                continue;
            }
            let body = HelloBody {
                versions: vec![HELLO_VERSION],
                features: Vec::new(),
                max_frame: FRAME_SIZE as u64,
            };
            let r = body.encode().and_then(|b| {
                self.link.enqueue_first(
                    peer,
                    FrameType::Hello,
                    random16(),
                    &b,
                    What::Hello { since: now },
                )
            });
            match r {
                Ok(()) => self.bump("hello_sent"),
                Err(e) => self.bump_wire(&e),
            }
            self.hello.at = now + HELLO_GAP_MS;
        }
    }

    /// Whether a `HELLO` due for its next attempt is still wanted: not
    /// after [`HELLO_ATTEMPTS`], nor once its contact was heard after the
    /// lane opened (its router reaches the new lane).
    pub(super) fn hello_keep(&mut self, peer: &Npub, since: u64, attempt: u32) -> bool {
        if self.link.heard_after(peer, since) {
            self.bump("hello_heard");
            return false;
        }
        if attempt >= HELLO_ATTEMPTS {
            self.bump("hello_given_up");
            return false;
        }
        self.bump("hello_retry");
        true
    }

    /// A `HELLO` (frame `id`) from `peer`, a contact of the lane it came to:
    /// A6 and A5 for its lane, the contact cold again and every frame
    /// waiting for it due; then its `ACK` (alone for a retry of the `HELLO`
    /// that reset; none within [`HELLO_RESET_MIN_MS`] of a reset).
    pub(super) fn on_hello(
        &mut self,
        peer: Npub,
        id: [u8; 16],
        body: &[u8],
        now: u64,
    ) -> Result<()> {
        if let Err(e) = HelloBody::decode(body) {
            self.bump_wire(&e);
            return Ok(());
        }
        self.bump("hello");
        let (Some(lane), Some(dest)) = (
            self.lane_of.get(&peer).copied(),
            self.dest_of.get(&peer).copied(),
        ) else {
            // a Phase 3 peer: no credential to reset, nobody to answer
            self.bump("hello_no_credential");
            return Ok(());
        };
        let ack = AckEntry {
            id,
            level: AckLevel::Received,
            frags: None,
        };
        if self.hello.last_id.get(&peer) == Some(&id) {
            self.bump("hello_repeat");
            self.send_ack(&peer, vec![ack], None);
            return Ok(());
        }
        if self
            .hello
            .reset_at
            .get(&peer)
            .is_some_and(|t| now.saturating_sub(*t) < HELLO_RESET_MIN_MS)
        {
            // not taken: its retry after the limit resets
            self.bump("hello_limited");
            return Ok(());
        }
        let creds: Vec<_> = self
            .credentials_of(lane)?
            .into_iter()
            .filter(|(r, _)| r.hash() == dest)
            .collect();
        if creds.is_empty() || !self.open_dests.contains(&lane) {
            self.bump("hello_no_credential");
            self.send_ack(&peer, vec![ack], None);
            return Ok(());
        }
        self.hello.reset_at.insert(peer, now);
        self.hello.last_id.insert(peer, id);
        self.emit_clear(lane, dest);
        *self.hello.pending.entry((lane, dest)).or_default() += 1;
        for (remote, key) in creds {
            self.emit_credential(lane, remote, *key);
        }
        self.bump("hello_reset");
        self.link.fresh_session(&peer);
        self.link.due_now(&peer, now);
        self.send_ack(&peer, vec![ack], None);
        Ok(())
    }

    /// An answer to an A6 of `id` for `remote` (E9, or E8 naming it):
    /// whether it was a reset's (then it is taken here).
    pub(super) fn hello_answer(&mut self, id: LocalId, remote: Dest, refused: bool) -> bool {
        let Some(n) = self.hello.pending.get_mut(&(id, remote)) else {
            return false;
        };
        *n -= 1;
        if *n == 0 {
            self.hello.pending.remove(&(id, remote));
        }
        self.bump(if refused {
            "hello_reset_refused"
        } else {
            "hello_reset_cleared"
        });
        true
    }
}

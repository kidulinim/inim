//! `HELLO` when a lane opens, and the reset it brings (Phase 4 WP4 patch D3;
//! ADR-005 "Implementation notes (patch D3)").
//!
//! A lane that opened — at the node's start (also an unlock), or again after
//! the transport reported it down (the router restarted, or the connection
//! to it was lost) — is a new Destination at the router with no ECIES
//! session. A contact's router may still hold a session with the lane's
//! static key from before and send on it: nothing of that reaches the lane
//! until that session ends (i2pd replaces it only when a New Session comes
//! and the old one is older than 120 s). When such a lane opens (E5) each
//! contact placed in it
//! is owed a `HELLO`, one every [`HELLO_GAP_MS`] for the whole node. Its
//! reset makes the contact look for the lane's list, which is on its way to
//! the floodfills by then; so whoever was not heard when the router has read
//! the list back (the first E3 after it) is owed another, at the earliest
//! [`HELLO_RESET_MIN_MS`] after the first left (Phase 5 patch P5.5; until
//! then there was only the one after E3, which may be half a minute later).
//! Nobody who was heard gets one: a
//! contact heard since then reaches the new lane, and a reset would end a
//! session that works while our side of it lives on (p4-results D3 finding
//! 12). A `HELLO` is a frame of the frame layer that goes first in its
//! contact's queue: it is sent again with the frame layer's delays until the
//! contact acknowledges it (`ACK` RECEIVED of its frame id), until the
//! contact is heard on the lane after the opening, or [`crate::HELLO_ATTEMPTS`]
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
//! in between and stopped it). While resets follow each other that time
//! doubles, up to [`HELLO_RESET_MAX_MS`]; after [`HELLO_RESET_REST_MS`]
//! without one it is the first again (Phase 5 patch 3). The answers to a
//! reset's A6 (E9, or E8 naming the contact) are the reset's, never a
//! revocation's: a revocation of that contact started before they came takes
//! only its own.
//!
//! The same between the two ends of an enrollment that is under way (Phase 5
//! patch 3): the inviter's enrollment or link Destination and the asker's
//! lane. Whichever of them opened sends the other a `HELLO` over the
//! enrollment's frame layer, unless it heard it since; the other, if it
//! still holds the credential of that enrollment, resets and acknowledges.
//! Whoever waits for the user's decision gets it only ahead of the answer:
//! a stranger with a link is not told whenever this device starts.
//! Without it an answer given before a crash was acknowledged only after two
//! to four minutes. Nobody else gets a word at an enrollment Destination.
//!
//! Nothing here is persisted: after a start every lane opens anew.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use inim_transport_api::{LocalId, Role};
use inim_wire::contact::EnrollReq;
use inim_wire::{AckEntry, AckLevel, FrameType, HelloBody};

use super::dests::card_remote;
use super::{CLAIM_ACCEPTED, CLAIM_ANSWERED, IN_ACCEPTED, IN_ACK, IN_REQUESTED, Node, random16};
use crate::link::{Tries, What};
use crate::{
    Dest, HELLO_ATTEMPTS, HELLO_FRESH_MS, HELLO_GAP_MS, HELLO_RESET_MAX_MS, HELLO_RESET_MIN_MS,
    HELLO_RESET_REST_MS, Npub, Result,
};

/// Who is owed a `HELLO`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Owed {
    Contact(Npub),
    /// The other end of an enrollment, by its Destination.
    Enrolling(Dest),
}

/// The last reset of the sessions between a local Destination and a remote.
#[derive(Debug, Clone, Copy)]
struct Reset {
    at: u64,
    /// No other before `at` plus this.
    rest: u64,
    /// The `HELLO` that brought it (its frame id; a retry reuses it).
    by: [u8; 16],
}

/// What became of a `HELLO`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taken {
    /// A6 and A5 are handed.
    Reset,
    /// The one that reset last came again.
    Repeat,
    /// Too soon after the last reset.
    Limited,
    /// No credential of the remote to reset.
    NoCredential,
}

/// The `HELLO` state of a node (memory only).
#[derive(Debug, Default)]
pub(super) struct Hello {
    /// Local Destinations that opened, or are to: their E5, and the next E3
    /// after it, send `HELLO`s.
    due: BTreeSet<LocalId>,
    /// Contacts of a lane that opened not heard on it since.
    pub(super) quiet: BTreeSet<Npub>,
    /// Other ends of an enrollment heard since a Destination of `due` opened.
    heard: BTreeSet<(LocalId, Dest)>,
    /// Those who ask and were not heard since the Destination opened: the
    /// answer brings them a `HELLO` first.
    before_answer: BTreeSet<(LocalId, Dest)>,
    /// In the order they go, and not before when.
    queue: VecDeque<(u64, LocalId, Owed)>,
    /// When the one of a lane's opening left, until its E3.
    first: BTreeMap<(LocalId, Owed), u64>,
    /// When the next `HELLO` may go.
    at: u64,
    /// The last reset by a `HELLO`, by `(local Destination, remote)`.
    resets: BTreeMap<(LocalId, Dest), Reset>,
    /// A6s handed for a reset whose answer has not come, by `(local
    /// Destination, remote)`.
    pending: BTreeMap<(LocalId, Dest), u32>,
}

impl Hello {
    pub(super) fn idle(&self) -> bool {
        self.queue.is_empty()
    }

    pub(super) fn wake(&self) -> Option<u64> {
        let first = self.queue.iter().map(|(t, _, _)| *t).min()?;
        Some(first.max(self.at))
    }

    /// Whether the `HELLO` `frame` from `remote` may reset now; if so the
    /// reset is noted.
    fn may_reset(&mut self, key: (LocalId, Dest), frame: [u8; 16], now: u64) -> bool {
        let rest = match self.resets.get(&key) {
            Some(r) if now < r.at.saturating_add(r.rest) => return false,
            Some(r) if now < r.at.saturating_add(HELLO_RESET_REST_MS) => {
                (2 * r.rest).min(HELLO_RESET_MAX_MS)
            }
            _ => HELLO_RESET_MIN_MS,
        };
        let r = Reset {
            at: now,
            rest,
            by: frame,
        };
        self.resets.insert(key, r);
        true
    }
}

impl Node {
    /// A local Destination is to open (the start, or the transport reported it
    /// down): `HELLO`s go when it is.
    pub(super) fn hello_opened(&mut self, id: LocalId) {
        let role = self.role_of(id);
        if matches!(role, Some(Role::Lane { .. })) {
            let peers: Vec<Npub> = self
                .lane_of
                .iter()
                .filter(|(_, l)| **l == id)
                .map(|(p, _)| *p)
                .collect();
            self.hello.quiet.extend(peers);
        }
        if matches!(
            role,
            Some(Role::Lane { .. } | Role::Enrollment | Role::Link { .. })
        ) {
            self.hello.due.insert(id);
            self.hello.heard.retain(|(d, _)| *d != id);
            self.hello.before_answer.retain(|(d, _)| *d != id);
            self.hello.queue.retain(|(_, d, _)| *d != id);
            self.hello.first.retain(|(d, _), _| *d != id);
        }
    }

    /// A datagram of `peer` came to the lane it is placed in.
    pub(super) fn hello_peer_heard(&mut self, peer: &Npub) {
        self.hello.quiet.remove(peer);
    }

    /// A datagram of the other end of an enrollment came to `id`.
    pub(super) fn hello_enrolling_heard(&mut self, id: LocalId, from: Dest) {
        if self.hello.due.contains(&id) {
            self.hello.heard.insert((id, from));
        }
        self.hello.before_answer.remove(&(id, from));
    }

    /// An answer to `to` is about to leave from the enrollment or link
    /// Destination `id`.
    pub(super) fn hello_before_answer(&mut self, id: LocalId, to: Dest) {
        if self.hello.before_answer.remove(&(id, to)) {
            self.owe_hello(id, Owed::Enrolling(to));
        }
    }

    /// E5 of `id`, after a start or after it was down: everybody of it is
    /// owed a `HELLO`.
    pub(super) fn hello_on_open(&mut self, id: LocalId, now: u64) -> Result<()> {
        if self.hello.due.contains(&id) {
            self.hello_round(id, now)?;
        }
        Ok(())
    }

    /// E3 of `id`, the first since it opened: whoever was not heard meanwhile
    /// is owed another.
    pub(super) fn hello_on_verified(&mut self, id: LocalId, now: u64) -> Result<()> {
        if self.hello.due.remove(&id) {
            self.hello_round(id, now)?;
            self.hello.heard.retain(|(d, _)| *d != id);
            self.hello.first.retain(|(d, _), _| *d != id);
        }
        Ok(())
    }

    /// Each contact placed in `id`, and each other end of an enrollment under
    /// way at it, that was not heard on it since it opened is cold again,
    /// what waits for it goes out anew, and it is owed a `HELLO`.
    fn hello_round(&mut self, id: LocalId, now: u64) -> Result<()> {
        let fresh: BTreeSet<Owed> = (self.hello.first.iter())
            .filter(|((d, _), t)| *d == id && now < **t + HELLO_FRESH_MS)
            .map(|((_, to), _)| *to)
            .collect();
        let peers: Vec<Npub> = self
            .dest_of
            .keys()
            .copied()
            .filter(|p| self.hello_peer_of(p, id))
            .collect();
        for p in peers {
            if !self.hello.quiet.contains(&p) {
                self.bump("hello_not_needed");
                continue;
            }
            if fresh.contains(&Owed::Contact(p)) {
                continue;
            }
            self.link.fresh_session(&p);
            self.link.due_now(&p, now);
            self.owe_hello(id, Owed::Contact(p));
        }
        let answered = self.answered_at(id)?;
        // A request that has not been acknowledged leaves after the E3, and
        // its `HELLO` with it: whoever it goes to may not know of me yet.
        let not_yet: BTreeSet<Dest> = if self.hello.due.contains(&id) {
            (self.db.invite_ins()?.iter())
                .filter(|r| r.local_id == id && r.state == IN_REQUESTED)
                .filter_map(super::enroll::enroll_dest_of)
                .collect()
        } else {
            BTreeSet::new()
        };
        for to in self.enrolling_at(id)? {
            if not_yet.contains(&to) {
                continue;
            }
            if self.hello.heard.contains(&(id, to)) {
                self.bump("hello_not_needed");
                continue;
            }
            if fresh.contains(&Owed::Enrolling(to)) {
                continue;
            }
            let pk = self.pair(id, to);
            self.elink.fresh_session(&pk);
            self.elink.due_now(&pk, now);
            if answered.contains(&to) {
                self.owe_hello(id, Owed::Enrolling(to));
            } else {
                self.hello.before_answer.insert((id, to));
            }
        }
        Ok(())
    }

    /// `to` gets a `HELLO`; if one left when the lane opened, not before the
    /// contact may reset again.
    fn owe_hello(&mut self, id: LocalId, to: Owed) {
        let q = &mut self.hello.queue;
        if !q.iter().any(|(_, d, t)| (*d, *t) == (id, to)) {
            let first = self.hello.first.get(&(id, to));
            q.push_back((first.map_or(0, |t| t + HELLO_RESET_MIN_MS), id, to));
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

    /// The other ends of the enrollments under way at `id`: at a lane the
    /// enrollment Destinations my requests went to and an answer may still
    /// come from, at an enrollment or link Destination the lanes of those
    /// who ask.
    fn enrolling_at(&self, id: LocalId) -> Result<BTreeSet<Dest>> {
        if let Some(Role::Lane { .. }) = self.role_of(id) {
            let waits = [IN_REQUESTED, IN_ACK, IN_ACCEPTED];
            return Ok(self
                .db
                .invite_ins()?
                .iter()
                .filter(|r| r.local_id == id && r.enroll_open && waits.contains(&&*r.state))
                .filter_map(super::enroll::enroll_dest_of)
                .collect());
        }
        Ok(self
            .credentials_of(id)?
            .iter()
            .map(|(r, _)| r.hash())
            .collect())
    }

    /// Of those [`Self::enrolling_at`] names, the ones something is on its
    /// way to: at a lane all, elsewhere those whose request has its answer.
    fn answered_at(&self, id: LocalId) -> Result<BTreeSet<Dest>> {
        if let Some(Role::Lane { .. }) = self.role_of(id) {
            return self.enrolling_at(id);
        }
        let mut out = BTreeSet::new();
        for c in self.db.claims()? {
            if (c.state == CLAIM_ACCEPTED || c.state == CLAIM_ANSWERED)
                && self.claim_dest(&c)? == Some(id)
                && let Ok(req) = EnrollReq::decode(&c.request)
            {
                out.insert(card_remote(&req.card).hash());
            }
        }
        Ok(out)
    }

    /// Puts the next owed `HELLO` first in its queue when its time has come
    /// (from `pump`, before the frame layer hands out units).
    pub(super) fn send_hellos(&mut self, now: u64) -> Result<()> {
        while now >= self.hello.at
            && let Some(i) = self.hello.queue.iter().position(|(t, _, _)| *t <= now)
            && let Some((_, id, to)) = self.hello.queue.remove(i)
        {
            // Nobody who was heard while it waited for its turn.
            let first = self.hello.first.get(&(id, to)).copied();
            let wanted = match to {
                Owed::Contact(p) => self.hello_peer_of(&p, id) && self.hello.quiet.contains(&p),
                Owed::Enrolling(dest) => {
                    let pk = self.pair_key(id, dest);
                    self.enrolling_at(id)?.contains(&dest)
                        && first.is_none_or(|t| !self.elink.heard_after(&pk, t))
                }
            };
            if !wanted || !self.open_dests.contains(&id) {
                continue;
            }
            let body = super::protocol::my_hello(self.streams.on);
            let (peer, link) = match to {
                Owed::Contact(peer) => (peer, &mut self.link),
                Owed::Enrolling(dest) => (self.pair(id, dest), &mut self.elink),
            };
            let what = What::Hello { since: now };
            let r = body
                .encode()
                .and_then(|b| link.enqueue_first(peer, FrameType::Hello, random16(), &b, what));
            match r {
                Ok(()) => self.bump(match to {
                    Owed::Contact(_) => "hello_sent",
                    Owed::Enrolling(_) => "hello_sent_enrolling",
                }),
                Err(e) => self.bump_wire(&e),
            }
            if self.hello.due.contains(&id) {
                self.hello.first.insert((id, to), now);
            }
            self.hello.at = now + HELLO_GAP_MS;
        }
        Ok(())
    }

    /// Whether a `HELLO` due for its next attempt is still wanted: not
    /// after [`HELLO_ATTEMPTS`], nor once the one it goes to was heard after
    /// the opening (`heard`: its router reaches this Destination).
    pub(super) fn hello_keep(&mut self, heard: bool, tries: Tries, now: u64) -> bool {
        if heard {
            self.bump("hello_heard");
            return false;
        }
        if tries.enough(HELLO_ATTEMPTS, now) {
            self.bump("hello_given_up");
            return false;
        }
        self.bump("hello_retry");
        true
    }

    /// A `HELLO` (frame `frame`) from `remote` at `id`: A6 and A5 for it.
    fn take_hello(
        &mut self,
        id: LocalId,
        remote: Dest,
        frame: [u8; 16],
        now: u64,
    ) -> Result<Taken> {
        let key = (id, remote);
        let creds: Vec<_> = self
            .credentials_of(id)?
            .into_iter()
            .filter(|(r, _)| r.hash() == remote)
            .collect();
        if creds.is_empty() || !self.open_dests.contains(&id) {
            self.bump("hello_no_credential");
            return Ok(Taken::NoCredential);
        }
        if self.hello.resets.get(&key).is_some_and(|r| r.by == frame) {
            self.bump("hello_repeat");
            return Ok(Taken::Repeat);
        }
        if !self.hello.may_reset(key, frame, now) {
            // not taken: its retry after the limit resets
            self.bump("hello_limited");
            return Ok(Taken::Limited);
        }
        self.emit_clear(id, remote);
        *self.hello.pending.entry(key).or_default() += 1;
        for (remote, k) in creds {
            self.emit_credential(id, remote, *k);
        }
        self.bump("hello_reset");
        Ok(Taken::Reset)
    }

    /// A `HELLO` (frame `id`) from `peer`, a contact of the lane it came to:
    /// A6 and A5 for its lane, the contact cold again and every frame
    /// waiting for it due; then its `ACK` (alone for a retry of the `HELLO`
    /// that reset; none too soon after a reset).
    pub(super) fn on_hello(
        &mut self,
        peer: Npub,
        id: [u8; 16],
        body: &[u8],
        now: u64,
    ) -> Result<()> {
        match HelloBody::decode(body) {
            Ok(h) => self.hello_says(peer, &h)?,
            Err(e) => {
                self.bump_wire(&e);
                return Ok(());
            }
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
        match self.take_hello(lane, dest, id, now)? {
            Taken::Limited => return Ok(()),
            Taken::Reset => {
                self.link.fresh_session(&peer);
                self.link.due_now(&peer, now);
            }
            Taken::Repeat | Taken::NoCredential => {}
        }
        self.send_ack(&peer, took(id), None);
        Ok(())
    }

    /// A `HELLO` at `id` from `from`, which is no contact there: taken from
    /// the other end of an enrollment, whose credential `id` holds; from
    /// anybody else it is dropped without a word.
    pub(super) fn on_enroll_hello(
        &mut self,
        id: LocalId,
        from: Dest,
        frame: [u8; 16],
        body: &[u8],
        now: u64,
    ) -> Result<()> {
        if let Err(e) = HelloBody::decode(body) {
            self.bump_wire(&e);
            return Ok(());
        }
        self.bump("hello_enrolling");
        match self.take_hello(id, from, frame, now)? {
            Taken::Limited | Taken::NoCredential => return Ok(()),
            Taken::Reset => {
                let pk = self.pair(id, from);
                self.elink.fresh_session(&pk);
                self.elink.due_now(&pk, now);
            }
            Taken::Repeat => {}
        }
        self.pair_ack_entries(id, from, vec![took(frame)]);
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

/// The answer to a `HELLO`: RECEIVED of its frame.
fn took(frame: [u8; 16]) -> AckEntry {
    AckEntry {
        id: frame,
        level: AckLevel::Received,
        frags: None,
    }
}

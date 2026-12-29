//! One-time invitations and enrollment (ADR-005 "Protocol — one-time
//! invitation", "State machines"; spec §6.5), both sides, over the
//! enrollment Destination; the requests of public links (module `links`,
//! patch B2) share the inviter's states from the acceptance on and the
//! whole requester side, and so do the requests left in the box of a person
//! found by npub (modules `search`, `request_box`, patch D10): each holds a
//! one-time invitation. Rotation, `transport.offer` and `card.update` are in
//! modules of their own (patch C).
//!
//! Every transition is persisted before its effect leaves the node; every
//! step is idempotent by `(invitation id, requester npub)`; after a restart
//! each side resumes from its last persisted state ([`Node::enroll_resume`]).
//!
//! Enrollment frames (`ENROLL_REQ`, `ENROLL_RESP` and their `ACK`s) travel
//! between a lane and the enrollment Destination, not between contacts: they
//! use their own frame layer keyed by the pair (local Destination, remote
//! Destination), every attempt a Datagram2 (§7.4: the receiver may not hold
//! the sender's LeaseSet).

use std::collections::BTreeSet;

use inim_i2cp::keys::x25519_public;
use inim_mls::cgka_engine::key_package_metadata;
use inim_mls::cgka_traits::engine::{CgkaEngine, KeyPackage};
use inim_mls::cgka_traits::group::ProtocolProfile;
use inim_mls::cgka_traits::transport::TransportEnvelope;
use inim_transport_api::{Action, LocalId, Role, Version};
use inim_wire::contact::{
    ContactCard, ContactError, EXPIRY_SKEW_S, EnrollReq, EnrollResp, EnrollResult, FUTURE_SKEW_S,
    Invitation, InviteMode, MAX_ONCE_LIFETIME_S, Policy, StaticKey, request_hash, sas_code,
};
use inim_wire::frag::Insert;
use inim_wire::text::{self, TextError, TextKind};
use inim_wire::{AckBody, AckEntry, AckLevel, FRAME_SIZE, Frame, FrameType};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::dests::{Placement, card_remote, hash_of, invitation_remote, new_dest_keys};
use super::standing::{Standing, Waiting};
use super::{CrashPoint, Node, NodeEvent, delivered, random16, random32};
use crate::db::{ClaimRow, Db, InviteInRow, InviteOutRow, PeerLaneRow};
use crate::link::{Answer, Tries, What};
use crate::{Dest, NodeError, Npub, Result};

/// One-time invitations outstanding at once (ADR-005 step 1).
pub const MAX_OUTSTANDING_INVITES: usize = 8;
/// Requests kept per invitation (claims and answers): a leaked invitation
/// cannot fill the database.
pub const MAX_CLAIMS: usize = 8;
/// The enrollment Destination closes this long after its last invitation
/// settled (ADR-005 step 8).
pub const ENROLL_CLOSE_S: u64 = 600;
/// A bootstrap key lives this long past the invitation's expiry (ADR-005
/// step 2); an unanswered request ends `rejected` then.
pub const BOOTSTRAP_EXTRA_S: u64 = 3_600;
/// Attempts of a `consumed` or `expired` answer before it is given up.
pub const ANSWER_ATTEMPTS: u32 = 6;
/// The enrollment Destination stays in an invitee's allowlist and key ring
/// this long after the enrollment ended, so the last `ACK` goes out before
/// its entry is removed.
pub const ENROLL_LINGER_S: u64 = 60;
/// Why an accepted request is rolled back when its requester accepted mine
/// (patch D4): the contact goes on under the other enrollment, so it is no
/// failure and no event says one.
const CROSSED: &str = "crossed";
/// Why it is rolled back when its requester asks anew: the answer reaches
/// nobody any more.
pub(super) const REPLACED: &str = "request_replaced";
/// A request whose inviter has not answered is made anew with a fresh
/// KeyPackage once the old one has less than this left (patch D10): a
/// KeyPackage lives 30 days, a request in somebody's box up to a year.
pub const KP_RENEW_S: u64 = 5 * 86_400;
/// Fragments of an enrollment frame (ADR-005: a request stays within 4).
pub const MAX_ENROLL_FRAGMENTS: u16 = 4;

// Invitee states (`invite_in`).
pub(super) const IN_REQUESTED: &str = "requested";
pub(super) const IN_ACK: &str = "acknowledged";
pub(super) const IN_ACCEPTED: &str = "accepted";
pub(super) const IN_ESTABLISHED: &str = "established";
pub(super) const IN_CONSUMED: &str = "consumed";
pub(super) const IN_EXPIRED: &str = "expired";
pub(super) const IN_REJECTED: &str = "rejected";

// Inviter states (`invite_out`, `invite_claim`).
pub(super) const OUT_OUTSTANDING: &str = "outstanding";
const OUT_CONSUMED: &str = "consumed";
const OUT_EXPIRED: &str = "expired";
/// Reported for an invitation its inviter revoked (stored as `expired`,
/// migration 0009).
const OUT_REVOKED: &str = "revoked";
pub(super) const CLAIM_PENDING: &str = "pending";
pub(super) const CLAIM_ACCEPTED: &str = "accepted";
pub(super) const CLAIM_ANSWERED: &str = "answered";
pub(super) const CLAIM_DELIVERED: &str = "delivered";
pub(super) const CLAIM_WELCOMED: &str = "welcomed";
pub(super) const CLAIM_ESTABLISHED: &str = "established";
pub(super) const CLAIM_CLOSED: &str = "closed";
pub(super) const CLAIM_FAILED: &str = "failed";

/// How a new one-time invitation is made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteOptions {
    /// Seconds until it expires: 10 min in person, 24 h remote (ADR-005);
    /// at most 7 days.
    pub lifetime_s: u64,
    /// `auto_accept` (agents, trusted contexts) or `ask` (the human default).
    pub auto_accept: bool,
    /// An optional name hint, shown unverified (text rule).
    pub name: Option<String>,
}

impl Default for InviteOptions {
    fn default() -> Self {
        InviteOptions {
            lifetime_s: 600,
            auto_accept: false,
            name: None,
        }
    }
}

/// What an invitation says, before anything is sent (the UI tells the two
/// modes apart, ADR-005).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvitationView {
    pub npub: Npub,
    pub id: [u8; 16],
    pub link: bool,
    pub expires_at: Option<u64>,
    pub auto_accept: bool,
    /// Its inviter is a contact already: to use it takes
    /// [`Node::use_invitation_again`].
    pub contact: bool,
    /// Unverified (text rule); display isolated.
    pub name: Option<String>,
}

/// A request waiting for the owner's decision (`ask`, or queued at a
/// public link).
#[derive(Clone, PartialEq, Eq)]
pub struct EnrollRequestView {
    /// The invitation id, or the link id with `link`.
    pub id: [u8; 16],
    pub link: bool,
    pub npub: Npub,
    /// Unverified, untrusted for agents (spec §10.5); display isolated.
    pub name: Option<String>,
    pub note: Option<String>,
    pub received_at: u64,
    /// The person found me by my npub: the request lay in my box (patch
    /// D10). It ends at `expires_at`.
    pub by_npub: bool,
    /// That person is a contact of mine already and asks to be added again:
    /// it lost me, by a new device or by removing me. Accepting removes the
    /// old access and starts anew.
    pub again: bool,
    pub expires_at: Option<u64>,
}

impl std::fmt::Debug for EnrollRequestView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The unverified texts are not printed.
        write!(
            f,
            "EnrollRequestView {{ received_at: {} }}",
            self.received_at
        )
    }
}

/// What a new one-time invitation says.
pub(super) struct InvitationSpec {
    pub expires_at: u64,
    pub auto_accept: bool,
    pub name: Option<String>,
}

/// `now_s`, but later than `last` in any case: of two requests of one npub
/// the later counts (patch D4). Never more than half of what a receiver
/// allows ahead of its clock.
pub(super) fn later_than(last: Option<u64>, now_s: u64) -> u64 {
    match last {
        Some(t) if t >= now_s && t < now_s + FUTURE_SKEW_S / 2 => t + 1,
        _ => now_s,
    }
}

pub(super) fn refused(e: &ContactError) -> NodeError {
    NodeError::Refused(e.category())
}

/// Counter name of a refused enrollment object.
fn enroll_stat(e: &ContactError) -> &'static str {
    match e.category() {
        "cbor" => "enroll_cbor",
        "protocol_mismatch" => "enroll_protocol_mismatch",
        "text" => "enroll_text",
        "too_large" => "enroll_too_large",
        "signature" => "enroll_signature",
        "expired" => "enroll_expired",
        "future" => "enroll_future",
        _ => "enroll_shape",
    }
}

/// The sender's text rule: refused code points removed before signing; an
/// empty result is left out; still too long is refused.
pub(super) fn clean_text(s: Option<&str>, kind: TextKind) -> Result<Option<String>> {
    let Some(s) = s else { return Ok(None) };
    let Some(c) = text::clean(s, kind) else {
        return Ok(None);
    };
    match text::check(&c, kind) {
        Ok(()) => Ok(Some(c)),
        Err(TextError::TooLong) => Err(NodeError::Refused("text_too_long")),
        Err(_) => Ok(None),
    }
}

/// When my unanswered request needs a fresh KeyPackage (s): only one that
/// outlives its KeyPackage does; at most once a day.
fn renew_at(r: &InviteInRow) -> Option<u64> {
    if r.state != IN_REQUESTED && r.state != IN_ACK {
        return None;
    }
    let kp = KeyPackage::new(r.kp.clone()).with_protocol_profile(ProtocolProfile::Current);
    let ends = key_package_metadata(&kp).ok()?.not_after;
    (ends < r.until).then(|| ends.saturating_sub(KP_RENEW_S).max(r.updated_at + 86_400))
}

/// The enrollment Destination of the invitation my request `r` answers.
pub(super) fn enroll_dest_of(r: &InviteInRow) -> Option<Dest> {
    let inv = Invitation::decode(&r.invitation).ok()?;
    Some(invitation_remote(&inv).hash())
}

impl Node {
    // ------------------------------------------------------------ inviter

    /// Creates a one-time invitation (ADR-005 step 1): a fresh `ik` on the
    /// client list of the enrollment Destination, started if none runs.
    /// Returns its id and its URI `inim://i/…`.
    pub fn create_invitation(&mut self, o: &InviteOptions, now: u64) -> Result<([u8; 16], String)> {
        self.begin(now)?;
        let now_s = now / 1000;
        if o.lifetime_s == 0 || o.lifetime_s > MAX_ONCE_LIFETIME_S {
            return Err(NodeError::Refused("invitation_lifetime"));
        }
        // The people I look for have a limit of their own (patch D10).
        let open = self
            .db
            .invite_outs()?
            .iter()
            .filter(|r| r.state == OUT_OUTSTANDING && r.sought.is_none())
            .count();
        if open >= MAX_OUTSTANDING_INVITES {
            return Err(NodeError::Refused("invitations_full"));
        }
        let spec = InvitationSpec {
            expires_at: now_s + o.lifetime_s,
            auto_accept: o.auto_accept,
            name: clean_text(o.name.as_deref(), TextKind::Name)?,
        };
        let mut uri = String::new();
        let id = self.new_invitation(&spec, now, |_, inv| {
            uri = inv.to_uri().map_err(|e| refused(&e))?;
            Ok(())
        })?;
        self.bump("invitation_created");
        Ok((id, uri))
    }

    /// A fresh one-time invitation: its `ik` on the client list of the
    /// enrollment Destination, started if none runs; `also` writes what
    /// belongs to it in the same transaction. Returns its id.
    pub(super) fn new_invitation(
        &mut self,
        o: &InvitationSpec,
        now: u64,
        also: impl FnOnce(&rusqlite::Connection, &Invitation) -> Result<()>,
    ) -> Result<[u8; 16]> {
        let now_s = now / 1000;
        let existing = self.enrollment_dest();
        let fresh = match existing {
            Some(_) => None,
            None => {
                let k = new_dest_keys();
                let h = hash_of(&k);
                Some((k, h))
            }
        };
        let keys = match (&fresh, existing) {
            (Some((k, _)), _) => k.clone(),
            (None, Some(id)) => self.dest(id)?.keys.clone(),
            (None, None) => return Err(NodeError::Refused("enrollment_destination")),
        };
        let remote = inim_transport_api::RemoteRef::of(&keys);
        let ik = random32();
        let id = random16();
        let expires_at = o.expires_at;
        let mut inv = Invitation {
            mode: InviteMode::Once,
            npub: self.npub,
            id,
            dest: inim_wire::contact::DestRef {
                signing: remote.signing,
                crypto: remote.crypto,
                padding: remote.padding,
            },
            statics: remote
                .statics
                .iter()
                .map(|s| StaticKey {
                    enc_type: s.enc_type,
                    key: s.key,
                })
                .collect(),
            key: ik,
            expires_at: Some(expires_at),
            policy: if o.auto_accept {
                Policy::AutoAccept
            } else {
                Policy::Ask
            },
            name: o.name.clone(),
            sig: [0; 64],
        };
        inv.sign(&self.secret(), &random32())
            .map_err(|e| refused(&e))?;
        let bytes = inv.encode().map_err(|e| refused(&e))?;
        let row = InviteOutRow {
            id,
            local_id: None,
            ik_pub: x25519_public(&ik),
            invitation: Some(bytes),
            auto_accept: o.auto_accept,
            expires_at,
            state: OUT_OUTSTANDING.into(),
            consumed_by: None,
            settled_at: None,
            revoked_at: None,
            sought: None,
        };
        let eid = self.db.tx(|c| {
            let eid = match (existing, &fresh) {
                (Some(e), _) => e,
                (None, Some((k, h))) => Db::insert_local_dest(c, Role::Enrollment, k, h, now_s)?,
                (None, None) => return Err(NodeError::Refused("enrollment_destination")),
            };
            Db::set_close_at(c, eid, None)?;
            Db::insert_invite_out(
                c,
                &InviteOutRow {
                    local_id: Some(eid),
                    ..row.clone()
                },
                now_s,
            )?;
            Db::bump_clients(c, eid)?;
            also(c, &inv)?;
            Ok(eid)
        })?;
        self.reload_dests()?;
        if fresh.is_some() {
            self.emit_full(eid)?;
        } else {
            self.emit_clients(eid)?;
        }
        self.refresh_enroll_wake()?;
        Ok(id)
    }

    /// The state of one of my invitations (`outstanding`, `consumed`,
    /// `expired`, `revoked`).
    pub fn invitation_state(&self, id: &[u8; 16]) -> Result<Option<String>> {
        Ok(self.db.invite_out(id)?.map(|r| {
            if r.revoked_at.is_some() {
                OUT_REVOKED.to_owned()
            } else {
                r.state
            }
        }))
    }

    /// Revokes one of my one-time invitations before it is used (patch D3):
    /// it ends as an expiry does — its key leaves the enrollment
    /// Destination's list (A3), each request waiting for my decision and
    /// each later one is answered `expired` (the wire has no other answer) —
    /// and [`Self::invitation_state`] reports `revoked`. Only an
    /// `outstanding` invitation can be revoked (`not_outstanding`; an
    /// accepted request consumed it); an unknown id is refused
    /// (`unknown_invitation`). No [`NodeEvent::InvitationExpired`] for it.
    pub fn revoke_invitation(&mut self, id: &[u8; 16], now: u64) -> Result<()> {
        self.begin(now)?;
        let Some(o) = self.db.invite_out(id)? else {
            return Err(NodeError::Refused("unknown_invitation"));
        };
        if o.state != OUT_OUTSTANDING {
            return Err(NodeError::Refused("not_outstanding"));
        }
        if o.sought.is_some() {
            return self.withdraw_search(id, now);
        }
        self.settle_outstanding(&o, true, now)?;
        self.bump("invitation_revoked");
        self.check_enrollment_close(now)?;
        self.refresh_enroll_wake()?;
        self.pump(now)
    }

    /// An outstanding invitation ends unused (its expiry, or its revocation
    /// with `revoked`): settled as `expired`, its key off the enrollment
    /// Destination's list, every request waiting for my decision answered
    /// `expired`.
    pub(super) fn settle_outstanding(
        &mut self,
        o: &InviteOutRow,
        revoked: bool,
        now: u64,
    ) -> Result<()> {
        let now_s = now / 1000;
        let mut answers = Vec::new();
        for c in self.db.claims()? {
            if !c.link && c.id == o.id && c.state == CLAIM_PENDING {
                let r = self.build_response(&o.id, &c.request, EnrollResult::Expired, None)?;
                answers.push(ClaimRow {
                    state: CLAIM_ANSWERED.into(),
                    response: Some(r),
                    resp_frame: Some(random16()),
                    ..c
                });
            }
        }
        self.db.tx(|c| {
            Db::settle_invite(c, &o.id, true, now_s)?;
            if revoked {
                Db::revoke_invite(c, &o.id, now_s)?;
            }
            if let Some(e) = o.local_id {
                Db::bump_clients(c, e)?;
            }
            for a in &answers {
                Db::update_claim(c, a, now_s)?;
            }
            Ok(())
        })?;
        self.reload_dests()?;
        if let Some(e) = o.local_id
            && self.dests.contains_key(&e)
        {
            self.emit_clients(e)?;
        }
        for a in &answers {
            self.enqueue_answer(a)?;
        }
        self.sweep_asked_again(now)
    }

    /// Requests waiting for my decision (`ask`, the queues of links, my
    /// box), one per person: the newest. A request of an npub that is a
    /// contact by now is none (patch D4), unless it was written after that:
    /// then the contact lost me and asks to be added again (`again`, patch
    /// D10).
    pub fn enrollment_requests(&self) -> Result<Vec<EnrollRequestView>> {
        let mut out: Vec<(u64, EnrollRequestView)> = Vec::new();
        for c in self.db.claims()? {
            if c.state != CLAIM_PENDING || self.db.is_active_peer(&c.claimant)? {
                continue;
            }
            if let Ok(req) = EnrollReq::decode(&c.request) {
                out.push((
                    req.created_at,
                    EnrollRequestView {
                        id: c.id,
                        link: c.link,
                        npub: c.claimant,
                        name: req.name,
                        note: req.note,
                        received_at: c.received_at,
                        by_npub: false,
                        again: false,
                        expires_at: None,
                    },
                ));
            }
        }
        for a in self.db.asked_again_all()? {
            if let Some(w) = &a.waiting
                && let Ok(req) = EnrollReq::decode(&w.request)
            {
                out.push((
                    a.created_at,
                    EnrollRequestView {
                        id: w.id,
                        link: w.link,
                        npub: a.npub,
                        name: req.name,
                        note: req.note,
                        received_at: a.received_at,
                        by_npub: false,
                        // else removed by me, or accepted, meanwhile
                        again: self.db.is_active_peer(&a.npub)?,
                        expires_at: None,
                    },
                ));
            }
        }
        out.extend(self.box_queue()?);
        let newest =
            |x: &(u64, EnrollRequestView)| !out.iter().any(|y| y.1.npub == x.1.npub && y.0 > x.0);
        let keep: Vec<bool> = out.iter().map(newest).collect();
        Ok(out
            .into_iter()
            .zip(keep)
            .filter_map(|((_, v), k)| k.then_some(v))
            .collect())
    }

    /// Accepts a pending request (ADR-005 step 5): for a one-time invitation
    /// the first confirmed npub wins and every other request for it is
    /// answered `consumed`; a link's request is validated in full first
    /// (its KeyPackage by the engine) and the link stays; for a request from
    /// my box I use the invitation it holds. Of a contact that asks to be
    /// added again (`again`) the old access is revoked first: the device it
    /// had can write to me no more, and our conversation until now is only
    /// read from then on.
    pub fn accept_request(&mut self, id: &[u8; 16], npub: &Npub, now: u64) -> Result<()> {
        self.begin(now)?;
        if self.db.box_request(npub, id)?.is_some() {
            self.accept_box_request(npub, id, now)?;
        } else if self.asks_again_by(npub, id)? {
            self.accept_asked_again(npub, now)?;
        } else {
            self.accept_claim(id, npub, now)?;
        }
        self.pump(now)
    }

    /// Whether the waiting request of a contact that lost me came by the
    /// invitation or link `id`.
    fn asks_again_by(&self, npub: &Npub, id: &[u8; 16]) -> Result<bool> {
        Ok(self
            .db
            .asked_again(npub)?
            .and_then(|r| r.waiting)
            .is_some_and(|w| w.id == *id))
    }

    /// Rejects a pending request: it is deleted (card, KeyPackage, name and
    /// note) and nothing is sent; the invitation or link stays. Older
    /// requests of the same person go with it. One from my box does not come
    /// up again before its term ends, and of a contact that asks to be added
    /// again only a newer one does.
    pub fn reject_request(&mut self, id: &[u8; 16], npub: &Npub, now: u64) -> Result<()> {
        self.begin(now)?;
        let waiting = self.waiting_of(npub)?;
        let again = self.asks_again_by(npub, id)?;
        let Some(t) = waiting.iter().find_map(|w| match w {
            Waiting::Claim(t, c) if c.id == *id => Some(*t),
            Waiting::InBox(t, x) if x == id => Some(*t),
            Waiting::Again(t) if again => Some(*t),
            _ => None,
        }) else {
            return Err(NodeError::Refused("no_pending_request"));
        };
        for w in waiting {
            match w {
                Waiting::Claim(x, c) if x <= t => self.drop_claim(&c, now)?,
                Waiting::InBox(x, id) if x <= t => self.reject_box_request(npub, &id)?,
                _ => {}
            }
        }
        if self.db.is_active_peer(npub)? || again {
            self.refuse_asked_until(npub, t, now)?;
        }
        self.bump("enroll_rejected");
        self.refresh_enroll_wake()?;
        self.pump(now)
    }

    /// Deletes a pending request and the credential its answer would have
    /// needed (reject, block, a link's queue limits and expiry).
    pub(super) fn drop_claim(&mut self, c: &ClaimRow, now: u64) -> Result<()> {
        let hash = EnrollReq::decode(&c.request)
            .map(|r| card_remote(&r.card).hash())
            .ok();
        let dest = self.claim_dest(c)?;
        self.db.tx(|tx| {
            Db::forget_request(tx, &c.id, &c.claimant)?;
            Db::delete_claim(tx, c.link, &c.id, &c.claimant)
        })?;
        if let (Some(h), Some(d)) = (hash, dest)
            && self.open_dests.contains(&d)
        {
            self.release_remote(d, h)?;
        }
        if c.link {
            self.link_queue_changed(&c.id, now)?;
        }
        Ok(())
    }

    /// The Destination a request arrived at and is answered from.
    pub(super) fn claim_dest(&self, c: &ClaimRow) -> Result<Option<LocalId>> {
        Ok(if c.link {
            self.db.link(&c.id)?.and_then(|l| l.local_id)
        } else {
            self.db.invite_out(&c.id)?.and_then(|o| o.local_id)
        })
    }

    pub(super) fn accept_claim(&mut self, id: &[u8; 16], claimant: &Npub, now: u64) -> Result<()> {
        let now_s = now / 1000;
        let Some(claim) = self.db.claim(id, claimant)? else {
            return Err(NodeError::Refused("no_pending_request"));
        };
        if claim.state != CLAIM_PENDING {
            return Err(NodeError::Refused("no_pending_request"));
        }
        let req = EnrollReq::decode(&claim.request).map_err(|e| refused(&e))?;
        let bootstrap_until = if claim.link {
            // A queued request is validated in full only now (ADR-005).
            if self.db.is_blocked(claimant)? || self.db.is_active_peer(claimant)? {
                self.drop_claim(&claim, now)?;
                return Err(NodeError::Refused("no_pending_request"));
            }
            if let Err(why) = self.validate_key_package(claimant, req.key_package.clone(), now) {
                self.drop_claim(&claim, now)?;
                self.bump("link_kp_invalid");
                return Err(NodeError::Refused(why));
            }
            req.created_at + super::links::LINK_REQUEST_S
        } else {
            let Some(inv) = self.db.invite_out(id)? else {
                return Err(NodeError::Refused("no_pending_request"));
            };
            if inv.state != OUT_OUTSTANDING {
                return Err(NodeError::Refused("invitation_consumed"));
            }
            if now_s > inv.expires_at {
                return Err(NodeError::Refused("invitation_expired"));
            }
            if self.db.is_active_peer(claimant)? {
                // It became a contact by another enrollment (patch D4).
                return Err(NodeError::Refused("already_contact"));
            }
            inv.expires_at + BOOTSTRAP_EXTRA_S
        };
        let placement = self.place()?;
        let lane_keys = match &placement {
            Placement::Existing(l) => self.dest(*l)?.keys.clone(),
            Placement::New { keys, .. } => keys.clone(),
        };
        let card = self.card_for(&lane_keys, self.answer_time(claimant, now)?)?;
        let response = self.build_response(
            id,
            &claim.request,
            EnrollResult::Accepted(Box::new(card)),
            self.open_request(claimant)?.as_ref(),
        )?;
        let remote = card_remote(&req.card);
        let rhash = remote.hash();
        let card_bytes = req.card.encode().map_err(|e| refused(&e))?;
        // Every other request for a one-time invitation is answered
        // `consumed` (a link stays for the others).
        let mut others: Vec<ClaimRow> = Vec::new();
        for c in self.db.claims()? {
            if !claim.link && c.id == *id && c.claimant != *claimant && c.state == CLAIM_PENDING {
                let r = self.build_response(id, &c.request, EnrollResult::Consumed, None)?;
                others.push(ClaimRow {
                    state: CLAIM_ANSWERED.into(),
                    response: Some(r),
                    resp_frame: Some(random16()),
                    ..c
                });
            }
        }
        let me = self.npub;
        let before = self.groups_shared(claimant)?;
        let ends = self.conversation_to_close(claimant)?;
        let contact = PeerLaneRow {
            npub: *claimant,
            local_id: 0,
            card: card_bytes,
            client_key: req.kba_pub,
            credential: Zeroizing::new(req.kab_priv),
            bootstrap_until: Some(bootstrap_until),
            invite_id: Some(*id),
            inviter: Some(me),
        };
        let (lane, new) = self.db.tx(|c| {
            let (lane, new) = Node::placed_lane(c, &placement, now)?;
            Db::insert_contact(
                c,
                &PeerLaneRow {
                    local_id: lane,
                    ..contact.clone()
                },
                &rhash,
                now_s,
            )?;
            Db::forget_stream_key(c, claimant)?;
            Db::put_groups_before(c, claimant, &before)?;
            Db::close_conversation(c, claimant, ends.as_deref(), now_s)?;
            if !claim.link {
                Db::consume_invite(c, id, claimant)?;
                // the person I looked for answered (patch D10)
                Db::end_search(c, id, super::search::SEARCH_FOUND, now_s)?;
            }
            Db::bump_clients(c, lane)?;
            Db::bump_allowlist(c, lane)?;
            let v: i64 = c.query_row(
                "SELECT clients_version FROM local_dest WHERE id = ?1",
                [lane],
                |r| r.get(0),
            )?;
            Db::update_claim(
                c,
                &ClaimRow {
                    state: CLAIM_ACCEPTED.into(),
                    response: Some(response.clone()),
                    resp_frame: Some(random16()),
                    lane_id: Some(lane),
                    wait_version: Some(v as u64),
                    ..claim.clone()
                },
                now_s,
            )?;
            for o in &others {
                Db::update_claim(c, o, now_s)?;
            }
            Ok((lane, new))
        })?;
        self.reload_dests()?;
        self.bump("enroll_accepted");
        self.hit(CrashPoint::EnrollAfterAcceptPersisted)?;
        self.conversation_closed(claimant, ends, now)?;
        let looked_for = !claim.link && self.db.search(id)?.is_some_and(|s| s.to_wipe);
        if new {
            self.emit_full(lane)?;
        } else {
            self.emit_clients(lane)?;
            self.emit_allowlist(lane)?;
            self.emit_credential(lane, remote, req.kab_priv);
        }
        self.peer_placed(*claimant, rhash, lane, now)?;
        self.tell(NodeEvent::ContactAdded {
            npub: *claimant,
            local: lane,
        });
        if looked_for {
            self.search_over(id, now)?;
        }
        for o in others {
            self.enqueue_answer(&o)?;
        }
        if claim.link {
            // A revoked link's session opens again to answer (ADR-005).
            self.sync_link_session(id)?;
            self.link_queue_changed(id, now)?;
        } else {
            self.sweep_asked_again(now)?;
        }
        self.send_ready_responses(now)?;
        self.refresh_enroll_wake()
    }

    /// The signed `ENROLL_RESP` body answering `req_body`; `own_request`: my
    /// open request to its sender, named in an acceptance (patch D4).
    fn build_response(
        &self,
        id: &[u8; 16],
        req_body: &[u8],
        result: EnrollResult,
        own_request: Option<&InviteInRow>,
    ) -> Result<Vec<u8>> {
        let own_request = match (&result, own_request) {
            (EnrollResult::Accepted(_), Some(r)) => Some(x25519_public(&r.kba_priv)),
            _ => None,
        };
        let mut r = EnrollResp {
            id: *id,
            inviter: self.npub,
            req_hash: request_hash(req_body),
            result,
            own_request,
            sig: [0; 64],
        };
        r.sign(&self.secret(), &random32())
            .map_err(|e| refused(&e))?;
        r.encode().map_err(|e| refused(&e))
    }

    /// The card of a lane given its keys (a lane not yet stored included).
    pub(super) fn card_for(
        &self,
        keys: &inim_transport_api::DestKeys,
        now: u64,
    ) -> Result<ContactCard> {
        self.card_with_aux(keys, now / 1000, &random32())
    }

    /// [`Node::card_for`] with `created_at` `t` (seconds) and the signature
    /// randomness `aux` given (an offer rebuilt after a crash, patch C2).
    pub(super) fn card_with_aux(
        &self,
        keys: &inim_transport_api::DestKeys,
        t: u64,
        aux: &[u8; 32],
    ) -> Result<ContactCard> {
        let r = inim_transport_api::RemoteRef::of(keys);
        let mut card = ContactCard {
            npub: self.npub,
            dest: inim_wire::contact::DestRef {
                signing: r.signing,
                crypto: r.crypto,
                padding: r.padding,
            },
            statics: r
                .statics
                .iter()
                .map(|s| StaticKey {
                    enc_type: s.enc_type,
                    key: s.key,
                })
                .collect(),
            features: Vec::new(),
            created_at: t,
            sig: [0; 64],
        };
        card.sign(&self.secret(), aux).map_err(|e| refused(&e))?;
        Ok(card)
    }

    /// A request at the enrollment Destination (ADR-005 step 4).
    fn on_enroll_req(
        &mut self,
        eid: LocalId,
        from: Dest,
        frame: [u8; 16],
        body: &[u8],
        now: u64,
    ) -> Result<()> {
        let now_s = now / 1000;
        let req = match EnrollReq::decode(body) {
            Ok(r) => r,
            Err(e) => {
                self.bump(enroll_stat(&e));
                return Ok(());
            }
        };
        if let Err(e) = req.verify() {
            self.bump(enroll_stat(&e));
            return Ok(());
        }
        if let Err(e) = req.check_time(now_s) {
            self.bump(enroll_stat(&e));
            return Ok(());
        }
        if req.inviter != self.npub {
            self.bump("enroll_wrong_inviter");
            return Ok(());
        }
        if req.dest_hash != self.dest(eid)?.hash {
            self.bump("enroll_wrong_binding");
            return Ok(());
        }
        let remote = card_remote(&req.card);
        if from != remote.hash() {
            // The router-proven sender is not the card's lane (F-9).
            self.bump("enroll_sender_mismatch");
            return Ok(());
        }
        let claimant = req.card.npub;
        if claimant == self.npub {
            self.bump("enroll_own");
            return Ok(());
        }
        if self.db.is_blocked(&claimant)? {
            // The blocklist holds on every link and, as well, on the
            // enrollment Destination.
            self.bump("enroll_blocked");
            return Ok(());
        }
        if self.asks_again_already(&claimant, body)? {
            self.bump("enroll_duplicate");
            self.pair_ack(eid, from, frame);
            return Ok(());
        }
        if let Some(Role::Link { link_id }) = self.role_of(eid) {
            return self.on_link_req(eid, link_id, from, frame, &req, body, now);
        }
        let Some(inv) = self.db.invite_out(&req.id)? else {
            self.bump("enroll_unknown_id");
            return Ok(());
        };
        if inv.local_id != Some(eid) {
            self.bump("enroll_unknown_id");
            return Ok(());
        }
        if inv.sought.is_some_and(|n| n != claimant) {
            // The invitation lay in the box of one person; whoever else has
            // it did not get it from me (patch D10).
            self.bump("enroll_not_for_requester");
            return Ok(());
        }
        // an earlier request for the same invitation that this one replaces
        let mut replaces: Option<ClaimRow> = None;
        if let Some(c) = self.db.claim(&req.id, &claimant)? {
            if request_hash(&c.request) == request_hash(body) {
                // A retry or a duplicate: acknowledged again while the
                // enrollment Destination still holds its credential.
                self.bump("enroll_duplicate");
                let live =
                    [CLAIM_PENDING, CLAIM_ACCEPTED, CLAIM_ANSWERED].contains(&c.state.as_str());
                if live {
                    self.pair_ack(eid, from, frame);
                }
                return Ok(());
            }
            // The person I look for may ask again, as at a link: with a
            // fresh KeyPackage, or from another lane or device. A newer
            // request takes the place of one whose answer it never got.
            let newer =
                EnrollReq::decode(&c.request).map_or(true, |old| req.created_at > old.created_at);
            let open = [
                CLAIM_PENDING,
                CLAIM_ACCEPTED,
                CLAIM_ANSWERED,
                CLAIM_CLOSED,
                CLAIM_FAILED,
            ]
            .contains(&c.state.as_str());
            if inv.sought.is_none() || !newer || !open {
                self.bump("enroll_conflicting_request");
                return Ok(());
            }
            replaces = Some(c);
        }
        let Some(earlier) = self.earlier_requests(&req, false)? else {
            self.bump("enroll_stale_request");
            return Ok(());
        };
        let accepted = replaces
            .iter()
            .chain(&earlier)
            .any(|c| c.state == CLAIM_ACCEPTED);
        // Older than the contact I hold: stale. Later: that contact has me
        // no more (patch D10).
        let standing = if accepted {
            Standing::New
        } else {
            self.standing(&claimant, req.created_at)?
        };
        if standing == Standing::Met {
            self.bump("enroll_already_contact");
            return Ok(());
        }
        let given_up = standing == Standing::GivenUp;
        let n = self.db.claims()?.iter().filter(|c| c.id == req.id).count();
        if n >= MAX_CLAIMS {
            self.bump("enroll_claims_full");
            return Ok(());
        }
        let taken_back = replaces.as_ref().is_some_and(|c| c.state == CLAIM_ACCEPTED);
        let answer = if inv.state == OUT_CONSUMED && !taken_back {
            Some(EnrollResult::Consumed)
        } else if inv.state == OUT_EXPIRED || now_s > inv.expires_at {
            Some(EnrollResult::Expired)
        } else {
            None
        };
        let base = ClaimRow {
            link: false,
            id: req.id,
            claimant,
            request: body.to_vec(),
            state: CLAIM_PENDING.into(),
            response: None,
            resp_frame: None,
            lane_id: None,
            wait_version: None,
            group_id: None,
            received_at: now_s,
        };
        // Step 4: the KeyPackage (engine validation, the account identity
        // proof, credential identity = the requester's npub).
        if answer.is_none()
            && let Err(why) = self.validate_key_package(&claimant, req.key_package.clone(), now)
        {
            self.bump(match why {
                "kp_expired" => "enroll_kp_expired",
                _ => "enroll_kp_invalid",
            });
            return Ok(());
        }
        if standing == Standing::LostMe && answer.is_none() {
            self.ask_again(eid, false, &req, body, now)?;
            self.pair_ack(eid, from, frame);
            return self.asked_again_by_both(&claimant, now);
        }
        // Only a request that is taken ends the earlier ones.
        self.end_earlier(&earlier, now)?;
        if let Some(c) = replaces {
            if c.state == CLAIM_ACCEPTED {
                self.roll_back(&c, REPLACED, true, now)?;
                self.db
                    .tx(|tx| Db::delete_claim(tx, false, &c.id, &c.claimant))?;
            } else {
                self.drop_claim(&c, now)?;
            }
            self.bump("enroll_request_replaced");
        }
        if given_up && answer.is_none() {
            self.drop_half_made(&claimant, now)?;
        }
        if let Some(result) = answer {
            let row = ClaimRow {
                state: CLAIM_ANSWERED.into(),
                response: Some(self.build_response(&req.id, body, result, None)?),
                resp_frame: Some(random16()),
                ..base
            };
            self.db.tx(|c| Db::insert_claim(c, &row, now_s))?;
            self.bump("enroll_answered");
            self.emit_credential(eid, remote, req.kab_priv);
            self.pair_ack(eid, from, frame);
            self.enqueue_answer(&row)?;
            return self.refresh_enroll_wake();
        }
        self.db.tx(|c| Db::insert_claim(c, &base, now_s))?;
        self.bump("enroll_claimed");
        self.hit(CrashPoint::EnrollAfterClaimPersisted)?;
        self.emit_credential(eid, remote, req.kab_priv);
        self.pair_ack(eid, from, frame);
        // Given up under way: both had agreed, no decision to wait for.
        if inv.auto_accept || given_up || self.asked(&claimant)? {
            match self.accept_claim(&req.id, &claimant, now) {
                // ADR-023 item 7: every lane full; the request waits and is
                // told, never dropped, and accepting it says `lanes_full`
                Err(NodeError::Refused("lanes_full")) => {
                    self.bump("auto_accept_lanes_full");
                    self.tell(NodeEvent::EnrollRequest {
                        id: req.id,
                        npub: claimant,
                    });
                }
                r => r?,
            }
        } else {
            self.tell(NodeEvent::EnrollRequest {
                id: req.id,
                npub: claimant,
            });
        }
        self.refresh_enroll_wake()
    }

    fn enqueue_answer(&mut self, c: &ClaimRow) -> Result<()> {
        let (Some(resp), Some(frame)) = (&c.response, c.resp_frame) else {
            return Ok(());
        };
        let Some(eid) = self.claim_dest(c)? else {
            return Ok(());
        };
        if !self.open_dests.contains(&eid) {
            return Ok(());
        }
        let Ok(req) = EnrollReq::decode(&c.request) else {
            return Ok(());
        };
        let to = card_remote(&req.card).hash();
        let pk = self.pair(eid, to);
        self.hello_before_answer(eid, to);
        if let Err(e) = self.elink.enqueue(
            pk,
            FrameType::EnrollResp,
            frame,
            resp,
            What::EnrollResp {
                id: c.id,
                claimant: c.claimant,
            },
        ) {
            self.bump_wire(&e);
        }
        Ok(())
    }

    /// Accepted responses whose lane has its new client list verified (E3)
    /// leave now (ADR-005 step 5, ADR-025 decision 4).
    pub(super) fn send_ready_responses(&mut self, _now: u64) -> Result<()> {
        for c in self.db.claims()? {
            if c.state != CLAIM_ACCEPTED {
                continue;
            }
            let (Some(lane), Some(v)) = (c.lane_id, c.wait_version) else {
                continue;
            };
            if self.verified.get(&lane).copied().unwrap_or(0) < v {
                continue;
            }
            self.enqueue_answer(&c)?;
        }
        Ok(())
    }

    /// The requester acknowledged a response (ADR-005 step 6 → 7).
    fn resp_delivered(&mut self, id: &[u8; 16], claimant: &Npub, now: u64) -> Result<()> {
        let now_s = now / 1000;
        let Some(c) = self.db.claim(id, claimant)? else {
            return Ok(());
        };
        let eid = self.claim_dest(&c)?;
        let hash = EnrollReq::decode(&c.request)
            .map(|r| card_remote(&r.card).hash())
            .ok();
        if c.state == CLAIM_ANSWERED {
            self.db.tx(|tx| {
                Db::update_claim(
                    tx,
                    &ClaimRow {
                        state: CLAIM_CLOSED.into(),
                        ..c.clone()
                    },
                    now_s,
                )
            })?;
            if let (Some(e), Some(h)) = (eid, hash) {
                self.release_remote(e, h)?;
            }
            return self.check_enrollment_close(now);
        }
        if c.state != CLAIM_ACCEPTED {
            return Ok(());
        }
        self.db.tx(|tx| {
            Db::update_claim(
                tx,
                &ClaimRow {
                    state: CLAIM_DELIVERED.into(),
                    ..c.clone()
                },
                now_s,
            )?;
            if !c.link {
                Db::settle_invite(tx, id, false, now_s)?;
                if let Some(e) = eid {
                    Db::bump_clients(tx, e)?;
                }
            }
            Ok(())
        })?;
        self.reload_dests()?;
        self.bump("enroll_response_delivered");
        self.hit(CrashPoint::EnrollAfterResponseDelivered)?;
        if let Some(e) = eid
            && self.open_dests.contains(&e)
        {
            if !c.link {
                self.emit_clients(e)?;
            }
            if let Some(h) = hash {
                self.release_remote(e, h)?;
            }
        }
        if c.link {
            self.sync_link_session(id)?;
            self.link_queue_changed(id, now)?;
        }
        self.create_enroll_group(id, claimant, &c.request, now)?;
        self.check_enrollment_close(now)
    }

    /// Step 7: the 1:1 group with the requester's KeyPackage; its Welcome
    /// goes from my lane to its lane.
    fn create_enroll_group(
        &mut self,
        id: &[u8; 16],
        claimant: &Npub,
        req_body: &[u8],
        now: u64,
    ) -> Result<()> {
        let Ok(req) = EnrollReq::decode(req_body) else {
            return Ok(());
        };
        self.enroll_create = Some((*id, *claimant));
        let r = self.create_group_with("", &[], vec![req.key_package], &[], now);
        self.enroll_create = None;
        match r {
            Ok(_) => Ok(()),
            Err(NodeError::Crashed(p)) => Err(NodeError::Crashed(p)),
            Err(_) => {
                self.bump("enroll_group_failed");
                Ok(())
            }
        }
    }

    /// The group of an enrollment was created.
    pub(super) fn enroll_group_created(
        &mut self,
        key: ([u8; 16], Npub),
        group: &[u8],
        now: u64,
    ) -> Result<()> {
        self.hit(CrashPoint::EnrollAfterGroupCreated)?;
        let Some(c) = self
            .db
            .claim(&key.0, &key.1)?
            .filter(|c| c.state == CLAIM_DELIVERED)
        else {
            return Ok(());
        };
        self.db.tx(|tx| {
            Db::set_conversation(tx, &key.1, group, now / 1000)?;
            Db::update_claim(
                tx,
                &ClaimRow {
                    state: CLAIM_WELCOMED.into(),
                    group_id: Some(group.to_vec()),
                    ..c
                },
                now / 1000,
            )
        })
    }

    /// The Welcome of an enrollment's group was delivered: established.
    pub(super) fn enroll_welcome_delivered(
        &mut self,
        group: &[u8],
        to: &Npub,
        now: u64,
    ) -> Result<()> {
        for c in self.db.claims()? {
            if c.claimant == *to
                && c.state == CLAIM_WELCOMED
                && c.group_id.as_deref() == Some(group)
            {
                let id = c.id;
                self.db.tx(|tx| {
                    Db::update_claim(
                        tx,
                        &ClaimRow {
                            state: CLAIM_ESTABLISHED.into(),
                            ..c
                        },
                        now / 1000,
                    )
                })?;
                self.bump("enroll_established");
                self.tell(NodeEvent::EnrollmentEstablished { id, npub: *to });
                self.settle_crossed(to, now)?;
                // The bootstrap credential is replaced at once (patch C1).
                self.start_rotation(to, group, now)?;
            }
        }
        Ok(())
    }

    // ------------------------------------------ crossed enrollments (D4)

    /// My request to `npub` that is still unanswered, at most one
    /// (`use_invitation` refuses a second).
    pub(super) fn open_request(&self, npub: &Npub) -> Result<Option<InviteInRow>> {
        Ok(self
            .db
            .invite_ins()?
            .into_iter()
            .find(|r| r.inviter == *npub && (r.state == IN_REQUESTED || r.state == IN_ACK)))
    }

    /// `created_at` of a new request to `npub`, or for its box: now, and
    /// later than anything I signed for it before, for only a newer request
    /// takes the place of an earlier one there (patch D4), or of a contact
    /// I gave up (patch D10). Never more than half of what the
    /// receiver allows ahead of its clock.
    pub(super) fn next_request_time(&self, npub: &Npub, now_s: u64) -> Result<u64> {
        Ok(later_than(self.last_signed_for(npub)?, now_s))
    }

    /// Whether I have an open request to `npub`, or look for it (patch D10).
    /// It is my consent to `npub` as a contact: a request of `npub` that
    /// meets it is accepted without asking (patch D4).
    pub(super) fn asked(&self, npub: &Npub) -> Result<bool> {
        Ok(self.open_request(npub)?.is_some() || self.looks_for(npub)?)
    }

    /// A node has at most one open request to an npub, so of the requests of
    /// one npub, through whatever invitations and links of mine, only the
    /// newest counts (patch D4). The ones older than `req` that wait for me
    /// or whose acceptance is not acknowledged; `None`: a newer one is here
    /// and `req` was given up. A request for the same invitation or link
    /// (`link`) as `req` is left to the caller.
    pub(super) fn earlier_requests(
        &self,
        req: &EnrollReq,
        link: bool,
    ) -> Result<Option<Vec<ClaimRow>>> {
        let mut out = Vec::new();
        for c in self.db.claims()? {
            let open = c.state == CLAIM_PENDING || c.state == CLAIM_ACCEPTED;
            if c.claimant != req.card.npub || !open || (c.link == link && c.id == req.id) {
                continue;
            }
            match EnrollReq::decode(&c.request) {
                Ok(o) if o.created_at > req.created_at => return Ok(None),
                Ok(o) if o.created_at == req.created_at => {}
                _ => out.push(c),
            }
        }
        Ok(Some(out))
    }

    /// Ends requests a newer one of the same npub takes the place of: one
    /// that waits is deleted, an acceptance is rolled back
    /// (`request_replaced`), for its answer reaches nobody any more.
    pub(super) fn end_earlier(&mut self, earlier: &[ClaimRow], now: u64) -> Result<()> {
        for c in earlier {
            if c.state == CLAIM_ACCEPTED {
                self.roll_back_claim(c, REPLACED, now)?;
            } else {
                self.drop_claim(c, now)?;
            }
            self.bump("enroll_request_replaced");
        }
        Ok(())
    }

    /// Accepts a request of `npub` that waits for my decision, now that I
    /// asked for `npub` myself (patch D4), at an invitation or a link, or in
    /// my box (patch D10); whether there was one. One that cannot be
    /// accepted (its invitation ended, its KeyPackage expired, no lane)
    /// stays as it is.
    pub(super) fn accept_waiting(&mut self, npub: &Npub, again: bool, now: u64) -> Result<bool> {
        for c in self.db.claims()? {
            if c.claimant != *npub || c.state != CLAIM_PENDING {
                continue;
            }
            match self.accept_claim(&c.id, npub, now) {
                Ok(()) => {
                    self.bump("enroll_consented");
                    return Ok(true);
                }
                Err(NodeError::Refused(_)) => {}
                Err(e) => return Err(e),
            }
        }
        // it asked to be added again, and so did I now (`again`, patch P5.5),
        // or I have removed it meanwhile
        if (again || !self.db.is_active_peer(npub)?)
            && self
                .db
                .asked_again(npub)?
                .is_some_and(|r| r.waiting.is_some())
        {
            match self.accept_asked_again(npub, now) {
                Ok(()) => return Ok(true),
                Err(NodeError::Refused(_)) => {}
                Err(e) => return Err(e),
            }
        }
        self.accept_waiting_in_box(npub, now)
    }

    /// Two people used each other's invitations and both accepted: which of
    /// the two enrollments goes on (patch D4). `own`: the open request the
    /// inviter names in its answer, whose answer it still takes;
    /// `answered_at`: when it answered (its card's `created_at`).
    /// - `true`: the inviter's answer to my request is taken; my acceptance
    ///   of its request, if there is one, is rolled back first (its group is
    ///   made only once its answer is acknowledged, so there is none);
    /// - `false`: the answer is dropped without an `ACK`, for my acceptance
    ///   goes on (the inviter rolls its own back when mine arrives), or it
    ///   is a contact already.
    ///
    /// The enrollment whose inviter has the smaller npub goes on, on both
    /// sides and without a message between them: that inviter's node decides
    /// alone and once. It either took the answer (then it accepts no request
    /// of the other, a contact) or accepted the request (then it drops the
    /// answer while that acceptance lives). Unless the other has given up the
    /// request it accepted (`own` does not name it): nobody takes my answer
    /// to it, so the other's is taken.
    fn crossed_resolved(
        &mut self,
        inviter: &Npub,
        own: Option<[u8; 32]>,
        answered_at: u64,
        now: u64,
    ) -> Result<bool> {
        if !self.db.is_active_peer(inviter)? {
            return Ok(true);
        }
        let mine = self
            .db
            .claims()?
            .into_iter()
            .find(|c| c.claimant == *inviter && c.state == CLAIM_ACCEPTED);
        if mine
            .as_ref()
            .and_then(|c| EnrollReq::decode(&c.request).ok())
            .is_some_and(|r| r.created_at > answered_at)
        {
            // It asked me after it had answered: it gave that answer up
            // (patch D10).
            self.bump("enroll_resp_given_up");
            return Ok(false);
        }
        let named = |c: &ClaimRow| {
            own.is_some() && own == EnrollReq::decode(&c.request).ok().map(|r| r.kba_pub)
        };
        match mine {
            Some(c) if *inviter < self.npub || !named(&c) => {
                self.roll_back_claim(&c, CROSSED, now)?;
                self.bump("enroll_crossed_yielded");
                self.hit(CrashPoint::EnrollAfterCrossedRolledBack)?;
                Ok(true)
            }
            _ => {
                self.bump("enroll_crossed_kept");
                Ok(false)
            }
        }
    }

    /// `npub` is a contact and its enrollment established: a request of mine
    /// to it that is still open ends with it (read as `established`, no
    /// event), and requests of `npub` waiting for my decision go (patch D4).
    fn settle_crossed(&mut self, npub: &Npub, now: u64) -> Result<()> {
        if !self.enrolled(npub)? {
            return Ok(());
        }
        self.hit(CrashPoint::EnrollAfterEstablished)?;
        for r in self.db.invite_ins()? {
            if r.inviter == *npub && (r.state == IN_REQUESTED || r.state == IN_ACK) {
                self.end_request(&r, None, now)?;
                self.bump("enroll_request_met");
            }
        }
        for c in self.db.claims()? {
            if c.claimant == *npub && c.state == CLAIM_PENDING {
                self.drop_claim(&c, now)?;
                self.bump("enroll_claim_met");
            }
        }
        // one written later than the contact is no part of this enrollment
        if let Some(a) = self.db.asked_again(npub)?
            && a.created_at <= self.last_signed(npub)?
        {
            self.end_asked_again(npub, now)?;
        }
        self.box_requests_met(npub)?;
        self.search_met(npub, now)
    }

    /// Whether the enrollment that made `npub` a contact is established.
    pub(super) fn enrolled(&self, npub: &Npub) -> Result<bool> {
        let Some(p) = self.db.peer_lanes()?.into_iter().find(|p| p.npub == *npub) else {
            return Ok(false);
        };
        let (Some(id), Some(inviter)) = (p.invite_id, p.inviter) else {
            return Ok(false);
        };
        Ok(if inviter == self.npub {
            self.db
                .claim(&id, npub)?
                .is_some_and(|c| c.state == CLAIM_ESTABLISHED)
        } else {
            // or it was, and I asked again by the same link since
            self.db
                .invite_in(&id, &inviter)?
                .is_some_and(|r| r.state == IN_ESTABLISHED || r.again)
        })
    }

    /// After a crash between the response's acknowledgement and the stored
    /// group: the owed Welcome or the live 1:1 group is the enrollment's;
    /// otherwise it is created now.
    fn adopt_enroll_group(&mut self, c: &ClaimRow, now: u64) -> Result<()> {
        let now_s = now / 1000;
        // none of the groups we shared before this enrollment (patch D10)
        let before = self.db.groups_before(&c.claimant)?;
        let earlier = |g: &[u8]| before.iter().any(|b| b == g);
        for (g, m) in self.host.engine.outstanding_sent_welcomes()? {
            if let TransportEnvelope::Welcome { recipient } = &m.envelope
                && recipient.as_slice() == c.claimant
                && !earlier(g.as_slice())
            {
                let row = ClaimRow {
                    state: CLAIM_WELCOMED.into(),
                    group_id: Some(g.as_slice().to_vec()),
                    ..c.clone()
                };
                return self.db.tx(|tx| {
                    Db::set_conversation(tx, &c.claimant, g.as_slice(), now_s)?;
                    Db::update_claim(tx, &row, now_s)
                });
            }
        }
        for g in self.live_groups()? {
            let gid = inim_mls::cgka_traits::types::GroupId::new(g.clone());
            let members: BTreeSet<Vec<u8>> = self
                .host
                .engine
                .members(&gid)
                .map(|ms| ms.iter().map(|m| m.id.as_slice().to_vec()).collect())
                .unwrap_or_default();
            let want: BTreeSet<Vec<u8>> = [self.npub.to_vec(), c.claimant.to_vec()].into();
            if members == want && !earlier(&g) {
                let row = ClaimRow {
                    state: CLAIM_ESTABLISHED.into(),
                    group_id: Some(g.clone()),
                    ..c.clone()
                };
                self.db.tx(|tx| {
                    Db::set_conversation(tx, &c.claimant, &g, now_s)?;
                    Db::update_claim(tx, &row, now_s)
                })?;
                self.tell(NodeEvent::EnrollmentEstablished {
                    id: c.id,
                    npub: c.claimant,
                });
                return self.settle_crossed(&c.claimant, now);
            }
        }
        self.create_enroll_group(&c.id, &c.claimant, &c.request, now)
    }

    /// Once nothing of the enrollment Destination is unsettled it closes
    /// `ENROLL_CLOSE_S` later (ADR-005 step 8).
    pub(super) fn check_enrollment_close(&mut self, now: u64) -> Result<()> {
        let now_s = now / 1000;
        let Some(eid) = self.enrollment_dest() else {
            return Ok(());
        };
        let invites: Vec<InviteOutRow> = self
            .db
            .invite_outs()?
            .into_iter()
            .filter(|o| o.local_id == Some(eid))
            .collect();
        let ids: BTreeSet<[u8; 16]> = invites.iter().map(|o| o.id).collect();
        let busy = invites.iter().any(|o| o.settled_at.is_none())
            || self.db.claims()?.iter().any(|c| {
                ids.contains(&c.id)
                    && [CLAIM_PENDING, CLAIM_ACCEPTED, CLAIM_ANSWERED].contains(&c.state.as_str())
            });
        let close_at = self.dest(eid)?.close_at;
        if busy {
            if close_at.is_some() {
                self.db.tx(|c| Db::set_close_at(c, eid, None))?;
                self.reload_dests()?;
            }
        } else if close_at.is_none() {
            let at = now_s + ENROLL_CLOSE_S;
            self.db.tx(|c| Db::set_close_at(c, eid, Some(at)))?;
            self.reload_dests()?;
        } else if close_at.is_some_and(|t| now_s >= t) {
            self.db.tx(|c| Db::delete_local_dest(c, eid))?;
            self.reload_dests()?;
            self.close_dest(eid);
            self.bump("enrollment_destination_closed");
        }
        self.refresh_enroll_wake()
    }

    // ------------------------------------------------------------ invitee

    fn checked_invitation(&self, uri: &str, now: u64) -> Result<Invitation> {
        let inv = Invitation::from_uri(uri).map_err(|e| {
            NodeError::Refused(match e {
                // it may be fine, and this program too old for it
                ContactError::ProtocolMismatch(_) => super::protocol::REASON,
                _ => "invitation_invalid",
            })
        })?;
        inv.verify()
            .map_err(|_| NodeError::Refused("invitation_invalid"))?;
        match inv.check_time(now / 1000) {
            Ok(()) => Ok(inv),
            Err(ContactError::Expired) => Err(NodeError::Refused("invitation_expired")),
            Err(_) => Err(NodeError::Refused("invitation_invalid")),
        }
    }

    /// What an invitation says, before anything is sent.
    pub fn preview_invitation(&self, uri: &str, now: u64) -> Result<InvitationView> {
        let inv = self.checked_invitation(uri, now)?;
        Ok(InvitationView {
            npub: inv.npub,
            id: inv.id,
            link: inv.mode == InviteMode::Link,
            expires_at: inv.expires_at,
            auto_accept: inv.policy == Policy::AutoAccept,
            contact: self.db.is_active_peer(&inv.npub)?,
            name: inv.name,
        })
    }

    /// Uses an invitation (ADR-005 steps 2–3): places the inviter in one of
    /// my lanes, persists the request and sends it from that lane to the
    /// enrollment Destination, or to the link Destination of a public link
    /// (whose request waits in the owner's queue up to
    /// [`LINK_REQUEST_S`](super::LINK_REQUEST_S): my bootstrap key lives as
    /// long). `name` and `note` are cleaned by the text rule before signing.
    /// Using the same invitation again returns its id and sends nothing new.
    pub fn use_invitation(
        &mut self,
        uri: &str,
        name: Option<&str>,
        note: Option<&str>,
        now: u64,
    ) -> Result<[u8; 16]> {
        self.begin(now)?;
        let inv = self.checked_invitation(uri, now)?;
        self.use_checked(inv, name, note, false, now)
    }

    /// [`Self::use_invitation`] of a person that is a contact already and has
    /// me no more: it removed me, or has a new device. Nothing changes until
    /// it accepts; then it takes the place of the contact I have, whose
    /// conversation is only read from then on (Phase 5 patch P5.5). For one
    /// that is no contact it is the same as [`Self::use_invitation`].
    pub fn use_invitation_again(
        &mut self,
        uri: &str,
        name: Option<&str>,
        note: Option<&str>,
        now: u64,
    ) -> Result<[u8; 16]> {
        self.begin(now)?;
        let inv = self.checked_invitation(uri, now)?;
        self.use_checked(inv, name, note, true, now)
    }

    /// [`Self::use_invitation`] with an invitation whose signature and term
    /// were checked: its own, or those of the request it lay in (patch D10).
    pub(super) fn use_checked(
        &mut self,
        inv: Invitation,
        name: Option<&str>,
        note: Option<&str>,
        again: bool,
        now: u64,
    ) -> Result<[u8; 16]> {
        let now_s = now / 1000;
        if inv.npub == self.npub {
            return Err(NodeError::Refused("own_invitation"));
        }
        let before = self.db.invite_in(&inv.id, &inv.npub)?;
        let contact = self.db.is_active_peer(&inv.npub)?;
        // `again` has something to say only about a contact
        let again = again && contact;
        if let Some(r) = &before {
            let open = [IN_REQUESTED, IN_ACK, IN_ACCEPTED].contains(&r.state.as_str());
            if (open && (contact || r.state != IN_ACCEPTED)) || (contact && !again) {
                return Ok(inv.id);
            }
            if inv.mode == InviteMode::Once {
                // its inviter takes one request of mine for it
                return Err(NodeError::Refused("invitation_used"));
            }
            // My request to a public link has ended: a new one takes its
            // place (patch D4).
        }
        if self.db.is_blocked(&inv.npub)? {
            return Err(NodeError::Refused("blocked"));
        }
        if contact && !again {
            return Err(NodeError::Refused("already_contact"));
        }
        // one `accepted` whose inviter is no contact any more was removed
        // before it was established: it holds nothing up
        if self.open_request(&inv.npub)?.is_some() {
            return Err(NodeError::Refused("enrollment_pending"));
        }
        let name = clean_text(name, TextKind::Name)?;
        let note = clean_text(note, TextKind::Note)?;
        let placement = self.place()?;
        let lane_keys = match &placement {
            Placement::Existing(l) => self.dest(*l)?.keys.clone(),
            Placement::New { keys, .. } => keys.clone(),
        };
        let card = self.card_for(&lane_keys, now)?;
        let kab = random32();
        let kba = random32();
        let kp = self
            .host
            .engine
            .fresh_key_package()
            .map_err(|_| NodeError::Refused("kp_unavailable"))?;
        let kp_ref: [u8; 32] = Sha256::digest(&kp.bytes).into();
        let enroll = invitation_remote(&inv);
        let mut req = EnrollReq {
            id: inv.id,
            inviter: inv.npub,
            dest_hash: enroll.hash(),
            card,
            kba_pub: x25519_public(&kba),
            kab_priv: kab,
            key_package: kp.bytes.clone(),
            nonce: random16(),
            created_at: self.next_request_time(&inv.npub, now_s)?,
            name,
            note,
            sig: [0; 64],
        };
        req.sign(&self.secret(), &random32())
            .map_err(|e| refused(&e))?;
        let body = req.encode().map_err(|e| refused(&e))?;
        let row = InviteInRow {
            id: inv.id,
            inviter: inv.npub,
            invitation: inv.encode().map_err(|e| refused(&e))?,
            local_id: 0,
            kab_pub: x25519_public(&kab),
            kba_priv: Zeroizing::new(kba),
            kp_ref,
            kp: kp.bytes,
            request: body,
            req_frame: random16(),
            state: IN_REQUESTED.into(),
            until: match inv.mode {
                InviteMode::Once => inv.expires_at.unwrap_or(now_s) + BOOTSTRAP_EXTRA_S,
                InviteMode::Link => now_s + super::links::LINK_REQUEST_S,
            },
            enroll_open: true,
            updated_at: now_s,
            again,
        };
        if let Some(r) = before.filter(|r| r.enroll_open) {
            self.forget_enroll_dest(&r, now)?;
        }
        let (lane, new) = self.db.tx(|c| {
            let (lane, new) = Node::placed_lane(c, &placement, now)?;
            Db::delete_invite_in(c, &row.id, &row.inviter)?;
            Db::insert_invite_in(
                c,
                &InviteInRow {
                    local_id: lane,
                    ..row.clone()
                },
                now_s,
            )?;
            Db::bump_clients(c, lane)?;
            Db::bump_allowlist(c, lane)?;
            Ok((lane, new))
        })?;
        self.reload_dests()?;
        // the request leaves after E3 of the version that holds kAB_pub
        let wait = self.dest(lane)?.clients_version;
        self.request_wait.insert((inv.id, inv.npub), wait);
        self.bump("enroll_requested");
        self.hit(CrashPoint::EnrollAfterRequestPersisted)?;
        if new {
            self.emit_full(lane)?;
        } else {
            self.emit_clients(lane)?;
            self.emit_allowlist(lane)?;
            self.emit_credential(lane, enroll, inv.key);
        }
        drop(row);
        self.send_ready_requests()?;
        self.accept_waiting(&inv.npub, again, now)?;
        self.refresh_enroll_wake()?;
        self.pump(now)?;
        Ok(inv.id)
    }

    /// My requests whose lane's E3 covers the version that holds their
    /// `kAB_pub` leave now (ADR-005 step 3, owner decision 2026-12-20: the
    /// inviter's answer finds my lane's LeaseSet with its key; without the
    /// wait its first lookups fail). Each leaves once per run; the frame
    /// layer retries it until it is acknowledged or its bootstrap expires.
    pub(super) fn send_ready_requests(&mut self) -> Result<()> {
        for r in self.db.invite_ins()? {
            if r.state != IN_REQUESTED {
                continue;
            }
            let key = (r.id, r.inviter);
            let Some(wait) = self.request_wait.get(&key).copied() else {
                continue;
            };
            if self.verified.get(&r.local_id).copied().unwrap_or(0) < wait {
                continue;
            }
            self.request_wait.remove(&key);
            self.bump("enroll_request_sent");
            self.enqueue_request(&r)?;
        }
        Ok(())
    }

    /// Whether something of an enrollment waits for an E3 of `lane` that a
    /// refused A3 of version `refused` (any, with `None`) would have
    /// brought: my request (its `kAB_pub`) or my accepted answer (the
    /// claimant's `kBA_pub`).
    pub(super) fn enroll_waits(&self, lane: LocalId, refused: Option<Version>) -> Result<bool> {
        let verified = self.verified.get(&lane).copied().unwrap_or(0);
        let covers = |w: Version| verified < w && refused.is_none_or(|v| w <= v);
        let request = self.db.invite_ins()?.iter().any(|r| {
            r.state == IN_REQUESTED
                && r.local_id == lane
                && self
                    .request_wait
                    .get(&(r.id, r.inviter))
                    .is_some_and(|w| covers(*w))
        });
        let answer = self.db.claims()?.iter().any(|c| {
            c.state == CLAIM_ACCEPTED
                && c.lane_id == Some(lane)
                && c.wait_version.is_some_and(covers)
        });
        Ok(request || answer)
    }

    /// The state of an invitation I used (`requested`, `acknowledged`,
    /// `accepted`, `established`, `consumed`, `expired`, `rejected`).
    pub fn enrollment_state(&self, id: &[u8; 16], inviter: &Npub) -> Result<Option<String>> {
        Ok(self.db.invite_in(id, inviter)?.map(|r| r.state))
    }

    fn enqueue_request(&mut self, r: &InviteInRow) -> Result<()> {
        let Ok(inv) = Invitation::decode(&r.invitation) else {
            return Ok(());
        };
        let to = invitation_remote(&inv).hash();
        let pk = self.pair(r.local_id, to);
        if let Err(e) = self.elink.enqueue(
            pk,
            FrameType::EnrollReq,
            r.req_frame,
            &r.request,
            What::EnrollReq {
                id: r.id,
                inviter: r.inviter,
            },
        ) {
            self.bump_wire(&e);
        }
        Ok(())
    }

    /// Whether `from` is the enrollment Destination of a request sent from
    /// lane `id` (it may answer there before it is a contact).
    pub(super) fn is_counterpart(&self, id: LocalId, from: &Dest) -> Result<bool> {
        Ok(self
            .db
            .invite_ins()?
            .iter()
            .any(|r| r.local_id == id && r.enroll_open && enroll_dest_of(r) == Some(*from)))
    }

    /// The inviter's answer at my lane (ADR-005 step 6).
    fn on_enroll_resp(
        &mut self,
        lane: LocalId,
        from: Dest,
        frame: [u8; 16],
        body: &[u8],
        now: u64,
    ) -> Result<()> {
        let now_s = now / 1000;
        let resp = match EnrollResp::decode(body) {
            Ok(r) => r,
            Err(e) => {
                self.bump(enroll_stat(&e));
                if let ContactError::ProtocolMismatch(_) = e {
                    return self.answer_of_another_version(lane, from, now);
                }
                return Ok(());
            }
        };
        if let Err(e) = resp.verify() {
            self.bump(enroll_stat(&e));
            return Ok(());
        }
        let Some(r) = self.db.invite_in(&resp.id, &resp.inviter)? else {
            self.bump("enroll_resp_unknown");
            return Ok(());
        };
        if r.local_id != lane || enroll_dest_of(&r) != Some(from) {
            self.bump("enroll_resp_unknown");
            return Ok(());
        }
        if resp.req_hash != request_hash(&r.request) {
            self.bump("enroll_resp_wrong_request");
            return Ok(());
        }
        if r.state != IN_REQUESTED && r.state != IN_ACK {
            // Already handled: acknowledged again while it can be.
            self.bump("enroll_resp_duplicate");
            if r.enroll_open {
                self.pair_ack(lane, from, frame);
            }
            return Ok(());
        }
        match resp.result {
            EnrollResult::Accepted(card) => {
                if card.check_time(now_s).is_err() {
                    self.bump("enroll_future");
                    return Ok(());
                }
                if r.again && self.db.is_active_peer(&r.inviter)? {
                    // It said yes: the contact I had goes, in the order of
                    // D10. After a crash its answer comes again.
                    self.revoke_and(&r.inviter, true, now)?;
                    self.bump("enroll_old_contact_revoked");
                    self.hit(CrashPoint::AgainAfterOldRevoked)?;
                } else if !self.crossed_resolved(
                    &r.inviter,
                    resp.own_request,
                    card.created_at,
                    now,
                )? {
                    return self.refresh_enroll_wake();
                }
                let remote = card_remote(&card);
                let rhash = remote.hash();
                let card_bytes = card.encode().map_err(|e| refused(&e))?;
                let not_after = key_package_metadata(
                    &KeyPackage::new(r.kp.clone()).with_protocol_profile(ProtocolProfile::Current),
                )
                .map_or(0, |m| m.not_after);
                let contact = PeerLaneRow {
                    npub: r.inviter,
                    local_id: lane,
                    card: card_bytes,
                    client_key: r.kab_pub,
                    credential: r.kba_priv.clone(),
                    bootstrap_until: Some(r.until),
                    invite_id: Some(r.id),
                    inviter: Some(r.inviter),
                };
                let before = self.groups_shared(&r.inviter)?;
                let ends = self.conversation_to_close(&r.inviter)?;
                self.db.tx(|c| {
                    Db::insert_contact(c, &contact, &rhash, now_s)?;
                    Db::forget_stream_key(c, &r.inviter)?;
                    Db::put_groups_before(c, &r.inviter, &before)?;
                    Db::close_conversation(c, &r.inviter, ends.as_deref(), now_s)?;
                    Db::issue_enroll_kp(c, &r.inviter, &r.id, &r.kp_ref, &r.kp, not_after, now_s)?;
                    Db::set_invite_in(c, &r.id, &r.inviter, IN_ACCEPTED, true, now_s)?;
                    Db::bump_allowlist(c, lane)?;
                    Ok(())
                })?;
                self.reload_dests()?;
                self.bump("enroll_accepted_by_inviter");
                self.hit(CrashPoint::EnrollAfterResponseStored)?;
                self.conversation_closed(&r.inviter, ends, now)?;
                self.emit_allowlist(lane)?;
                self.emit_credential(lane, remote, *r.kba_priv);
                self.peer_placed(r.inviter, rhash, lane, now)?;
                self.tell(NodeEvent::ContactAdded {
                    npub: r.inviter,
                    local: lane,
                });
                self.pair_ack(lane, from, frame);
            }
            EnrollResult::Consumed | EnrollResult::Expired => {
                let (state, reason) = match resp.result {
                    EnrollResult::Consumed => (IN_CONSUMED, "consumed"),
                    _ => (IN_EXPIRED, "expired"),
                };
                self.db.tx(|c| {
                    Db::set_invite_in(c, &r.id, &r.inviter, state, true, now_s)?;
                    Db::bump_clients(c, lane)?;
                    Ok(())
                })?;
                self.reload_dests()?;
                self.forget_enroll_kp(&r);
                self.emit_clients(lane)?;
                self.pair_ack(lane, from, frame);
                self.elink.remove(&self.pair_key(lane, from), &r.req_frame);
                self.bump(match state {
                    IN_CONSUMED => "enroll_consumed",
                    _ => "enroll_expired_answer",
                });
                self.tell(NodeEvent::EnrollmentFailed {
                    id: r.id,
                    npub: r.inviter,
                    reason,
                });
            }
        }
        self.refresh_enroll_wake()
    }

    fn forget_enroll_kp(&mut self, r: &InviteInRow) {
        let kp = KeyPackage::new(r.kp.clone()).with_protocol_profile(ProtocolProfile::Current);
        if self.host.engine.delete_key_package(&kp).is_err() {
            self.bump("kp_delete_failed");
        }
    }

    /// My request was acknowledged: no more retries (ADR-005 "requested
    /// (acknowledged)").
    fn request_acknowledged(&mut self, id: &[u8; 16], inviter: &Npub, now: u64) -> Result<()> {
        if let Some(r) = self.db.invite_in(id, inviter)?
            && r.state == IN_REQUESTED
        {
            self.db
                .tx(|c| Db::set_invite_in(c, id, inviter, IN_ACK, true, now / 1000))?;
            self.bump("enroll_request_acknowledged");
        }
        Ok(())
    }

    /// I joined `group`: if its welcomer is an inviter that accepted me, and
    /// it is a group of the two of us, the enrollment is established, and
    /// this is our conversation. (Another group it invites me to meanwhile
    /// is not.)
    pub(super) fn enroll_joined(
        &mut self,
        welcomer: Option<Npub>,
        group: &[u8],
        now: u64,
    ) -> Result<()> {
        let Some(w) = welcomer.filter(|w| self.one_to_one(group, w)) else {
            return Ok(());
        };
        for r in self.db.invite_ins()? {
            if r.inviter == w && r.state == IN_ACCEPTED {
                self.db.tx(|c| {
                    Db::set_conversation(c, &w, group, now / 1000)?;
                    Db::set_invite_in(
                        c,
                        &r.id,
                        &r.inviter,
                        IN_ESTABLISHED,
                        r.enroll_open,
                        now / 1000,
                    )
                })?;
                self.bump("enroll_established");
                self.tell(NodeEvent::EnrollmentEstablished { id: r.id, npub: w });
                self.settle_crossed(&w, now)?;
            }
        }
        self.refresh_enroll_wake()
    }

    // ------------------------------------------------------ both: frames

    pub(super) fn pair_key(&self, id: LocalId, remote: Dest) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(b"INIM/enroll-pair/v1");
        h.update(id.to_be_bytes());
        h.update(remote);
        h.finalize().into()
    }

    pub(super) fn pair(&mut self, id: LocalId, remote: Dest) -> [u8; 32] {
        let k = self.pair_key(id, remote);
        self.pairs.insert(k, (id, remote));
        k
    }

    /// A control frame (an `ACK`) of a pair: through the enrollment frame
    /// layer's control queue, under its gap to a cold pair (patch D3).
    fn pair_control(&mut self, id: LocalId, to: Dest, t: FrameType, body: Vec<u8>) {
        match Frame::new(t, random16(), body).encode() {
            Ok(bytes) => {
                let pk = self.pair(id, to);
                self.elink.push_control(pk, crate::DatagramKind::D2, bytes);
            }
            Err(e) => self.bump_wire(&e),
        }
    }

    pub(super) fn pair_ack_entries(&mut self, id: LocalId, to: Dest, entries: Vec<AckEntry>) {
        match (AckBody {
            entries,
            diag: None,
        })
        .encode()
        {
            Ok(body) => self.pair_control(id, to, FrameType::Ack, body),
            Err(e) => self.bump_wire(&e),
        }
    }

    pub(super) fn pair_ack(&mut self, id: LocalId, to: Dest, frame: [u8; 16]) {
        self.pair_ack_entries(id, to, vec![delivered(frame)]);
    }

    /// The enrollment frame layer's units go out (its link sends every
    /// attempt as a Datagram2).
    pub(super) fn pump_pairs(&mut self, now: u64) {
        let mut units = Vec::new();
        self.elink.pump(now, usize::MAX, &mut units);
        for u in units {
            if u.bytes.len() > FRAME_SIZE {
                self.bump("oversize_refused");
                continue;
            }
            if let Some(&(id, to)) = self.pairs.get(&u.peer) {
                // (an answer waits a moment for others to go with it, and the
                // enrollment may be over by then)
                if !self.ring.contains(&(id, to)) {
                    self.bump("enroll_over");
                    continue;
                }
                self.out.push(Action::Send {
                    id,
                    to,
                    kind: super::wire_kind(u.kind),
                    bytes: u.bytes,
                });
            }
        }
    }

    /// A datagram at the enrollment Destination (`owner`) or from an
    /// enrollment counterpart at a lane. At the enrollment Destination only
    /// `ENROLL_REQ` and the `ACK`s of its own responses are taken; at a lane
    /// only `ENROLL_RESP` and the `ACK` of the request; at both a `HELLO` of
    /// the other end of an enrollment under way (Phase 5 patch 3);
    /// everything else is dropped and counted (ADR-005, ADR-025).
    pub(super) fn on_enroll_datagram(
        &mut self,
        id: LocalId,
        from: Dest,
        bytes: &[u8],
        now: u64,
        owner: bool,
    ) -> Result<()> {
        let pk = self.pair(id, from);
        self.elink.heard(&pk, now);
        self.hello_enrolling_heard(id, from);
        let frame = match Frame::decode(bytes) {
            Ok(f) => f,
            Err(e) => {
                self.bump_wire(&e);
                if matches!(e, inim_wire::WireError::ProtocolMismatch(_)) && !owner {
                    return self.answer_of_another_version(id, from, now);
                }
                return Ok(());
            }
        };
        let body = match frame.frag {
            None => frame.body.clone(),
            Some((_, n)) if n > MAX_ENROLL_FRAGMENTS => {
                self.bump("enroll_too_many_fragments");
                return Ok(());
            }
            Some(_) => match self.ereasm.insert(&pk, &frame, now) {
                Insert::Partial(have) => {
                    let e = AckEntry {
                        id: frame.id,
                        level: AckLevel::Received,
                        frags: Some(have),
                    };
                    self.pair_ack_entries(id, from, vec![e]);
                    return Ok(());
                }
                Insert::Complete(b) => b,
                Insert::Refused(_) => {
                    self.bump("reassembly_refused");
                    return Ok(());
                }
            },
        };
        match (owner, frame.t) {
            (true, FrameType::EnrollReq) => self.on_enroll_req(id, from, frame.id, &body, now),
            (false, FrameType::EnrollResp) => self.on_enroll_resp(id, from, frame.id, &body, now),
            (_, FrameType::Ack) if self.elink.has_peer(&pk) => self.on_enroll_ack(&pk, &body, now),
            (_, FrameType::Hello) => self.on_enroll_hello(id, from, frame.id, &body, now),
            _ => {
                self.bump("enroll_dropped");
                Ok(())
            }
        }
    }

    fn on_enroll_ack(&mut self, pk: &[u8; 32], body: &[u8], now: u64) -> Result<()> {
        let ack = match AckBody::decode(body) {
            Ok(a) => a,
            Err(e) => {
                self.bump_wire(&e);
                return Ok(());
            }
        };
        for (i, e) in ack.entries.iter().enumerate() {
            let what = match self.elink.on_ack(pk, e, i == 0, now) {
                Some(Answer::Delivered(w) | Answer::Unreadable(w)) => w,
                Some(Answer::Held(_)) | None => continue,
            };
            match what {
                What::EnrollReq { id, inviter } => self.request_acknowledged(&id, &inviter, now)?,
                What::EnrollResp { id, claimant } => self.resp_delivered(&id, &claimant, now)?,
                What::Hello { .. } => self.bump("hello_answered"),
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether an enrollment frame due for a retry is still wanted.
    pub(super) fn enroll_keep(&mut self, what: &What, tries: Tries, now: u64) -> Result<bool> {
        let now_s = now / 1000;
        match what {
            What::EnrollReq { id, inviter } => Ok(self
                .db
                .invite_in(id, inviter)?
                .is_some_and(|r| r.state == IN_REQUESTED && now_s <= r.until)),
            What::EnrollResp { id, claimant } => {
                let Some(c) = self.db.claim(id, claimant)? else {
                    return Ok(false);
                };
                if c.state == CLAIM_ACCEPTED {
                    return Ok(true);
                }
                if c.state == CLAIM_ANSWERED && !tries.enough(ANSWER_ATTEMPTS, now) {
                    return Ok(true);
                }
                if c.state == CLAIM_ANSWERED {
                    // Given up: its credential goes.
                    let eid = self.db.invite_out(id)?.and_then(|o| o.local_id);
                    let hash = EnrollReq::decode(&c.request)
                        .map(|r| card_remote(&r.card).hash())
                        .ok();
                    self.db.tx(|tx| {
                        Db::update_claim(
                            tx,
                            &ClaimRow {
                                state: CLAIM_CLOSED.into(),
                                ..c.clone()
                            },
                            now_s,
                        )
                    })?;
                    if let (Some(e), Some(h)) = (eid, hash) {
                        self.release_remote(e, h)?;
                    }
                    self.check_enrollment_close(now)?;
                }
                Ok(false)
            }
            _ => Ok(true),
        }
    }

    // ------------------------------------------------------ both: timers

    /// Expiries, timeouts and the closing of the enrollment Destination.
    pub(super) fn enroll_tick(&mut self, now: u64) -> Result<()> {
        if self.enroll_wake.is_none_or(|w| w > now) {
            return Ok(());
        }
        let now_s = now / 1000;
        // Inviter: an outstanding invitation expires; pending requests are
        // answered `expired`.
        for o in self.db.invite_outs()? {
            if o.state != OUT_OUTSTANDING || now_s <= o.expires_at {
                continue;
            }
            if o.sought.is_some() {
                self.expire_search(&o.id, now)?;
                continue;
            }
            self.settle_outstanding(&o, false, now)?;
            self.bump("invitation_expired");
            self.tell(NodeEvent::InvitationExpired { id: o.id });
        }
        self.box_requests_expire(now)?;
        // Inviter: an accepted response never acknowledged by the end of
        // the requester's bootstrap window is rolled back.
        for c in self.db.claims()? {
            if c.state != CLAIM_ACCEPTED {
                continue;
            }
            let Some(until) = self.claim_bootstrap_until(&c)? else {
                continue;
            };
            if now_s <= until + EXPIRY_SKEW_S {
                continue;
            }
            self.roll_back_claim(&c, "response_undelivered", now)?;
        }
        // Link owner: links expire, queued requests too.
        self.link_tick(now)?;
        self.sweep_asked_again(now)?;
        // Bootstrap windows end (patch C1).
        self.rotation_tick(now)?;
        self.offers_tick(now)?;
        // Invitee: an unanswered request times out (`rejected`).
        for r in self.db.invite_ins()? {
            if (r.state == IN_REQUESTED || r.state == IN_ACK) && now_s > r.until {
                self.end_request(&r, Some("timeout"), now)?;
                self.bump("enroll_timeout");
                continue;
            }
            if renew_at(&r).is_some_and(|t| now_s >= t) {
                self.renew_request(&r, now)?;
                continue;
            }
            let finished =
                [IN_ESTABLISHED, IN_CONSUMED, IN_EXPIRED, IN_REJECTED].contains(&r.state.as_str());
            let linger_over = finished && now_s >= r.updated_at + ENROLL_LINGER_S;
            let window_over = r.state == IN_ACCEPTED && now_s > r.until;
            if r.enroll_open && (linger_over || window_over) {
                self.forget_enroll_dest(&r, now)?;
            }
        }
        self.check_enrollment_close(now)?;
        self.refresh_enroll_wake()
    }

    /// Invitee: the invitation's Destination leaves my lane's allowlist and
    /// key ring; the request keeps its state.
    fn forget_enroll_dest(&mut self, r: &InviteInRow, now: u64) -> Result<()> {
        let lane = r.local_id;
        self.db.tx(|c| {
            Db::set_invite_in(c, &r.id, &r.inviter, &r.state, false, now / 1000)?;
            Db::bump_allowlist(c, lane)?;
            Ok(())
        })?;
        self.reload_dests()?;
        self.emit_allowlist(lane)?;
        if let Ok(inv) = Invitation::decode(&r.invitation) {
            self.release_remote(lane, invitation_remote(&inv).hash())?;
        }
        self.bump("enroll_destination_forgotten");
        Ok(())
    }

    /// The end of the requester's bootstrap window of an accepted request
    /// (seconds): the invitation's expiry + [`BOOTSTRAP_EXTRA_S`], or the
    /// link request's creation + [`LINK_REQUEST_S`](super::LINK_REQUEST_S).
    pub(super) fn claim_bootstrap_until(&self, c: &ClaimRow) -> Result<Option<u64>> {
        if c.link {
            return Ok(EnrollReq::decode(&c.request)
                .ok()
                .map(|r| r.created_at + super::links::LINK_REQUEST_S));
        }
        Ok(self
            .db
            .invite_out(&c.id)?
            .map(|o| o.expires_at + BOOTSTRAP_EXTRA_S))
    }

    /// An accepted request that will not be answered (its response never
    /// acknowledged in time, or its requester blocked): the contact goes,
    /// in the order of §7.9 B (allowlist, credential, then client list).
    pub(super) fn roll_back_claim(
        &mut self,
        c: &ClaimRow,
        reason: &'static str,
        now: u64,
    ) -> Result<()> {
        self.roll_back(c, reason, false, now)
    }

    /// [`Self::roll_back_claim`]; with `reopen` the one-time invitation is
    /// open again to the same person, who asks anew (patch D10).
    fn roll_back(
        &mut self,
        c: &ClaimRow,
        reason: &'static str,
        reopen: bool,
        now: u64,
    ) -> Result<()> {
        let now_s = now / 1000;
        let Some(lane) = c.lane_id else { return Ok(()) };
        let hash = EnrollReq::decode(&c.request)
            .map(|r| card_remote(&r.card).hash())
            .ok();
        let eid = self.claim_dest(c)?;
        self.db.tx(|tx| {
            Db::delete_contact(tx, &c.claimant)?;
            Db::update_claim(
                tx,
                &ClaimRow {
                    state: CLAIM_FAILED.into(),
                    ..c.clone()
                },
                now_s,
            )?;
            if !c.link {
                if reopen {
                    Db::reopen_invite(tx, &c.id)?;
                } else {
                    // used, not expired, when the contact goes on (patch D4)
                    Db::settle_invite(tx, &c.id, reason != CROSSED, now_s)?;
                }
                if let Some(e) = eid {
                    Db::bump_clients(tx, e)?;
                }
            }
            Db::bump_clients(tx, lane)?;
            Db::bump_allowlist(tx, lane)?;
            Ok(())
        })?;
        self.reload_dests()?;
        if let Some(d) = self.dest_of.remove(&c.claimant) {
            self.by_dest.remove(&d);
        }
        self.lane_of.remove(&c.claimant);
        self.emit_allowlist(lane)?;
        if let Some(h) = hash {
            self.emit_clear(lane, h);
        }
        self.emit_clients(lane)?;
        if let Some(h) = hash
            && let Some(e) = eid
            && self.dests.contains_key(&e)
        {
            if !c.link {
                self.emit_clients(e)?;
            }
            self.release_remote(e, h)?;
            if let Some(f) = c.resp_frame {
                let pk = self.pair_key(e, h);
                self.elink.remove(&pk, &f);
            }
        }
        if c.link {
            self.link_queue_changed(&c.id, now)?;
        }
        self.bump("enroll_rolled_back");
        if reason != CROSSED {
            self.tell(NodeEvent::EnrollmentFailed {
                id: c.id,
                npub: c.claimant,
                reason,
            });
        }
        Ok(())
    }

    /// Invitee: my request ends unanswered, `rejected` with a `reason`, or
    /// `established` without one (its inviter is a contact by the other
    /// enrollment, patch D4): its bootstrap key leaves my lane's client
    /// list, the invitation's Destination my allowlist and key ring.
    pub(super) fn end_request(
        &mut self,
        r: &InviteInRow,
        reason: Option<&'static str>,
        now: u64,
    ) -> Result<()> {
        let now_s = now / 1000;
        let lane = r.local_id;
        let enroll = enroll_dest_of(r);
        self.db.tx(|c| {
            let state = if reason.is_some() {
                IN_REJECTED
            } else {
                IN_ESTABLISHED
            };
            Db::set_invite_in(c, &r.id, &r.inviter, state, false, now_s)?;
            Db::bump_clients(c, lane)?;
            Db::bump_allowlist(c, lane)?;
            Ok(())
        })?;
        self.reload_dests()?;
        self.forget_enroll_kp(r);
        self.emit_clients(lane)?;
        self.emit_allowlist(lane)?;
        if let Some(h) = enroll {
            self.release_remote(lane, h)?;
            let pk = self.pair_key(lane, h);
            self.elink.remove(&pk, &r.req_frame);
        }
        self.request_wait.remove(&(r.id, r.inviter));
        if let Some(reason) = reason
            && reason != REPLACED
        {
            self.tell(NodeEvent::EnrollmentFailed {
                id: r.id,
                npub: r.inviter,
                reason,
            });
        }
        Ok(())
    }

    /// My request whose KeyPackage is about to expire goes out anew with a
    /// fresh one (patch D10); the same invitation, card, keys, name and note.
    fn renew_request(&mut self, r: &InviteInRow, now: u64) -> Result<()> {
        let now_s = now / 1000;
        if self.db.is_active_peer(&r.inviter)? && !r.again {
            // Its inviter asked me too and I accepted: that one goes on, and
            // a request made after it would take it back.
            return self
                .db
                .tx(|c| Db::set_invite_in(c, &r.id, &r.inviter, &r.state, r.enroll_open, now_s));
        }
        let mut req = EnrollReq::decode(&r.request).map_err(|e| refused(&e))?;
        let kp = self
            .host
            .engine
            .fresh_key_package()
            .map_err(|_| NodeError::Refused("kp_unavailable"))?;
        req.key_package = kp.bytes.clone();
        req.nonce = random16();
        req.created_at = self.next_request_time(&r.inviter, now_s)?;
        req.sign(&self.secret(), &random32())
            .map_err(|e| refused(&e))?;
        let row = InviteInRow {
            kp_ref: Sha256::digest(&kp.bytes).into(),
            kp: kp.bytes,
            request: req.encode().map_err(|e| refused(&e))?,
            req_frame: random16(),
            state: IN_REQUESTED.into(),
            ..r.clone()
        };
        self.db.tx(|c| Db::renew_invite_in(c, &row, now_s))?;
        self.forget_enroll_kp(r);
        if let Ok(inv) = Invitation::decode(&r.invitation) {
            let pk = self.pair_key(r.local_id, invitation_remote(&inv).hash());
            self.elink.remove(&pk, &r.req_frame);
        }
        self.bump("enroll_request_renewed");
        // its lane already publishes its `kAB_pub`
        self.request_wait
            .insert((r.id, r.inviter), self.dest(r.local_id)?.clients_version);
        self.send_ready_requests()
    }

    /// When the next enrollment timer is due (absolute ms).
    pub(super) fn refresh_enroll_wake(&mut self) -> Result<()> {
        let mut wake: Option<u64> = None;
        let mut arm = |s: u64| {
            let t = s.saturating_mul(1000);
            wake = Some(wake.map_or(t, |w: u64| w.min(t)));
        };
        let outs = self.db.invite_outs()?;
        for o in &outs {
            if o.state == OUT_OUTSTANDING {
                arm(o.expires_at + 1);
            }
        }
        for c in self.db.claims()? {
            if c.state == CLAIM_ACCEPTED {
                let until = if c.link {
                    EnrollReq::decode(&c.request)
                        .ok()
                        .map(|r| r.created_at + super::links::LINK_REQUEST_S)
                } else {
                    outs.iter()
                        .find(|o| o.id == c.id)
                        .map(|o| o.expires_at + BOOTSTRAP_EXTRA_S)
                };
                if let Some(u) = until {
                    arm(u + EXPIRY_SKEW_S + 1);
                }
            } else if c.link && c.state == CLAIM_PENDING {
                arm(c.received_at + super::links::LINK_REQUEST_S + 1);
            }
        }
        for a in self.db.asked_again_all()? {
            if a.waiting.is_some_and(|w| w.link) {
                arm(a.received_at + super::links::LINK_REQUEST_S + 1);
            }
        }
        for l in self.db.links()? {
            if l.state == super::links::LINK_ACTIVE
                && let Some(e) = l.expires_at
            {
                arm(e + 1);
            }
        }
        if let Some(t) = self.offers_wake()? {
            arm(t);
        }
        for t in self.rotation_wakes()? {
            arm(t);
        }
        for r in self.db.invite_ins()? {
            if r.state == IN_REQUESTED
                || r.state == IN_ACK
                || (r.state == IN_ACCEPTED && r.enroll_open)
            {
                arm(r.until + 1);
                if let Some(t) = renew_at(&r) {
                    arm(t);
                }
            } else if r.enroll_open {
                arm(r.updated_at + ENROLL_LINGER_S);
            }
        }
        for r in self.db.box_requests()? {
            arm(r.expires_at + EXPIRY_SKEW_S + 1);
        }
        if let Some(eid) = self.enrollment_dest()
            && let Some(t) = self.dest(eid)?.close_at
        {
            arm(t);
        }
        self.enroll_wake = wake;
        Ok(())
    }

    /// After a start: requests not yet acknowledged go out again (same
    /// bytes, same frame id) after the lane's first E3; a request of an auto-accept invitation
    /// persisted before a crash is accepted; answers are retried; an accepted response
    /// waits for its lane's E3 again; an acknowledged response whose group
    /// is not stored adopts it or creates it; a missed join is found.
    pub(super) fn enroll_resume(&mut self, now: u64) -> Result<()> {
        for r in self.db.invite_ins()? {
            if r.state == IN_REQUESTED {
                // after the start's publication of the lane (its version
                // now holds kAB_pub)
                let wait = self
                    .dest(r.local_id)
                    .map(|d| d.clients_version)
                    .unwrap_or(0);
                self.request_wait.insert((r.id, r.inviter), wait);
            }
            if r.state == IN_ACCEPTED {
                let before = self.db.groups_before(&r.inviter)?;
                let joined = self
                    .groups_shared(&r.inviter)?
                    .into_iter()
                    .find(|g| !before.contains(g) && self.one_to_one(g, &r.inviter));
                if let Some(g) = joined {
                    self.enroll_joined(Some(r.inviter), &g, now)?;
                }
            }
        }
        for c in self.db.claims()? {
            match c.state.as_str() {
                // A request of an auto-accept invitation persisted just
                // before a crash is accepted now.
                CLAIM_PENDING => {
                    // one I asked for too (patch D4)
                    let auto = self.asked(&c.claimant)?
                        || self
                            .db
                            .invite_out(&c.id)?
                            .is_some_and(|o| o.auto_accept && o.state == OUT_OUTSTANDING);
                    if auto {
                        match self.accept_claim(&c.id, &c.claimant, now) {
                            Ok(()) | Err(NodeError::Refused(_)) => {}
                            Err(e) => return Err(e),
                        }
                    }
                }
                CLAIM_ANSWERED => self.enqueue_answer(&c)?,
                CLAIM_DELIVERED => self.adopt_enroll_group(&c, now)?,
                CLAIM_WELCOMED => {
                    let owed =
                        self.host
                            .engine
                            .outstanding_sent_welcomes()?
                            .iter()
                            .any(|(_, m)| {
                                matches!(&m.envelope, TransportEnvelope::Welcome { recipient }
                                if recipient.as_slice() == c.claimant)
                            });
                    if !owed && let Some(g) = c.group_id.clone() {
                        self.enroll_welcome_delivered(&g, &c.claimant, now)?;
                    }
                }
                _ => {}
            }
        }
        for a in self.db.asked_again_all()? {
            if a.waiting.is_some() {
                self.asked_again_by_both(&a.npub, now)?;
            }
        }
        // what an enrollment established just before a crash leaves behind;
        // a contact that is to be made again is not met by the one there is
        let met: BTreeSet<Npub> = self
            .db
            .invite_ins()?
            .into_iter()
            .filter(|r| (r.state == IN_REQUESTED || r.state == IN_ACK) && !r.again)
            .map(|r| r.inviter)
            .chain(
                self.db
                    .claims()?
                    .into_iter()
                    .filter(|c| c.state == CLAIM_PENDING)
                    .map(|c| c.claimant),
            )
            .collect();
        for npub in met {
            self.settle_crossed(&npub, now)?;
        }
        self.check_enrollment_close(now)?;
        self.refresh_enroll_wake()
    }

    // ---------------------------------------------------------------- SAS

    /// The 6-digit SAS of the enrollment with `npub` (ADR-005 step 9), on
    /// both sides once the peer is a contact.
    pub fn enrollment_sas(&self, npub: &Npub) -> Result<Option<String>> {
        let Some(p) = self.db.peer_lanes()?.into_iter().find(|p| p.npub == *npub) else {
            return Ok(None);
        };
        let (Some(id), Some(inviter)) = (p.invite_id, p.inviter) else {
            return Ok(None);
        };
        let Ok(card) = ContactCard::decode(&p.card) else {
            return Ok(None);
        };
        let mine = self.dest(p.local_id)?.hash;
        let theirs = card_remote(&card).hash();
        let code = if inviter == self.npub {
            sas_code(&id, &self.npub, npub, &mine, &theirs, &p.client_key)
        } else {
            sas_code(
                &id,
                npub,
                &self.npub,
                &theirs,
                &mine,
                &x25519_public(&p.credential),
            )
        };
        Ok(Some(format!("{code:06}")))
    }
}

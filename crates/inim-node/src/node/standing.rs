//! A request of a contact (patch D10): what it says about the contact I hold.
//!
//! A node asks nothing of a person it holds as a contact, or has accepted;
//! and a card is signed by the same clock as a request. So a request later
//! than the card I hold shows that its sender has me no more: it gave the
//! enrollment up before it was finished ([`Standing::GivenUp`]: the half-made
//! contact goes and the request is taken, for both had agreed), or lost the
//! contact later, by a new device or by removing me ([`Standing::LostMe`]: it
//! asks to be added again, and I decide). One not later than the card is an
//! old copy ([`Standing::Met`]). Rule of the first expert, 2026-12-23.
//!
//! Since Phase 5 patch P5.5 a person may ask a contact all the same, when it
//! says so itself (`again`): it thinks that the other has it no more. For the
//! other, if that is not so, it is the same question.
//!
//! Its two exceptions are taken care of where they arise. My card in an
//! answer is not older than my own open request to, or search for, that
//! person ([`Node::answer_time`]); and a request is neither renewed nor
//! rebuilt for a lane migration while the person asked is a contact, unless
//! it was asked `again`.

use inim_mls::cgka_traits::engine::CgkaEngine;
use inim_mls::cgka_traits::types::GroupId;
use inim_transport_api::LocalId;
use inim_wire::contact::{ContactCard, EnrollReq, EnrollResp, EnrollResult, request_hash};
use zeroize::Zeroizing;

use super::dests::card_remote;
use super::enroll::{
    CLAIM_ACCEPTED, CLAIM_DELIVERED, CLAIM_FAILED, CLAIM_PENDING, CLAIM_WELCOMED, IN_ACCEPTED,
    OUT_OUTSTANDING, REPLACED, later_than, refused,
};
use super::{Node, NodeEvent};
use crate::db::{AskedAgain, AskedAgainRow, ClaimRow, Db};
use crate::{NodeError, Npub, Result};

/// A search is no proof by itself when its sender asked me another way
/// before: it may still wait for that answer. So one that meets such an
/// enrollment just begun (seconds) lets it go on.
const HALF_MADE_S: u64 = 120;

/// What a request of a person says about the contact I hold of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Standing {
    /// It is no contact.
    New,
    /// The enrollment that made it one is not finished, and it gave it up.
    GivenUp,
    /// It was a contact and has lost me: it asks to be added again.
    LostMe,
    /// The request is older than the contact, or decided.
    Met,
}

impl Node {
    /// A request of `npub` written at `asked_at` that came to an invitation
    /// or a link of mine.
    pub(super) fn standing(&self, npub: &Npub, asked_at: u64) -> Result<Standing> {
        self.standing_of(npub, asked_at, None)
    }

    /// The same for one from my box, at `now_s`: see [`HALF_MADE_S`]; and
    /// one that made its way back after the contact was made asks nothing.
    pub(super) fn standing_in_box(
        &self,
        npub: &Npub,
        asked_at: u64,
        now_s: u64,
    ) -> Result<Standing> {
        self.standing_of(npub, asked_at, Some(now_s))
    }

    fn standing_of(&self, npub: &Npub, asked_at: u64, boxed: Option<u64>) -> Result<Standing> {
        if !self.db.is_active_peer(npub)? {
            return Ok(Standing::New);
        }
        let Some(p) = self.db.peer_lanes()?.into_iter().find(|p| p.npub == *npub) else {
            return Ok(Standing::Met);
        };
        let known = self.last_signed(npub)?;
        let decided = self.db.asked_again(npub)?.map_or(0, |r| r.created_at);
        if asked_at <= known.max(decided) {
            return Ok(Standing::Met);
        }
        let placed = self.db.placed_at(npub)?.unwrap_or(0);
        // It asked me, and may have begun to look for me beside that.
        let beside = boxed.filter(|_| p.inviter == Some(self.npub));
        if p.invite_id.is_some() && !self.enrolled(npub)? {
            return Ok(match beside {
                Some(now_s) if now_s < placed + HALF_MADE_S => Standing::Met,
                _ => Standing::GivenUp,
            });
        }
        // Then, and with a contact by an offer (patch C2), made without a
        // word between us two, only one written after we met counts.
        let after_we_met = asked_at > placed;
        Ok(
            if after_we_met || (beside.is_none() && p.invite_id.is_some()) {
                Standing::LostMe
            } else {
                Standing::Met
            },
        )
    }

    /// When the contact `npub` last signed something for the contact (s): its
    /// card, or the request of its that I accepted (one renewed keeps its
    /// card).
    pub(super) fn last_signed(&self, npub: &Npub) -> Result<u64> {
        let Some(p) = self.db.peer_lanes()?.into_iter().find(|p| p.npub == *npub) else {
            return Ok(0);
        };
        let card = ContactCard::decode(&p.card).map_err(|e| refused(&e))?;
        let mut t = card.created_at;
        if let Some(id) = p.invite_id
            && p.inviter == Some(self.npub)
            && let Some(c) = self.db.claim(&id, npub)?
            && let Ok(r) = EnrollReq::decode(&c.request)
        {
            t = t.max(r.created_at);
        }
        Ok(t)
    }

    /// The time of the last request, search or answer I signed for `npub`
    /// (s).
    pub(super) fn last_signed_for(&self, npub: &Npub) -> Result<Option<u64>> {
        let mut all: Vec<u64> = Vec::new();
        for r in self.db.invite_ins()? {
            if r.inviter == *npub
                && let Ok(q) = EnrollReq::decode(&r.request)
            {
                all.push(q.created_at);
            }
        }
        for c in self.db.claims()? {
            if c.claimant == *npub
                && let Some(b) = &c.response
                && let Ok(r) = EnrollResp::decode(b)
                && let EnrollResult::Accepted(card) = r.result
            {
                all.push(card.created_at);
            }
        }
        for s in self.db.searches()? {
            if s.npub == *npub {
                all.push(s.created_at);
            }
        }
        Ok(all.into_iter().max())
    }

    /// The time of my card in an answer to `npub` (ms): now, but not before
    /// a request of mine to it, whose time may be a second ahead
    /// ([`later_than`]): else that would read as written after I accepted.
    pub(super) fn answer_time(&self, npub: &Npub, now: u64) -> Result<u64> {
        let last = self.last_signed_for(npub)?;
        // just that second
        let not_before = later_than(last, now / 1000) - 1;
        Ok(now.max(not_before * 1000))
    }

    /// The contact `npub` made by an enrollment that was not finished goes,
    /// for the other side gave it up, and a new one begins. A group made for
    /// it that nobody wrote to goes too: the other side never joined it.
    pub(super) fn drop_half_made(&mut self, npub: &Npub, now: u64) -> Result<()> {
        // what the engine still owes it goes out again once it is placed
        self.drop_frames_to(npub);
        for c in self.db.claims()? {
            let half =
                [CLAIM_ACCEPTED, CLAIM_DELIVERED, CLAIM_WELCOMED].contains(&c.state.as_str());
            if c.claimant == *npub && half {
                self.roll_back_claim(&c, REPLACED, now)?;
                self.forget_unused_group(&c)?;
                self.bump("enroll_given_up");
            }
        }
        for r in self.db.invite_ins()? {
            if r.inviter != *npub || r.state != IN_ACCEPTED {
                continue;
            }
            let hash = self
                .db
                .peer_lanes()?
                .into_iter()
                .find(|p| p.npub == *npub)
                .and_then(|p| ContactCard::decode(&p.card).ok())
                .map(|c| card_remote(&c).hash());
            self.db.tx(|c| Db::delete_contact(c, npub))?;
            if let Some(d) = self.dest_of.remove(npub) {
                self.by_dest.remove(&d);
            }
            self.lane_of.remove(npub);
            self.end_request(&r, Some(REPLACED), now)?;
            if let Some(h) = hash {
                self.emit_clear(r.local_id, h);
            }
            self.bump("enroll_given_up");
        }
        Ok(())
    }

    /// `npub`, whose access I have just revoked, was a contact by an
    /// enrollment that is not finished: that ends too. Else an answer or a
    /// group would still go out for a contact that is none, and its Welcome
    /// again with the next enrollment, to a KeyPackage that is gone.
    pub(super) fn end_unfinished(&mut self, npub: &Npub, now: u64) -> Result<()> {
        for c in self.db.claims()? {
            let half =
                [CLAIM_ACCEPTED, CLAIM_DELIVERED, CLAIM_WELCOMED].contains(&c.state.as_str());
            if c.claimant != *npub || !half {
                continue;
            }
            self.db.tx(|tx| {
                Db::update_claim(
                    tx,
                    &ClaimRow {
                        state: CLAIM_FAILED.into(),
                        ..c.clone()
                    },
                    now / 1000,
                )
            })?;
            self.forget_unused_group(&c)?;
            if let Some(d) = self.claim_dest(&c)?
                && let Ok(req) = EnrollReq::decode(&c.request)
            {
                let h = card_remote(&req.card).hash();
                if let Some(f) = c.resp_frame {
                    let pk = self.pair_key(d, h);
                    self.elink.remove(&pk, &f);
                }
                if self.open_dests.contains(&d) {
                    self.release_remote(d, h)?;
                }
            }
            if c.link {
                self.link_queue_changed(&c.id, now)?;
            }
            self.bump("enroll_unfinished_ended");
        }
        for r in self.db.invite_ins()? {
            if r.inviter == *npub && r.state == IN_ACCEPTED {
                self.end_request(&r, Some("revoked"), now)?;
                self.bump("enroll_unfinished_ended");
            }
        }
        self.check_enrollment_close(now)
    }

    fn forget_unused_group(&mut self, c: &ClaimRow) -> Result<()> {
        let Some(g) = &c.group_id else {
            return Ok(());
        };
        if !self.db.messages(g)?.is_empty() {
            return Ok(());
        }
        self.host
            .engine
            .forget_group_local(&GroupId::new(g.clone()))?;
        self.bump("enroll_group_forgotten");
        Ok(())
    }

    // ------------------------------------------------- groups shared before

    /// The live groups I share with `npub`.
    pub(super) fn groups_shared(&self, npub: &Npub) -> Result<Vec<Vec<u8>>> {
        let mut out = Vec::new();
        for g in self.live_groups()? {
            let in_it = self
                .host
                .engine
                .members(&GroupId::new(g.clone()))
                .is_ok_and(|ms| ms.iter().any(|m| m.id.as_slice() == npub));
            if in_it {
                out.push(g);
            }
        }
        Ok(out)
    }

    // -------------------------------------------- asked again, not by a box

    /// Whether the waiting request of a contact that lost me is `body`.
    pub(super) fn asks_again_already(&self, npub: &Npub, body: &[u8]) -> Result<bool> {
        Ok(self
            .db
            .asked_again(npub)?
            .and_then(|r| r.waiting)
            .is_some_and(|w| request_hash(&w.request) == request_hash(body)))
    }

    /// A contact that lost me asks again at `dest`, a link's (`link`) or the
    /// enrollment Destination: its request waits for my decision, in the
    /// place of an earlier one. Nothing changes for the contact until then.
    pub(super) fn ask_again(
        &mut self,
        dest: LocalId,
        link: bool,
        req: &EnrollReq,
        body: &[u8],
        now: u64,
    ) -> Result<()> {
        let npub = req.card.npub;
        let earlier = self.db.asked_again(&npub)?;
        self.db.tx(|c| {
            if let Some(w) = earlier.as_ref().and_then(|e| e.waiting.as_ref()) {
                Db::forget_request(c, &w.id, &npub)?;
            }
            Db::put_asked_again(
                c,
                &AskedAgainRow {
                    npub,
                    created_at: req.created_at,
                    waiting: Some(AskedAgain {
                        link,
                        id: req.id,
                        request: Zeroizing::new(body.to_vec()),
                    }),
                    received_at: now / 1000,
                },
            )
        })?;
        if let Some(e) = earlier {
            self.release_asked_again(&e)?;
        }
        self.bump("enroll_asks_again");
        self.emit_credential(dest, card_remote(&req.card), req.kab_priv);
        if self.wanted_again(&npub)? {
            // nobody has to be asked: see `asked_again_by_both`
            self.refresh_enroll_wake()
        } else {
            self.tell_asked_again(link, &req.id, &npub, now)
        }
    }

    fn tell_asked_again(&mut self, link: bool, id: &[u8; 16], npub: &Npub, now: u64) -> Result<()> {
        if link {
            self.link_queue_changed(id, now)
        } else {
            self.tell(NodeEvent::EnrollRequest {
                id: *id,
                npub: *npub,
            });
            self.refresh_enroll_wake()
        }
    }

    /// Whether I agreed that `npub`, a contact, is made one again: my open
    /// request to it, or my search for it, says so (Phase 5 patch P5.5).
    pub(super) fn wanted_again(&self, npub: &Npub) -> Result<bool> {
        Ok(self.open_request(npub)?.is_some_and(|r| r.again)
            || self.db.open_search(npub)?.is_some_and(|s| s.again))
    }

    /// A contact that lost me asks to be added again: if I asked it the same,
    /// that is no question any more. If its request cannot be accepted by
    /// itself, it waits for me as any other.
    pub(super) fn asked_again_by_both(&mut self, npub: &Npub, now: u64) -> Result<()> {
        if !self.wanted_again(npub)? {
            return Ok(());
        }
        match self.accept_asked_again(npub, now) {
            Ok(()) => {
                self.bump("enroll_consented");
                Ok(())
            }
            Err(NodeError::Refused(_)) => {
                match self.db.asked_again(npub)?.and_then(|r| r.waiting) {
                    Some(w) => self.tell_asked_again(w.link, &w.id, npub, now),
                    None => Ok(()),
                }
            }
            Err(e) => Err(e),
        }
    }

    /// The Destination a waiting request came to, while it is there.
    fn asked_again_dest(&self, w: &AskedAgain) -> Result<Option<LocalId>> {
        Ok(if w.link {
            self.db.link(&w.id)?.and_then(|l| l.local_id)
        } else {
            self.db.invite_out(&w.id)?.and_then(|o| o.local_id)
        })
    }

    /// The credential an ended request's answer would have needed, unless
    /// another request between the two needs it. Called with the new state
    /// stored.
    fn release_asked_again(&mut self, r: &AskedAgainRow) -> Result<()> {
        if let Some(w) = &r.waiting
            && let Some(d) = self.asked_again_dest(w)?
            && self.open_dests.contains(&d)
            && let Ok(req) = EnrollReq::decode(&w.request)
        {
            self.release_remote(d, card_remote(&req.card).hash())?;
        }
        Ok(())
    }

    /// The waiting request of `npub` is over: rejected, met, or its link or
    /// invitation ended. Neither it nor an older one asks again.
    pub(super) fn end_asked_again(&mut self, npub: &Npub, now: u64) -> Result<bool> {
        let Some(r) = self.db.asked_again(npub)?.filter(|r| r.waiting.is_some()) else {
            return Ok(false);
        };
        self.db.tx(|c| {
            if let Some(w) = &r.waiting {
                Db::forget_request(c, &w.id, npub)?;
            }
            Db::put_asked_again(
                c,
                &AskedAgainRow {
                    waiting: None,
                    ..r.clone()
                },
            )
        })?;
        self.release_asked_again(&r)?;
        if let Some(w) = r.waiting.filter(|w| w.link) {
            self.link_queue_changed(&w.id, now)?;
        }
        Ok(true)
    }

    /// No request of the contact `npub` written at or before `t` asks again:
    /// I refused one of that time.
    pub(super) fn refuse_asked_until(&mut self, npub: &Npub, t: u64, now: u64) -> Result<()> {
        self.end_asked_again(npub, now)?;
        let before = self.db.asked_again(npub)?.map_or(0, |r| r.created_at);
        self.db.tx(|c| {
            Db::put_asked_again(
                c,
                &AskedAgainRow {
                    npub: *npub,
                    created_at: t.max(before),
                    waiting: None,
                    received_at: now / 1000,
                },
            )
        })
    }

    /// Requests of lost contacts whose invitation or link can answer them no
    /// more.
    pub(super) fn sweep_asked_again(&mut self, now: u64) -> Result<()> {
        for r in self.db.asked_again_all()? {
            let Some(w) = &r.waiting else { continue };
            let dead = if w.link {
                self.asked_again_dest(w)?.is_none()
                    || now / 1000 > r.received_at + super::links::LINK_REQUEST_S
            } else {
                !self
                    .db
                    .invite_out(&w.id)?
                    .is_some_and(|o| o.state == OUT_OUTSTANDING && now / 1000 <= o.expires_at)
            };
            if dead {
                self.end_asked_again(&r.npub, now)?;
                self.bump("enroll_asks_again_over");
            }
        }
        Ok(())
    }

    /// Accepts the waiting request of a contact that lost me: its old access
    /// is revoked and its conversation closed first, in the order of §7.9 B,
    /// then the request is taken as any other. After a crash in between the
    /// request still waits.
    pub(super) fn accept_asked_again(&mut self, npub: &Npub, now: u64) -> Result<()> {
        let none = || NodeError::Refused("no_pending_request");
        self.sweep_asked_again(now)?;
        let w = self
            .db
            .asked_again(npub)?
            .and_then(|r| r.waiting)
            .ok_or_else(none)?;
        let dest = self.asked_again_dest(&w)?.ok_or_else(none)?;
        let req = EnrollReq::decode(&w.request).map_err(|e| refused(&e))?;
        if self.db.is_blocked(npub)? {
            return Err(NodeError::Refused("blocked"));
        }
        if let Err(why) = self.validate_key_package(npub, req.key_package.clone(), now) {
            self.end_asked_again(npub, now)?;
            self.bump("enroll_kp_invalid");
            return Err(NodeError::Refused(why));
        }
        if self.db.is_active_peer(npub)? {
            self.revoke_and(npub, true, now)?;
            self.bump("enroll_old_contact_revoked");
            self.hit(super::CrashPoint::AgainAfterOldRevoked)?;
        }
        self.db.tx(|c| {
            Db::delete_claim(c, w.link, &w.id, npub)?;
            Db::insert_claim(
                c,
                &ClaimRow {
                    link: w.link,
                    id: w.id,
                    claimant: *npub,
                    request: w.request.to_vec(),
                    state: CLAIM_PENDING.into(),
                    response: None,
                    resp_frame: None,
                    lane_id: None,
                    wait_version: None,
                    group_id: None,
                    received_at: now / 1000,
                },
                now / 1000,
            )?;
            Db::delete_asked_again(c, npub)
        })?;
        self.emit_credential(dest, card_remote(&req.card), req.kab_priv);
        self.accept_claim(&w.id, npub, now)
    }

    /// Everything that waits for a decision about `npub`: when it was
    /// written, and whether it lay in my box.
    pub(super) fn waiting_of(&self, npub: &Npub) -> Result<Vec<Waiting>> {
        let mut out = Vec::new();
        for c in self.db.claims()? {
            if c.claimant == *npub && c.state == CLAIM_PENDING {
                let t = EnrollReq::decode(&c.request).map_or(0, |r| r.created_at);
                out.push(Waiting::Claim(t, Box::new(c)));
            }
        }
        for x in self.db.box_requests()? {
            if x.npub == *npub && x.request.is_some() {
                out.push(Waiting::InBox(x.created_at, x.id));
            }
        }
        if let Some(r) = self.db.asked_again(npub)?
            && r.waiting.is_some()
        {
            out.push(Waiting::Again(r.created_at));
        }
        Ok(out)
    }
}

/// A request that waits for my decision, with its time.
pub(super) enum Waiting {
    Claim(u64, Box<ClaimRow>),
    InBox(u64, [u8; 16]),
    Again(u64),
}

//! Transport offers between members of a group who cannot reach each other
//! (Phase 4 WP4 patch C2; spec §6.6 Tier A, ADR-005
//! `inim.transport.offer.v1`).
//!
//! When I see in a group a member I cannot reach (no contact, no Phase 3
//! peer), I place it in a lane, make a private credential for its lane and
//! send, in that group, an offer `to` it with the credential's public half
//! (`k`, for its lane's client list) and my card for the lane I placed it
//! in. Its offer to me does the same the other way. When both are there and
//! its offer is accepted (policy `auto`, or the user's approval under
//! `ask`; `never` sends and takes none), one transaction makes it a peer of
//! the lane — its key on my client list, its card's statics on my
//! allowlist, my credential for its lane — and what waited for it goes out.
//!
//! An offer reaches its target even when the sender cannot reach it yet: a
//! member that reaches both, on seeing an offer from Y to M, relays to M the
//! `EVENT`s Y sent it lately — the offer's among them (the engine's message
//! id is not the frame's, so the frame is found by its sender) — each once
//! (spec §6.6 step 2; only on an offer, only to its `to`: the general
//! forwarding of §6.8 is not part of Phase 4). A relay lives in
//! memory, so an offer not answered is sent again (10 min, doubling, at
//! most a day) while we share a group; a member that offers again after it
//! is my peer has not got mine, and gets it again.
//!
//! An offer unanswered [`OFFER_LIFETIME_S`] after the first one expires
//! (patch C2b): its row goes with the lane slot and the key, and the member
//! gets no new offer from me (`group_offer_expired`) until a fresh one is
//! due — its own offer reached me, or the user accepted its held offer. Its
//! side may then hold my expired offer and accept it late: so a peer met by
//! offers that offers another key, with a newer card, replaces the key and
//! card I hold for it.

use std::collections::BTreeSet;

use inim_i2cp::keys::x25519_public;
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::cgka_traits::engine::CgkaEngine;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_mls::cgka_traits::types::GroupId;
use inim_wire::contact::{ContactCard, D_TAG_OFFER, Offer};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::dests::card_remote;
use super::enroll::refused;
use super::{CrashPoint, Node, NodeEvent, npub_of, random32};
use crate::db::{Db, OfferInRow, OfferOutRow, OfferPolicy, PeerLaneRow};
use crate::profile::INIM_APP_KIND;
use crate::{NodeError, Npub, Result};

/// First wait before an unanswered offer goes out again (seconds); it
/// doubles up to [`OFFER_RETRY_CAP_S`].
pub const OFFER_RETRY_S: u64 = 600;
pub const OFFER_RETRY_CAP_S: u64 = 86_400;
/// The least time between two answers to a peer's repeated offers (seconds):
/// below [`OFFER_RETRY_S`], so that each of its own repeats gets one.
const OFFER_ANSWER_S: u64 = 300;
/// A peer heard on its lane this lately has my offer (`answer_repeat`).
const HEARD_LATELY_MS: u64 = 60_000;
/// An offer unanswered this long after the first one expires (seconds; a
/// link request's lifetime, spec §6.5): its lane slot and key are freed and
/// the member gets no new offer until a fresh offer is due (patch C2b).
pub const OFFER_LIFETIME_S: u64 = 14 * 86_400;

/// Group `EVENT`s held for relays, and for how long.
const RECENT_EVENTS: usize = 128;
const RECENT_EVENT_MS: u64 = 600_000;

/// A group `EVENT` received lately (for relays).
#[derive(Debug)]
pub(super) struct RecentEvent {
    at: u64,
    frame: [u8; 16],
    body: Vec<u8>,
    from: Option<Npub>,
}

const PENDING: &str = "pending";
const ACCEPTED: &str = "accepted";
const REFUSED: &str = "refused";

/// The signature randomness of the card in an offer, fixed by its key and
/// time, so that an offer rebuilt after a crash has the same app event id.
fn card_aux(key: &[u8; 32], t: u64) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"INIM/offer-card-aux/v1");
    h.update(key);
    h.update(t.to_be_bytes());
    h.finalize().into()
}

impl Node {
    // ------------------------------------------------------------ policy

    /// The offer policy (`ask` until set).
    pub fn offer_policy(&self) -> Result<OfferPolicy> {
        self.db.offer_policy()
    }

    /// Sets the offer policy. To `auto`: the held offers are taken; from
    /// `never`: the groups are looked through for members to offer to.
    pub fn set_offer_policy(&mut self, p: OfferPolicy, now: u64) -> Result<()> {
        self.begin(now)?;
        let before = self.db.offer_policy()?;
        self.db.set_offer_policy(p, now / 1000)?;
        if p == OfferPolicy::Auto {
            for i in self.db.offers_in()? {
                if i.state == PENDING {
                    self.accept_offer_inner(&i.npub, now)?;
                }
            }
        }
        if before == OfferPolicy::Never && p != OfferPolicy::Never {
            for g in self.host.storage.list_groups()? {
                self.roster_due.insert(g.as_slice().to_vec());
            }
        }
        self.refresh_enroll_wake()?;
        self.pump(now)
    }

    /// The offers held for the user's approval: (member, group).
    pub fn pending_offers(&self) -> Result<Vec<(Npub, Vec<u8>)>> {
        Ok(self
            .db
            .offers_in()?
            .into_iter()
            .filter(|i| i.state == PENDING)
            .map(|i| (i.npub, i.group_id))
            .collect())
    }

    /// The user approves a held offer.
    pub fn accept_offer(&mut self, npub: &Npub, now: u64) -> Result<()> {
        self.begin(now)?;
        match self.db.offer_in(npub)? {
            Some(i) if i.state == PENDING => {}
            _ => return Err(NodeError::Refused("no_such_offer")),
        }
        self.accept_offer_inner(npub, now)?;
        self.refresh_enroll_wake()?;
        self.pump(now)
    }

    fn accept_offer_inner(&mut self, npub: &Npub, now: u64) -> Result<()> {
        let Some(i) = self.db.offer_in(npub)? else {
            return Ok(());
        };
        self.db.tx(|c| {
            Db::put_offer_in(
                c,
                &OfferInRow {
                    state: ACCEPTED.into(),
                    ..i.clone()
                },
                now / 1000,
            )
        })?;
        self.bump("offer_accepted");
        if self.db.offer_out(npub)?.is_none() {
            self.send_new_offer(npub, &i.group_id, now)?;
        }
        self.try_complete(npub, now)
    }

    /// The user refuses a held offer: the member gets no offer from me and
    /// its offers are dropped from now on.
    pub fn refuse_offer(&mut self, npub: &Npub, now: u64) -> Result<()> {
        self.begin(now)?;
        let Some(i) = self.db.offer_in(npub)? else {
            return Err(NodeError::Refused("no_such_offer"));
        };
        if i.state != PENDING {
            return Err(NodeError::Refused("no_such_offer"));
        }
        self.db.tx(|c| {
            Db::put_offer_in(
                c,
                &OfferInRow {
                    state: REFUSED.into(),
                    ..i.clone()
                },
                now / 1000,
            )?;
            Db::delete_offer_out(c, npub)
        })?;
        self.bump("offer_refused");
        self.sync_lanes(now)?;
        self.refresh_enroll_wake()?;
        self.pump(now)
    }

    // ------------------------------------------------------------- sending

    /// Offers to every member of `group` I cannot reach and have not
    /// offered to yet.
    pub(super) fn offer_scan(&mut self, group: &[u8], now: u64) -> Result<()> {
        if self.db.offer_policy()? == OfferPolicy::Never {
            return Ok(());
        }
        let Ok(members) = self.host.engine.members(&GroupId::new(group.to_vec())) else {
            return Ok(());
        };
        let npubs: Vec<Npub> = members.iter().filter_map(|m| npub_of(&m.id)).collect();
        if !npubs.contains(&self.npub) {
            return Ok(());
        }
        for m in npubs {
            if m == self.npub || self.dest_of.contains_key(&m) || self.no_offer_to(&m)? {
                continue;
            }
            if self.db.offer_out(&m)?.is_some() {
                continue;
            }
            self.send_new_offer(&m, group, now)?;
        }
        Ok(())
    }

    /// Whether `npub` gets no offer from me: blocked, revoked, its offer
    /// refused by the user, or my offer to it expired unanswered.
    fn no_offer_to(&self, npub: &Npub) -> Result<bool> {
        Ok(self.db.is_blocked(npub)?
            || self.db.revocations()?.iter().any(|r| r.npub == *npub)
            || self.db.offer_expired(npub)?
            || self.db.offer_in(npub)?.is_some_and(|i| i.state == REFUSED))
    }

    /// Places `npub` in a lane, stores my offer, sends it in `group`.
    fn send_new_offer(&mut self, npub: &Npub, group: &[u8], now: u64) -> Result<()> {
        let placement = match self.place() {
            Ok(p) => p,
            Err(NodeError::Refused("lanes_full")) => {
                self.bump("offer_lanes_full");
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let key = Zeroizing::new(random32());
        let t = now / 1000;
        let row = OfferOutRow {
            npub: *npub,
            group_id: group.to_vec(),
            local_id: 0,
            key,
            sent_at: t,
            attempts: 1,
            next_at: t + OFFER_RETRY_S,
            created_at: t,
        };
        let (lane, new) = self.db.tx(|c| {
            let (lane, new) = Node::placed_lane(c, &placement, now)?;
            Db::put_offer_out(
                c,
                &OfferOutRow {
                    local_id: lane,
                    ..row.clone()
                },
            )?;
            // a fresh offer: an expired one no longer holds it back
            Db::delete_offer_expired(c, npub)?;
            Ok((lane, new))
        })?;
        self.reload_dests()?;
        if new {
            self.emit_full(lane)?;
        }
        self.bump("offer_new");
        self.hit(CrashPoint::OfferAfterPersisted)?;
        let o = OfferOutRow {
            local_id: lane,
            ..row
        };
        self.send_offer_message(&o, now)?;
        // its resend (an offer made inside a pump arms no timer otherwise)
        self.refresh_enroll_wake()
    }

    /// The app event of my offer `o` (deterministic: the same row and
    /// `sent_at` give the same event).
    fn offer_event(&self, o: &OfferOutRow) -> Result<MarmotAppEvent> {
        let keys = self.dest(o.local_id)?.keys.clone();
        let card = self.card_with_aux(&keys, o.sent_at, &card_aux(&o.key, o.sent_at))?;
        let offer = Offer {
            to: o.npub,
            key: x25519_public(&o.key),
            card,
        };
        let content = offer.to_content().map_err(|e| refused(&e))?;
        Ok(MarmotAppEvent::new(
            hex::encode(self.npub),
            o.sent_at,
            INIM_APP_KIND,
            vec![vec!["d".into(), D_TAG_OFFER.into()]],
            content,
        ))
    }

    pub(super) fn send_offer_message(&mut self, o: &OfferOutRow, now: u64) -> Result<()> {
        let ev = self.offer_event(o)?;
        self.send_app_event(&o.group_id, &ev, now)?;
        self.bump("offer_sent");
        Ok(())
    }

    /// A card of mine for a peer met in a group (a migration's new card, or
    /// my offer once more): an offer with my existing credential's public
    /// half, in a group we share. Whether one went out.
    pub(super) fn offer_card_to_peer(
        &mut self,
        p: &PeerLaneRow,
        card: ContactCard,
        now: u64,
    ) -> Result<bool> {
        let Some(group) = self.shared_group(&p.npub, None)? else {
            return Ok(false);
        };
        let offer = Offer {
            to: p.npub,
            key: x25519_public(&p.credential),
            card,
        };
        let content = offer.to_content().map_err(|e| refused(&e))?;
        let ev = MarmotAppEvent::new(
            hex::encode(self.npub),
            now / 1000,
            INIM_APP_KIND,
            vec![vec!["d".into(), D_TAG_OFFER.into()]],
            content,
        );
        self.send_app_event(&group, &ev, now)?;
        self.bump("offer_sent");
        Ok(true)
    }

    /// A group of mine that `npub` is a member of (`prefer` first).
    fn shared_group(&self, npub: &Npub, prefer: Option<&[u8]>) -> Result<Option<Vec<u8>>> {
        let has = |g: &[u8]| {
            self.host
                .engine
                .members(&GroupId::new(g.to_vec()))
                .is_ok_and(|ms| {
                    let ids: BTreeSet<Option<Npub>> = ms.iter().map(|m| npub_of(&m.id)).collect();
                    ids.contains(&Some(*npub)) && ids.contains(&Some(self.npub))
                })
        };
        if let Some(g) = prefer
            && has(g)
        {
            return Ok(Some(g.to_vec()));
        }
        for g in self.host.storage.list_groups()? {
            if has(g.as_slice()) {
                return Ok(Some(g.as_slice().to_vec()));
            }
        }
        Ok(None)
    }

    // ----------------------------------------------------------- receiving

    /// An offer from `author` in `group` (queued in `app_inbox`).
    pub(super) fn on_offer(
        &mut self,
        group: &[u8],
        author: Npub,
        content: &str,
        now: u64,
    ) -> Result<()> {
        let o = Offer::from_content(content);
        self.payload_of(author, o.as_ref().err(), now)?;
        let Ok(o) = o else {
            self.bump("offer_invalid");
            return Ok(());
        };
        if o.to != self.npub || author == self.npub {
            // another member's: relayed from the frame, if at all
            self.bump("offer_not_for_me");
            return Ok(());
        }
        if o.card.npub != author {
            self.bump("offer_wrong_npub");
            return Ok(());
        }
        if o.verify().is_err() || o.card.check_time(now / 1000).is_err() {
            self.bump("offer_invalid");
            return Ok(());
        }
        if self.db.is_blocked(&author)? {
            self.bump("offer_blocked");
            return Ok(());
        }
        if let Some(p) = self.peer_lane(&author)? {
            // A peer offers again: a newer card with the key I hold for it
            // is a migration; otherwise it has not got my offer.
            if o.key != p.client_key {
                if p.invite_id.is_none() {
                    // met by offers: my expired offer was accepted late
                    // here, and it made a fresh one (patch C2b)
                    return self.replace_offer_key(&p, &o, now);
                }
                self.bump("offer_known");
                return Ok(());
            }
            if !self.apply_card(&p, &o.card, now)? {
                self.answer_repeat(&p, group, now)?;
            }
            return Ok(());
        }
        if self.dest_of.contains_key(&author) {
            self.bump("offer_known");
            return Ok(());
        }
        if self.db.revocations()?.iter().any(|r| r.npub == author) {
            self.bump("offer_revoked");
            return Ok(());
        }
        let policy = self.db.offer_policy()?;
        if policy == OfferPolicy::Never {
            self.bump("offer_refused_policy");
            return Ok(());
        }
        let before = self.db.offer_in(&author)?;
        if before.as_ref().is_some_and(|i| i.state == REFUSED) {
            self.bump("offer_refused_before");
            return Ok(());
        }
        if self.dests.values().any(|d| {
            d.keys
                .x25519_ls_key()
                .is_some_and(|k| x25519_public(k) == o.key)
        }) {
            self.bump("offer_bad_key");
            return Ok(());
        }
        if self.db.lane_key_in_use(&o.key, &author)? {
            self.bump("offer_key_in_use");
            return Ok(());
        }
        let hash = card_remote(&o.card).hash();
        if self.dests.values().any(|d| d.hash == hash) {
            self.bump("offer_own_dest");
            return Ok(());
        }
        if self.db.npub_of_dest(&hash)?.is_some() {
            self.bump("offer_dest_in_use");
            return Ok(());
        }
        let state = match (&before, policy) {
            (Some(i), _) if i.state == ACCEPTED => ACCEPTED,
            (_, OfferPolicy::Auto) => ACCEPTED,
            _ => PENDING,
        };
        let row = OfferInRow {
            npub: author,
            group_id: group.to_vec(),
            key: o.key,
            card: o.card.encode().map_err(|e| refused(&e))?,
            state: state.into(),
        };
        self.db.tx(|c| Db::put_offer_in(c, &row, now / 1000))?;
        self.bump("offer_received");
        if state == PENDING && before.is_none() {
            self.bump("offer_held");
            self.tell(NodeEvent::OfferRequest {
                group: group.to_vec(),
                npub: author,
            });
        }
        if self.db.offer_out(&author)?.is_none() {
            self.send_new_offer(&author, group, now)?;
        }
        self.try_complete(&author, now)
    }

    /// A peer that offers again has not got my offer: it gets it again. Not
    /// one heard on its lane in the last minute, which reaches a lane of mine
    /// and so has it; and one answer in [`OFFER_ANSWER_S`] at most, for the
    /// time before the first datagram between us. An answer looks like a
    /// repeat to a peer that has my offer already: without these two limits
    /// two peers answered each other's answers with no end.
    fn answer_repeat(&mut self, p: &PeerLaneRow, group: &[u8], now: u64) -> Result<()> {
        if self
            .link
            .heard_after(&p.npub, now.saturating_sub(HEARD_LATELY_MS))
        {
            self.bump("offer_repeat_known");
            return Ok(());
        }
        self.offers_answered
            .retain(|_, at| now.saturating_sub(*at) < OFFER_ANSWER_S * 1000 && *at <= now);
        if self.offers_answered.contains_key(&p.npub) {
            self.bump("offer_repeat_too_soon");
            return Ok(());
        }
        let keys = self.dest(p.local_id)?.keys.clone();
        let card = self.card_for(&keys, now)?;
        let offer = Offer {
            to: p.npub,
            key: x25519_public(&p.credential),
            card,
        };
        let content = offer.to_content().map_err(|e| refused(&e))?;
        let ev = MarmotAppEvent::new(
            hex::encode(self.npub),
            now / 1000,
            INIM_APP_KIND,
            vec![vec!["d".into(), D_TAG_OFFER.into()]],
            content,
        );
        self.send_app_event(group, &ev, now)?;
        self.offers_answered.insert(p.npub, now);
        self.bump("offer_repeat_answered");
        Ok(())
    }

    /// A peer met by offers offers another key: its offer of mine had
    /// expired unanswered and was accepted here late, and it made a fresh
    /// one (the old key's private half is gone). With a newer card and the
    /// checks of a new offer, its key and card replace the ones I hold: one
    /// client-list version (A3), the allowlist when the statics changed (A4),
    /// A6 for the old remote and A5 for the new one when the Destination
    /// changed, and with stream keys A11 and A10 around them.
    fn replace_offer_key(&mut self, p: &PeerLaneRow, o: &Offer, now: u64) -> Result<()> {
        let Ok(old) = ContactCard::decode(&p.card) else {
            return Ok(());
        };
        if o.card.created_at <= old.created_at {
            self.bump("offer_not_newer");
            return Ok(());
        }
        if self.dests.values().any(|d| {
            d.keys
                .x25519_ls_key()
                .is_some_and(|k| x25519_public(k) == o.key)
        }) {
            self.bump("offer_bad_key");
            return Ok(());
        }
        if self.db.lane_key_in_use(&o.key, &p.npub)? {
            self.bump("offer_key_in_use");
            return Ok(());
        }
        let remote = card_remote(&o.card);
        let hash = remote.hash();
        if self.dests.values().any(|d| d.hash == hash) {
            self.bump("offer_own_dest");
            return Ok(());
        }
        if self.db.npub_of_dest(&hash)?.is_some_and(|n| n != p.npub) {
            self.bump("offer_dest_in_use");
            return Ok(());
        }
        let old_hash = card_remote(&old).hash();
        let statics_changed = old.statics != o.card.statics;
        let bytes = o.card.encode().map_err(|e| refused(&e))?;
        let lane = p.local_id;
        self.db.tx(|c| {
            Db::set_peer_card(c, &p.npub, &bytes, &hash)?;
            Db::set_peer_client_key(c, &p.npub, &o.key)?;
            Db::bump_clients(c, lane)?;
            if statics_changed {
                Db::bump_allowlist(c, lane)?;
            }
            Ok(())
        })?;
        self.reload_dests()?;
        if let Some(d) = self.dest_of.insert(p.npub, hash) {
            self.by_dest.remove(&d);
        }
        self.by_dest.insert(hash, p.npub);
        if old_hash != hash {
            let had = self.has_stream_keys(&p.npub)?;
            self.emit_stream_clear(had, lane, old_hash);
        }
        self.emit_clients(lane)?;
        if statics_changed {
            self.emit_allowlist(lane)?;
        }
        if old_hash != hash {
            self.emit_clear(lane, old_hash);
        }
        self.emit_credential(lane, remote, *p.credential);
        self.stream_peer_moved(&p.npub)?;
        self.bump("offer_key_replaced");
        self.tell(NodeEvent::CardUpdated { npub: p.npub });
        let mut w = super::Collect::default();
        self.host.resume(now, &mut w)?;
        self.dispatch(w, now)
    }

    /// Both offers there and the member's accepted: it becomes a peer of
    /// the lane I placed it in.
    fn try_complete(&mut self, npub: &Npub, now: u64) -> Result<()> {
        let (Some(i), Some(o)) = (self.db.offer_in(npub)?, self.db.offer_out(npub)?) else {
            return Ok(());
        };
        if i.state != ACCEPTED {
            return Ok(());
        }
        let Ok(card) = ContactCard::decode(&i.card) else {
            return Ok(());
        };
        let remote = card_remote(&card);
        let hash = remote.hash();
        if self.db.lane_key_in_use(&i.key, npub)? || self.db.npub_of_dest(&hash)?.is_some() {
            self.bump("offer_conflict");
            return Ok(());
        }
        let lane = o.local_id;
        let row = PeerLaneRow {
            npub: *npub,
            local_id: lane,
            card: i.card.clone(),
            client_key: i.key,
            credential: o.key.clone(),
            bootstrap_until: None,
            invite_id: None,
            inviter: None,
        };
        self.db.tx(|c| {
            Db::insert_contact(c, &row, &hash, now / 1000)?;
            Db::bump_clients(c, lane)?;
            Db::bump_allowlist(c, lane)?;
            Db::delete_offer_in(c, npub)?;
            Db::delete_offer_expired(c, npub)?;
            Db::delete_offer_out(c, npub)
        })?;
        self.reload_dests()?;
        self.bump("offer_completed");
        self.hit(CrashPoint::OfferAfterCompleted)?;
        self.emit_clients(lane)?;
        self.emit_allowlist(lane)?;
        self.emit_credential(lane, remote, *o.key);
        self.peer_placed(*npub, hash, lane, now)?;
        self.tell(NodeEvent::OfferCompleted {
            npub: *npub,
            local: lane,
        });
        // I looked for a person I share a group with (patch D10)
        self.box_requests_met(npub)?;
        self.search_met(npub, now)
    }

    // ------------------------------------------------------------- relays

    /// Notes a group `EVENT` as received (`from`: its sender, if known),
    /// for [`Node::relay_offers`]; at most [`RECENT_EVENTS`] for
    /// [`RECENT_EVENT_MS`].
    pub(super) fn remember_event(
        &mut self,
        tid: [u8; 32],
        frame: [u8; 16],
        body: &[u8],
        from: Option<Npub>,
        now: u64,
    ) {
        self.recent_events
            .retain(|_, e| now.saturating_sub(e.at) <= RECENT_EVENT_MS);
        while self.recent_events.len() >= RECENT_EVENTS {
            let Some(oldest) = self
                .recent_events
                .iter()
                .min_by_key(|(_, e)| e.at)
                .map(|(k, _)| *k)
            else {
                break;
            };
            self.recent_events.remove(&oldest);
        }
        self.recent_events.insert(
            tid,
            RecentEvent {
                at: now,
                frame,
                body: body.to_vec(),
                from,
            },
        );
    }

    /// For each offer just projected from `author` to another member I
    /// reach: the frames `author` itself sent me lately go to that member,
    /// each once — the offer's among them, and what else `author` could not
    /// deliver to it (the engine drops what the member holds already). An
    /// offer whose frame is no longer held is not relayed: its sender sends
    /// it again.
    pub(super) fn relay_offers(&mut self) -> Result<()> {
        for (author, to) in std::mem::take(&mut self.relay_candidates) {
            if to == author
                || to == self.npub
                || !self.dest_of.contains_key(&to)
                || self.refused.contains(&to)
            {
                continue;
            }
            let frames: Vec<([u8; 32], [u8; 16], Vec<u8>)> = self
                .recent_events
                .iter()
                .filter(|(tid, e)| e.from == Some(author) && !self.relayed.contains(&(**tid, to)))
                .map(|(tid, e)| (*tid, e.frame, e.body.clone()))
                .collect();
            if frames.is_empty() {
                self.bump("offer_relay_missed");
            }
            for (tid, frame, body) in frames {
                if self.relayed.len() >= 4096 {
                    self.relayed.clear();
                }
                self.relayed.insert((tid, to));
                match self.link.enqueue(
                    to,
                    inim_wire::FrameType::Event,
                    frame,
                    &body,
                    crate::link::What::Relay { id: tid },
                ) {
                    Ok(()) => self.bump("offer_relayed"),
                    Err(e) => self.bump_wire(&e),
                }
            }
        }
        Ok(())
    }

    // --------------------------------------------------- timers, restart

    /// Unanswered offers go out again while we share a group; one to a
    /// member we share no group with any more is dropped; one unanswered
    /// [`OFFER_LIFETIME_S`] after the first expires.
    pub(super) fn offers_tick(&mut self, now: u64) -> Result<()> {
        let now_s = now / 1000;
        let mut ended = false;
        for o in self.db.offers_out()? {
            if o.created_at.saturating_add(OFFER_LIFETIME_S) <= now_s {
                self.db.tx(|c| {
                    Db::delete_offer_out(c, &o.npub)?;
                    Db::put_offer_expired(c, &o.npub, now_s)
                })?;
                self.reload_dests()?;
                self.bump("offer_expired");
                self.tell(NodeEvent::OfferExpired { npub: o.npub });
                ended = true;
                continue;
            }
            if o.next_at > now_s {
                continue;
            }
            let Some(group) = self.shared_group(&o.npub, Some(&o.group_id))? else {
                self.db.tx(|c| Db::delete_offer_out(c, &o.npub))?;
                self.bump("offer_dropped_no_group");
                ended = true;
                continue;
            };
            let attempts = o.attempts.saturating_add(1);
            let wait = OFFER_RETRY_S
                .saturating_mul(1u64 << (attempts - 1).min(16))
                .min(OFFER_RETRY_CAP_S);
            let next = OfferOutRow {
                group_id: group,
                sent_at: now_s,
                attempts,
                next_at: now_s + wait,
                ..o
            };
            self.db.tx(|c| Db::put_offer_out(c, &next))?;
            self.bump("offer_resent");
            self.send_offer_message(&next, now)?;
        }
        if ended {
            // a lane that held only the offer gets its closing time now
            self.sync_lanes(now)?;
        }
        Ok(())
    }

    /// The next resend or expiry of an offer (seconds).
    pub(super) fn offers_wake(&self) -> Result<Option<u64>> {
        Ok(self
            .db
            .offers_out()?
            .iter()
            .map(|o| o.next_at.min(o.created_at.saturating_add(OFFER_LIFETIME_S)))
            .min())
    }

    /// After a start: an offer stored but never sent goes out, accepted
    /// offers complete, every group is looked through.
    pub(super) fn offers_resume(&mut self, now: u64) -> Result<()> {
        for o in self.db.offers_out()? {
            let ev = self.offer_event(&o)?;
            if !self.db.has_own_message(&o.group_id, &ev.id)? {
                self.bump("offer_resent_after_start");
                self.send_app_event(&o.group_id, &ev, now)?;
            }
        }
        for i in self.db.offers_in()? {
            if i.state == ACCEPTED {
                self.try_complete(&i.npub, now)?;
            }
        }
        for g in self.host.storage.list_groups()? {
            self.roster_due.insert(g.as_slice().to_vec());
        }
        Ok(())
    }
}

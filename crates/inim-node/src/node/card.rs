//! Lane migration and card updates (Phase 4 WP4 patch C2; spec §6.5
//! "Destination migration", §7.6, ADR-005 `inim.card.update.v1`).
//!
//! A lane moves to a new Destination that keeps its LeaseSet key, so each
//! peer's router (F-4, keyed by that static key) still lets it in while the
//! peer's node does not know its hash. From an unknown Destination a lane
//! takes only an unfragmented `EVENT` of a group message, which the engine
//! authenticates; a `card.update` from a contact, in our 1:1 group, moves the
//! contact to the Destination its new card names (peer_auth, the card, the
//! credential's remote, the allowlist when the statics changed). Nothing
//! from an unknown Destination is acknowledged before that, and every other
//! frame from one is dropped (counted). This holds only at a lane with a
//! contact placed in it: its router admits a sender only by those
//! contacts' static keys (F-4), so an unknown Destination there kept a
//! contact's LeaseSet key. At any other lane (a Phase 3 lane, a lane with
//! only an offer in it) an unknown Destination is dropped before parsing,
//! as before (Phase 3 row B3).
//!
//! The migrating side refuses while something on the lane would be lost by
//! the move (a one-time request in flight, an answer on its way, a
//! revocation, a rotation, a previous migration's cards); otherwise in one
//! transaction the lane gets a new row and id (an id is never reused,
//! ADR-025) and every peer placed in it is owed the new card
//! (`card_update_out`), then A2 for the old id, A1 … A5 for the new one, and
//! the cards go out: in the 1:1 group, or in an offer to a peer met in a
//! group (patch C2's offers). An unanswered offer and an unanswered request
//! to a public link do not hold the lane (patch D3): in the same transaction
//! the offer is stamped with the new card's time and the request rebuilt
//! with the new card, and both go out again — the request after E3 of the
//! new lane's list (patch D1), where the link takes it in place of the old
//! one.

use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_mls::cgka_traits::transport::{
    Timestamp, TransportEnvelope, TransportMessage, TransportSource,
};
use inim_mls::cgka_traits::types::MessageId;
use inim_transport_api::{LocalId, Role};
use inim_wire::contact::{
    CardUpdate, ContactCard, D_TAG_CARD_UPDATE, EnrollReq, Invitation, InviteMode,
};
use inim_wire::{EventBody, EventKind, Frame, FrameType};

use super::dests::{card_remote, hash_of, new_dest_keys};
use super::enroll::{IN_ACCEPTED, IN_ACK, IN_REQUESTED, refused};
use super::rotation::{SENT, WAITING};
use super::{Collect, CrashPoint, Node, NodeEvent, frame_id_of, group_message_id};
use crate::db::{Db, InviteInRow, OfferOutRow, PeerLaneRow};
use crate::link::What;
use crate::profile::INIM_APP_KIND;
use crate::{Dest, NodeError, Npub, Result, UNKNOWN_EVENTS_PER_MIN};

impl Node {
    // ------------------------------------------------------- migration

    /// Moves lane `n` to a new Destination with the same LeaseSet key (the
    /// sending side of spec §6.5's migration) and sends every peer placed in
    /// it the lane's new card. Refused while a one-time request, an accepted
    /// request or a claim, a revocation, a rotation or a previous migration
    /// of the lane is not settled (`lane_busy`); an unanswered offer, a
    /// request to a link (patch D3) or to a person who looked for me (patch
    /// D10) goes out again with the new card. Returns the
    /// lane's new id.
    pub fn migrate_lane(&mut self, n: u8, now: u64) -> Result<LocalId> {
        self.begin(now)?;
        let old = self
            .dests
            .values()
            .find(|d| d.role == Role::Lane { n })
            .cloned()
            .ok_or(NodeError::Refused("no_such_lane"))?;
        if self.lane_busy_for_migration(old.id)? {
            self.bump("migrate_lane_busy");
            return Err(NodeError::Refused("lane_busy"));
        }
        let mut keys = new_dest_keys();
        keys.ls_keys = old.keys.ls_keys.clone();
        let hash = hash_of(&keys);
        let peers: Vec<Npub> = self
            .db
            .peer_lanes()?
            .into_iter()
            .filter(|p| p.local_id == old.id)
            .map(|p| p.npub)
            .collect();
        let offers: Vec<OfferOutRow> = self
            .db
            .offers_out()?
            .into_iter()
            .filter(|o| o.local_id == old.id)
            .collect();
        let requests: Vec<InviteInRow> = self
            .db
            .invite_ins()?
            .into_iter()
            .filter(|r| r.local_id == old.id && rebuildable_request(r))
            .collect();
        let (new, rebuilt) = self.db.tx(|c| {
            // `t`: the new cards' time, past every card of the old
            // Destination
            let (new, t) = Db::migrate_lane(c, old.id, n, &keys, &hash, now / 1000)?;
            for p in &peers {
                Db::put_card_update_out(c, p, t)?;
            }
            // an offer names the lane's card of its `sent_at`: the new one
            for o in &offers {
                Db::put_offer_out(
                    c,
                    &OfferOutRow {
                        local_id: new,
                        sent_at: t,
                        ..o.clone()
                    },
                )?;
            }
            let mut rebuilt = Vec::new();
            for r in &requests {
                let body = self.rebuilt_request(&r.request, &keys, t)?;
                let frame = super::random16();
                Db::set_invite_in_request(
                    c,
                    &r.id,
                    &r.inviter,
                    &body,
                    &frame,
                    IN_REQUESTED,
                    now / 1000,
                )?;
                rebuilt.push((r.id, r.inviter));
            }
            Ok((new, rebuilt))
        })?;
        self.reload_dests()?;
        self.bump("lane_migrated");
        self.hit(CrashPoint::LaneAfterMigrated)?;
        self.close_dest(old.id);
        self.emit_full(new)?;
        for p in &peers {
            self.lane_of.insert(*p, new);
        }
        self.tell(NodeEvent::LaneMigrated {
            n,
            old: old.id,
            new,
        });
        self.send_card_updates(now)?;
        self.resend_after_migration(new, &rebuilt, now)?;
        self.pump(now)?;
        Ok(new)
    }

    /// My request `body` with my card for the Destination of `keys` at time
    /// `t` (seconds), a new nonce and `created_at` `t`, signed again; the
    /// same invitation, keys, KeyPackage, name and note (patch D3).
    fn rebuilt_request(
        &self,
        body: &[u8],
        keys: &inim_transport_api::DestKeys,
        t: u64,
    ) -> Result<Vec<u8>> {
        let mut req = EnrollReq::decode(body).map_err(|e| refused(&e))?;
        req.card = self.card_with_aux(keys, t, &super::random32())?;
        req.nonce = super::random16();
        // later than the one it takes the place of, whose time may be a
        // second ahead
        req.created_at = t.max(req.created_at + 1);
        req.sig = [0; 64];
        req.sign(&self.secret(), &super::random32())
            .map_err(|e| refused(&e))?;
        req.encode().map_err(|e| refused(&e))
    }

    /// After a migration of lane `new`: its unanswered offers go out with
    /// the new card, and the rebuilt link requests leave after E3 of the new
    /// lane's list as new frames (the old ones, from the closed
    /// Destination, are dropped).
    fn resend_after_migration(
        &mut self,
        new: LocalId,
        rebuilt: &[([u8; 16], Npub)],
        now: u64,
    ) -> Result<()> {
        for o in self.db.offers_out()? {
            if o.local_id == new {
                self.send_offer_message(&o, now)?;
                self.bump("migration_offer_resent");
            }
        }
        if rebuilt.is_empty() {
            return Ok(());
        }
        let old_frames: Vec<([u8; 32], [u8; 16])> = self
            .elink
            .outbound()
            .filter(|(_, o)| {
                matches!(&o.what, What::EnrollReq { id, inviter }
                    if rebuilt.contains(&(*id, *inviter)))
            })
            .map(|(k, _)| *k)
            .collect();
        for (pk, f) in old_frames {
            self.elink.remove(&pk, &f);
        }
        let wait = self.dest(new)?.clients_version;
        for k in rebuilt {
            self.request_wait.insert(*k, wait);
            self.bump("migration_request_rebuilt");
        }
        self.send_ready_requests()
    }

    fn lane_busy_for_migration(&self, id: LocalId) -> Result<bool> {
        use super::enroll::{
            CLAIM_ACCEPTED, CLAIM_ANSWERED, CLAIM_DELIVERED, CLAIM_PENDING, CLAIM_WELCOMED,
        };
        // A one-time request names the lane in a claim the inviter keeps
        // (another request of mine for it is a conflict there), and an
        // accepted request's answer is on its way to the lane: both hold it.
        // An unanswered request to a link does not, nor one to a person who
        // looked for me: it is rebuilt (patches D3, D10).
        // One to a person I accepted meanwhile holds it too: made anew, it
        // would take that acceptance back (patch D10).
        for r in self.db.invite_ins()? {
            if r.local_id == id
                && [IN_REQUESTED, IN_ACK, IN_ACCEPTED].contains(&r.state.as_str())
                && (!rebuildable_request(&r) || (self.db.is_active_peer(&r.inviter)? && !r.again))
            {
                return Ok(true);
            }
        }
        for c in self.db.claims()? {
            if c.lane_id == Some(id)
                && [
                    CLAIM_PENDING,
                    CLAIM_ACCEPTED,
                    CLAIM_ANSWERED,
                    CLAIM_DELIVERED,
                    CLAIM_WELCOMED,
                ]
                .contains(&c.state.as_str())
            {
                return Ok(true);
            }
        }
        for r in self.db.revocations()? {
            if r.local_id == id
                && (r.state == super::revoke::REV_PENDING || r.state == super::revoke::REV_APPLIED)
            {
                return Ok(true);
            }
        }
        let peers: Vec<PeerLaneRow> = self
            .db
            .peer_lanes()?
            .into_iter()
            .filter(|p| p.local_id == id)
            .collect();
        let owed = self.db.card_updates_out()?;
        for r in self.db.rotations()? {
            if peers.iter().any(|p| p.npub == r.npub) && (r.state == SENT || r.state == WAITING) {
                return Ok(true);
            }
        }
        Ok(peers.iter().any(|p| owed.iter().any(|(n, _)| *n == p.npub)))
    }

    /// The 1:1 group of me and `peer`, if any (tests).
    #[cfg(feature = "sim")]
    pub fn group_of_two_for_test(&self, peer: &Npub) -> Result<Option<Vec<u8>>> {
        self.group_of_two(peer)
    }

    /// The 1:1 group of me and `peer`, if any: their conversation, else the
    /// first there is.
    pub(super) fn group_of_two(&self, peer: &Npub) -> Result<Option<Vec<u8>>> {
        if let Some(g) = (self.conversation_with(peer)?).filter(|g| !self.is_damaged(g)) {
            return Ok(Some(g));
        }
        for g in self.host.storage.list_groups()? {
            if self.one_to_one(g.as_slice(), peer) {
                return Ok(Some(g.as_slice().to_vec()));
            }
        }
        Ok(None)
    }

    /// Sends the new cards a migration owes (`card_update_out`): in the 1:1
    /// group, else as an offer in a group we share; a peer with neither is
    /// dropped from the list (counted).
    pub(super) fn send_card_updates(&mut self, now: u64) -> Result<()> {
        for (npub, t) in self.db.card_updates_out()? {
            let Some(p) = self.peer_lane(&npub)? else {
                self.db.card_update_sent(&npub)?;
                continue;
            };
            let keys = self.dest(p.local_id)?.keys.clone();
            let card = self.card_for(&keys, t * 1000)?;
            if let Some(g) = self.group_of_two(&npub)? {
                let content = CardUpdate { card }.to_content().map_err(|e| refused(&e))?;
                let ev = MarmotAppEvent::new(
                    hex::encode(self.npub),
                    now / 1000,
                    INIM_APP_KIND,
                    vec![vec!["d".into(), D_TAG_CARD_UPDATE.into()]],
                    content,
                );
                self.send_app_event(&g, &ev, now)?;
                self.bump("card_update_sent");
            } else if !self.offer_card_to_peer(&p, card, now)? {
                self.bump("card_update_no_group");
            }
            self.db.card_update_sent(&npub)?;
        }
        Ok(())
    }

    // ------------------------------------------------------ receiving

    /// A `card.update` from `author` in `group` (queued in `app_inbox`).
    pub(super) fn on_card_update(
        &mut self,
        group: &[u8],
        author: Npub,
        content: &str,
        now: u64,
    ) -> Result<()> {
        let u = CardUpdate::from_content(content);
        self.payload_of(author, u.as_ref().err(), now)?;
        let Ok(u) = u else {
            self.bump("card_update_invalid");
            return Ok(());
        };
        if u.card.npub != author {
            self.bump("card_update_wrong_npub");
            return Ok(());
        }
        if u.verify().is_err() || u.card.check_time(now / 1000).is_err() {
            self.bump("card_update_invalid");
            return Ok(());
        }
        let Some(p) = self.peer_lane(&author)? else {
            self.bump("card_update_not_contact");
            return Ok(());
        };
        if !self.one_to_one(group, &author) {
            self.bump("card_update_not_one_to_one");
            return Ok(());
        }
        self.apply_card(&p, &u.card, now)?;
        Ok(())
    }

    /// A contact's newer card takes effect: its Destination (peer_auth,
    /// the A5 remote; A6 for the old one) and, when the statics changed,
    /// the allowlist of the lane it is placed in. Its stream keys go with it to
    /// the new address. Returns whether it did.
    pub(super) fn apply_card(
        &mut self,
        p: &PeerLaneRow,
        card: &ContactCard,
        now: u64,
    ) -> Result<bool> {
        let Ok(old) = ContactCard::decode(&p.card) else {
            return Ok(false);
        };
        if card.created_at <= old.created_at {
            self.bump("card_update_not_newer");
            return Ok(false);
        }
        let remote = card_remote(card);
        let hash = remote.hash();
        if self.dests.values().any(|d| d.hash == hash) {
            self.bump("card_update_own_dest");
            return Ok(false);
        }
        if self.db.npub_of_dest(&hash)?.is_some_and(|n| n != p.npub) {
            self.bump("card_update_dest_in_use");
            return Ok(false);
        }
        let old_hash = card_remote(&old).hash();
        let statics_changed = old.statics != card.statics;
        if old_hash == hash && !statics_changed {
            // newer, but nothing to change (a repeated offer carries one)
            self.bump("card_update_unchanged");
            return Ok(false);
        }
        let bytes = card.encode().map_err(|e| refused(&e))?;
        let lane = p.local_id;
        self.db.tx(|c| {
            Db::set_peer_card(c, &p.npub, &bytes, &hash)?;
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
        if statics_changed {
            self.emit_allowlist(lane)?;
        }
        if old_hash != hash {
            self.emit_clear(lane, old_hash);
        }
        self.emit_credential(lane, remote, *p.credential);
        self.stream_peer_moved(&p.npub)?;
        self.bump("card_updated");
        self.tell(NodeEvent::CardUpdated { npub: p.npub });
        let mut w = Collect::default();
        self.host.resume(now, &mut w)?;
        self.dispatch(w, now).map(|()| true)
    }

    /// A datagram at lane `id` from a Destination no contact is bound to
    /// (spec §6.5, §7.6): only an unfragmented group `EVENT`, ingested by
    /// the engine; it is acknowledged only once a `card.update` bound its
    /// sender to a contact. A contact whose access I revoked is none of
    /// them: neither its Destination nor our 1:1 group is taken, whatever
    /// the router let through (patch D4).
    pub(super) fn on_unknown_sender(
        &mut self,
        id: LocalId,
        from: Dest,
        bytes: &[u8],
        now: u64,
    ) -> Result<()> {
        if self.db.is_revoked_dest(&from)? {
            self.bump("dropped_revoked");
            return Ok(());
        }
        let minute = now / 60_000;
        let n = self.unknown_events.entry(id).or_insert((minute, 0));
        if n.0 != minute {
            *n = (minute, 0);
        }
        if n.1 >= UNKNOWN_EVENTS_PER_MIN {
            self.bump("unknown_rate_limited");
            return Ok(());
        }
        let frame = match Frame::decode(bytes) {
            Ok(f) => f,
            Err(_) => {
                self.bump("dropped_not_peer");
                return Ok(());
            }
        };
        if frame.t != FrameType::Event || frame.frag.is_some() {
            self.bump("dropped_not_peer");
            return Ok(());
        }
        let Ok(ev) = EventBody::decode(&frame.body) else {
            self.bump("dropped_not_peer");
            return Ok(());
        };
        let EventKind::Group { g } = &ev.kind else {
            self.bump("dropped_not_peer");
            return Ok(());
        };
        let tid = group_message_id(&ev.m);
        if frame_id_of(&tid) != frame.id {
            self.bump("id_mismatch");
            return Ok(());
        }
        n.1 += 1;
        if self.revoked_pair(g)? {
            self.bump("dropped_revoked");
            return Ok(());
        }
        self.bump("unknown_event");
        self.remember_event(tid, frame.id, &frame.body, None, now);
        let msg = TransportMessage {
            id: MessageId::new(tid.to_vec()),
            payload: ev.m.clone(),
            timestamp: Timestamp(0),
            causal_deps: vec![],
            source: TransportSource(inim_mls::SOURCE.into()),
            envelope: TransportEnvelope::GroupMessage {
                transport_group_id: g.clone(),
            },
        };
        let keep = self.keeps_log(g);
        let received = match self.host.receive(msg) {
            Ok(r) => r,
            Err(e) => {
                self.bump("ingest_error");
                self.engine_failed(&e);
                return Ok(());
            }
        };
        self.drain_events()?;
        self.project(now)?;
        self.wake(g, now);
        if !received.ackable() {
            return Ok(());
        }
        match self.by_dest.get(&from).copied() {
            // the card.update in it (or an earlier one) bound the sender
            Some(peer) if self.lane_of(&peer) == Some(id) => {
                let log = keep.then_some(&ev.m[..]);
                self.answer(peer, frame.id, tid, g, log, &received, now)?;
            }
            _ => self.bump("unknown_event_held"),
        }
        Ok(())
    }

    /// Whether `group` is the 1:1 group of me and a contact whose access I
    /// revoked.
    fn revoked_pair(&self, group: &[u8]) -> Result<bool> {
        Ok(self
            .db
            .revoked_npubs()?
            .iter()
            .any(|p| self.two_of_us(group, p)))
    }

    /// After a start: the cards a migration still owes.
    pub(super) fn card_resume(&mut self, now: u64) -> Result<()> {
        self.send_card_updates(now)
    }
}

/// An unanswered request of mine (`requested` or `acknowledged`) whose
/// inviter takes a newer one in its place: to a public link (patch D3), or to
/// a person whose request lay in my box (patch D10; such an invitation has no
/// signature of its own, and its inviter may be away for months). A
/// migration rebuilds it with the new card.
fn rebuildable_request(r: &InviteInRow) -> bool {
    (r.state == IN_REQUESTED || r.state == IN_ACK)
        && Invitation::decode(&r.invitation)
            .is_ok_and(|i| i.mode == InviteMode::Link || i.sig == [0; 64])
}

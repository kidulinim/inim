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
//! The migrating side refuses while anything is in flight on the lane;
//! otherwise in one transaction the lane gets a new row and id (an id is
//! never reused, ADR-025) and every peer placed in it is owed the new card
//! (`card_update_out`), then A2 for the old id, A1 … A5 for the new one, and
//! the cards go out: in the 1:1 group, or in an offer to a peer met in a
//! group (patch C2's offers).

use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_mls::cgka_traits::transport::{
    Timestamp, TransportEnvelope, TransportMessage, TransportSource,
};
use inim_mls::cgka_traits::types::MessageId;
use inim_transport_api::{LocalId, Role};
use inim_wire::contact::{CardUpdate, ContactCard, D_TAG_CARD_UPDATE};
use inim_wire::{EventBody, EventKind, Frame, FrameType};

use super::dests::{card_remote, hash_of, new_dest_keys};
use super::enroll::refused;
use super::rotation::{SENT, WAITING};
use super::{Collect, CrashPoint, Node, NodeEvent, delivered, frame_id_of, group_message_id};
use crate::db::{Db, PeerLaneRow};
use crate::profile::INIM_APP_KIND;
use crate::{Dest, NodeError, Npub, Result, UNKNOWN_EVENTS_PER_MIN};

impl Node {
    // ------------------------------------------------------- migration

    /// Moves lane `n` to a new Destination with the same LeaseSet key (the
    /// sending side of spec §6.5's migration) and sends every peer placed in
    /// it the lane's new card. Refused while an invitation, a claim, a
    /// revocation, a rotation, an offer or a previous migration of the lane
    /// is not settled (`lane_busy`). Returns the lane's new id.
    pub fn migrate_lane(&mut self, n: u8, now: u64) -> Result<LocalId> {
        self.alive()?;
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
        let new = self.db.tx(|c| {
            // `t`: the new cards' time, past every card of the old
            // Destination
            let (new, t) = Db::migrate_lane(c, old.id, n, &keys, &hash, now / 1000)?;
            for p in &peers {
                Db::put_card_update_out(c, p, t)?;
            }
            Ok(new)
        })?;
        self.reload_dests()?;
        self.bump("lane_migrated");
        self.hit(CrashPoint::LaneAfterMigrated)?;
        self.close_dest(old.id);
        self.emit_full(new)?;
        for p in &peers {
            self.lane_of.insert(*p, new);
        }
        self.events.push(NodeEvent::LaneMigrated {
            n,
            old: old.id,
            new,
        });
        self.send_card_updates(now)?;
        self.pump(now)?;
        Ok(new)
    }

    fn lane_busy_for_migration(&self, id: LocalId) -> Result<bool> {
        if self.lanes_in_flight()?.contains(&id) {
            return Ok(true);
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

    /// The 1:1 group of me and `peer`, if any.
    pub(super) fn group_of_two(&self, peer: &Npub) -> Result<Option<Vec<u8>>> {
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
        let Ok(u) = CardUpdate::from_content(content) else {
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
    /// the allowlist of the lane it is placed in. Returns whether it did.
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
        if statics_changed {
            self.emit_allowlist(lane)?;
        }
        if old_hash != hash {
            self.emit_clear(lane, old_hash);
        }
        self.emit_credential(lane, remote, *p.credential);
        self.bump("card_updated");
        self.events.push(NodeEvent::CardUpdated { npub: p.npub });
        let mut w = Collect::default();
        self.host.resume(now, &mut w)?;
        self.dispatch(w).map(|()| true)
    }

    /// A datagram at lane `id` from a Destination no contact is bound to
    /// (spec §6.5, §7.6): only an unfragmented group `EVENT`, ingested by
    /// the engine; it is acknowledged only once a `card.update` bound its
    /// sender to a contact.
    pub(super) fn on_unknown_sender(
        &mut self,
        id: LocalId,
        from: Dest,
        bytes: &[u8],
        now: u64,
    ) -> Result<()> {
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
        let received = match self.host.receive(msg) {
            Ok(r) => r,
            Err(_) => {
                self.bump("ingest_error");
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
                let diag = self.diag(g);
                self.remember_done(peer, frame.id, diag, now);
                self.send_ack(&peer, vec![delivered(frame.id)], diag);
            }
            _ => self.bump("unknown_event_held"),
        }
        Ok(())
    }

    /// After a start: the cards a migration still owes.
    pub(super) fn card_resume(&mut self, now: u64) -> Result<()> {
        self.send_card_updates(now)
    }
}

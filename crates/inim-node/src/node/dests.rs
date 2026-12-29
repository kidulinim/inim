//! The node side of ADR-025: the profile's local Destinations, their
//! desired state (client lists, allowlists, credentials) derived from the
//! rows that need each entry, the actions that carry it, the events of the
//! transport, and placement in lanes (ADR-023 items 1–3, ADR-025 "Capacity
//! of a lane").

use std::collections::BTreeSet;

use inim_transport_api::{
    Action, ClientKey, DestKeys, DownReason, ENC_TYPE_X25519, EncKey, Event, LocalId, Refusal,
    RemoteRef, Role, SecretEncKey, Version,
};
use inim_wire::contact::{ContactCard, DestRef, EnrollReq, Invitation, StaticKey};
use zeroize::Zeroizing;

use super::{CLAIM_ANSWERED, CLAIM_PENDING, IN_ACK, IN_REQUESTED, Node, NodeEvent, random32};
use crate::db::{Db, LocalDestRow};
use crate::{Dest, MAX_LANES, NodeError, Npub, Result};

/// How often the extra lanes are checked at most, besides the answers that
/// settle a revocation (ADR-023 item 6).
const LANE_CHECK_MS: u64 = 10_000;

/// Where a new peer goes (ADR-023 item 2).
pub(super) enum Placement {
    Existing(LocalId),
    New { n: u8, keys: DestKeys, hash: Dest },
}

/// Fresh keys of a local Destination: Ed25519 seed, identity X25519 key,
/// padding block, LeaseSet key of type 4 (§9.3).
pub(super) fn new_dest_keys() -> DestKeys {
    DestKeys {
        seed: Zeroizing::new(random32()),
        crypto: Zeroizing::new(random32()),
        padding: random32(),
        ls_keys: vec![SecretEncKey {
            enc_type: ENC_TYPE_X25519,
            key: Zeroizing::new(random32()),
        }],
    }
}

pub(super) fn hash_of(keys: &DestKeys) -> Dest {
    keys.local_keys().destination().ident_hash()
}

/// The remote of a card or an invitation (ADR-025 `RemoteRef`).
pub(super) fn remote_of(d: &DestRef, statics: &[StaticKey]) -> RemoteRef {
    RemoteRef {
        signing: d.signing,
        crypto: d.crypto,
        padding: d.padding,
        statics: statics
            .iter()
            .map(|s| EncKey {
                enc_type: s.enc_type,
                key: s.key,
            })
            .collect(),
    }
}

pub(super) fn card_remote(card: &ContactCard) -> RemoteRef {
    remote_of(&card.dest, &card.statics)
}

pub(super) fn invitation_remote(inv: &Invitation) -> RemoteRef {
    remote_of(&inv.dest, &inv.statics)
}

/// The type-4 static of a remote (v1: exactly one, ADR-005).
fn type4(r: &RemoteRef) -> Vec<[u8; 32]> {
    r.x25519_statics()
}

impl Node {
    /// Lane 1 exists from the first start (ADR-023 item 1).
    pub(super) fn ensure_lane1(&mut self, now: u64) -> Result<()> {
        if self
            .db
            .local_dests()?
            .iter()
            .any(|d| d.role == Role::Lane { n: 1 })
        {
            return Ok(());
        }
        let keys = new_dest_keys();
        let hash = hash_of(&keys);
        self.db.tx(|c| {
            Db::insert_local_dest(c, Role::Lane { n: 1 }, &keys, &hash, now / 1000)?;
            Ok(())
        })
    }

    pub(super) fn reload_dests(&mut self) -> Result<()> {
        self.dests = self
            .db
            .local_dests()?
            .into_iter()
            .map(|d| (d.id, d))
            .collect();
        if let Some(d) = self.dests.values().find(|d| d.role == Role::Lane { n: 1 }) {
            self.lane1 = d.id;
        }
        Ok(())
    }

    pub(super) fn role_of(&self, id: LocalId) -> Option<Role> {
        self.dests.get(&id).map(|d| d.role)
    }

    pub(super) fn dest(&self, id: LocalId) -> Result<&LocalDestRow> {
        self.dests
            .get(&id)
            .ok_or(NodeError::Refused("unknown_local"))
    }

    pub(super) fn enrollment_dest(&self) -> Option<LocalId> {
        self.dests
            .values()
            .find(|d| d.role == Role::Enrollment)
            .map(|d| d.id)
    }

    /// The local Destinations: id, role and hash (diagnostics, tests).
    pub fn local_destinations(&self) -> Vec<(LocalId, Role, Dest)> {
        self.dests
            .values()
            .map(|d| (d.id, d.role, d.hash))
            .collect()
    }

    /// Lane 1 (where Phase 3 peers authorized by hash are).
    pub fn lane1(&self) -> LocalId {
        self.lane1
    }

    /// The lane a contact is placed in (lane 1 for a Phase 3 peer).
    pub fn lane_of(&self, npub: &Npub) -> Option<LocalId> {
        if !self.dest_of.contains_key(npub) {
            return None;
        }
        Some(self.lane_of.get(npub).copied().unwrap_or(self.lane1))
    }

    // ------------------------------------------------------ desired state

    /// The client list of `id` (A3), from the rows that hold each key.
    pub fn clients_of(&self, id: LocalId) -> Result<Vec<ClientKey>> {
        let mut keys: BTreeSet<ClientKey> = BTreeSet::new();
        match self.role_of(id) {
            Some(Role::Lane { .. }) => {
                // A bootstrap key that expired unrotated is off the list
                // until its holder rotates (patch C1).
                let expired: BTreeSet<_> = self
                    .db
                    .rotations()?
                    .into_iter()
                    .filter(|r| r.dir == super::rotation::IN && r.state == super::rotation::EXPIRED)
                    .map(|r| r.npub)
                    .collect();
                for p in self.db.peer_lanes()? {
                    if p.local_id == id && !expired.contains(&p.npub) {
                        keys.insert(p.client_key);
                    }
                }
                for r in self.db.invite_ins()? {
                    if r.local_id == id && (r.state == IN_REQUESTED || r.state == IN_ACK) {
                        keys.insert(r.kab_pub);
                    }
                }
            }
            Some(Role::Enrollment) => {
                for o in self.db.invite_outs()? {
                    if o.local_id == Some(id) && o.settled_at.is_none() {
                        keys.insert(o.ik_pub);
                    }
                }
            }
            // A link Destination is open only while its `lk` is wanted:
            // the link is active, or it answers an accepted request.
            Some(Role::Link { link_id }) => {
                if let Some(l) = self.db.link(&link_id)? {
                    keys.insert(l.lk_pub);
                }
            }
            _ => {}
        }
        Ok(keys.into_iter().collect())
    }

    /// The F-4 allowlist of a lane (A4): the type-4 statics of its
    /// contacts and of the enrollment Destinations its pending requests go
    /// to.
    pub fn allowlist_of(&self, id: LocalId) -> Result<Vec<[u8; 32]>> {
        let mut keys: BTreeSet<[u8; 32]> = BTreeSet::new();
        for p in self.db.peer_lanes()? {
            if p.local_id == id
                && let Ok(card) = ContactCard::decode(&p.card)
            {
                keys.extend(type4(&card_remote(&card)));
            }
        }
        for r in self.db.invite_ins()? {
            if r.local_id == id
                && r.enroll_open
                && let Ok(inv) = Invitation::decode(&r.invitation)
            {
                keys.extend(type4(&invitation_remote(&inv)));
            }
        }
        Ok(keys.into_iter().collect())
    }

    /// The credentials of `id` (A5): what it reads each remote's LeaseSet
    /// with.
    pub(super) fn credentials_of(
        &self,
        id: LocalId,
    ) -> Result<Vec<(RemoteRef, Zeroizing<[u8; 32]>)>> {
        let mut out = Vec::new();
        match self.role_of(id) {
            Some(Role::Lane { .. }) => {
                for p in self.db.peer_lanes()? {
                    if p.local_id == id
                        && let Ok(card) = ContactCard::decode(&p.card)
                    {
                        out.push((card_remote(&card), p.credential.clone()));
                    }
                }
                for r in self.db.invite_ins()? {
                    if r.local_id == id
                        && r.enroll_open
                        && let Ok(inv) = Invitation::decode(&r.invitation)
                    {
                        out.push((invitation_remote(&inv), Zeroizing::new(inv.key)));
                    }
                }
            }
            Some(Role::Enrollment) => {
                let mine: BTreeSet<[u8; 16]> = self
                    .db
                    .invite_outs()?
                    .into_iter()
                    .filter(|o| o.local_id == Some(id))
                    .map(|o| o.id)
                    .collect();
                for c in self.db.claims()? {
                    let live = c.state == CLAIM_PENDING
                        || c.state == super::CLAIM_ACCEPTED
                        || c.state == CLAIM_ANSWERED;
                    if live
                        && !c.link
                        && mine.contains(&c.id)
                        && let Ok(req) = EnrollReq::decode(&c.request)
                    {
                        out.push((card_remote(&req.card), Zeroizing::new(req.kab_priv)));
                    }
                }
                self.credentials_asked_again(false, &mine, &mut out)?;
            }
            Some(Role::Link { link_id }) => {
                for c in self.db.claims()? {
                    let live = c.state == CLAIM_PENDING || c.state == super::CLAIM_ACCEPTED;
                    if live
                        && c.link
                        && c.id == link_id
                        && let Ok(req) = EnrollReq::decode(&c.request)
                    {
                        out.push((card_remote(&req.card), Zeroizing::new(req.kab_priv)));
                    }
                }
                self.credentials_asked_again(true, &BTreeSet::from([link_id]), &mut out)?;
            }
            _ => {}
        }
        Ok(out)
    }

    /// Those of contacts that lost me and wait for my decision (patch D10).
    fn credentials_asked_again(
        &self,
        link: bool,
        ids: &BTreeSet<[u8; 16]>,
        out: &mut Vec<(RemoteRef, Zeroizing<[u8; 32]>)>,
    ) -> Result<()> {
        for r in self.db.asked_again_all()? {
            if let Some(w) = r.waiting
                && w.link == link
                && ids.contains(&w.id)
                && let Ok(req) = EnrollReq::decode(&w.request)
            {
                out.push((card_remote(&req.card), Zeroizing::new(req.kab_priv)));
            }
        }
        Ok(())
    }

    /// Whether `id` is to be open at the transport: lanes and the
    /// enrollment Destination while they exist, a link Destination while
    /// its link is active or one of its accepted requests waits for its
    /// answer (ADR-005, patch B2).
    pub(super) fn wants_open(&self, id: LocalId) -> Result<bool> {
        match self.role_of(id) {
            Some(Role::Link { link_id }) => match self.db.link(&link_id)? {
                Some(l) => Ok(self.link_needs(&l)?.0),
                None => Ok(false),
            },
            Some(_) => Ok(true),
            None => Ok(false),
        }
    }

    /// A2: the transport forgets `id`; its keys stay in the database while
    /// a row needs them.
    pub(super) fn close_dest(&mut self, id: LocalId) {
        self.out.push(Action::CloseDestination { id });
        self.open_dests.remove(&id);
        self.ring.retain(|(d, _)| *d != id);
        self.pairs.retain(|_, (d, _)| *d != id);
        self.verified.remove(&id);
        self.up.remove(&id);
    }

    // ------------------------------------------------------------ actions

    pub(super) fn emit_open(&mut self, id: LocalId) -> Result<()> {
        let d = self.dest(id)?;
        let a = Action::OpenDestination {
            id,
            role: d.role,
            keys: d.keys.clone(),
        };
        self.out.push(a);
        self.open_dests.insert(id);
        self.ring.retain(|(d, _)| *d != id);
        Ok(())
    }

    // A3 … A6 go only to an open Destination (A1 carries its full state).

    pub(super) fn emit_clients(&mut self, id: LocalId) -> Result<()> {
        if !self.open_dests.contains(&id) {
            return Ok(());
        }
        let version = self.dest(id)?.clients_version;
        let keys = self.clients_of(id)?;
        self.out.push(Action::SetClients { id, version, keys });
        Ok(())
    }

    pub(super) fn emit_allowlist(&mut self, id: LocalId) -> Result<()> {
        if !self.open_dests.contains(&id) {
            return Ok(());
        }
        let d = self.dest(id)?;
        if !d.role.allowlist() {
            return Ok(());
        }
        let version = d.allowlist_version;
        let statics = self.allowlist_of(id)?;
        self.out.push(Action::SetAllowlist {
            id,
            version,
            statics,
        });
        Ok(())
    }

    pub(super) fn emit_credential(&mut self, id: LocalId, remote: RemoteRef, key: [u8; 32]) {
        if !self.open_dests.contains(&id) {
            return;
        }
        self.ring.insert((id, remote.hash()));
        self.out.push(Action::SetCredential {
            id,
            remote,
            key: Zeroizing::new(key),
        });
    }

    /// An enrollment ended that needed the credential of `remote_hash` at
    /// `id`: the requester's lane at an enrollment or link Destination, the
    /// invitation's Destination at my lane. It leaves the key ring, unless
    /// another request between the same two is live (one answered and the
    /// next, through another invitation): then the ring holds that one's
    /// credential (patch D4). Called with the ended request's new state
    /// stored.
    pub(super) fn release_remote(&mut self, id: LocalId, remote_hash: Dest) -> Result<()> {
        let other = self
            .credentials_of(id)?
            .into_iter()
            .rfind(|(r, _)| r.hash() == remote_hash);
        match other {
            Some((r, key)) => self.emit_credential(id, r, *key),
            None => self.emit_clear(id, remote_hash),
        }
        Ok(())
    }

    pub(super) fn emit_clear(&mut self, id: LocalId, remote_hash: Dest) {
        if !self.open_dests.contains(&id) {
            return;
        }
        self.ring.remove(&(id, remote_hash));
        self.out.push(Action::ClearCredential { id, remote_hash });
        let pk = self.pair_key(id, remote_hash);
        self.elink.forget_hello(&pk);
    }

    /// The complete desired state of `id` (ADR-025 decision 3: after every
    /// start).
    pub(super) fn emit_full(&mut self, id: LocalId) -> Result<()> {
        self.emit_open(id)?;
        self.emit_clients(id)?;
        self.emit_allowlist(id)?;
        for (remote, key) in self.credentials_of(id)? {
            self.emit_credential(id, remote, *key);
        }
        self.emit_stream_peers(id)
    }

    // --------------------------------------------------------- placement

    /// ADR-023 item 2 with ADR-025's count of keys: the lowest lane with a
    /// free slot, else a new lane, at the cap `lanes_full`.
    pub(super) fn place(&self) -> Result<Placement> {
        let mut lanes: Vec<(u8, LocalId)> = self
            .dests
            .values()
            .filter_map(|d| match d.role {
                Role::Lane { n } => Some((n, d.id)),
                _ => None,
            })
            .collect();
        lanes.sort();
        let offered = self.db.offers_out()?;
        for (_, id) in &lanes {
            // my offers keep a slot each until the member's key arrives
            // (patch C2)
            let load =
                self.clients_of(*id)?.len() + offered.iter().filter(|o| o.local_id == *id).count();
            if load < self.lane_keys {
                return Ok(Placement::Existing(*id));
            }
        }
        // the lowest free number: a retired lane's number is used again
        let Some(next) = (1..=MAX_LANES).find(|n| !lanes.iter().any(|(m, _)| m == n)) else {
            return Err(NodeError::Refused("lanes_full"));
        };
        let keys = new_dest_keys();
        let hash = hash_of(&keys);
        Ok(Placement::New {
            n: next,
            keys,
            hash,
        })
    }

    // -------------------------------------------------------- retirement

    /// The closing time nearest in the future of an extra lane (ms), or the
    /// first check after a start.
    pub(super) fn lanes_wake(&self) -> Option<u64> {
        let extra = self
            .dests
            .values()
            .filter(|d| matches!(d.role, Role::Lane { n } if n >= 2));
        let mut wake: Option<u64> = None;
        for d in extra {
            let t = match d.close_at {
                Some(s) => s.saturating_mul(1000),
                None if self.lanes_check_at == 0 => 0,
                None => continue,
            };
            wake = Some(wake.map_or(t, |w| w.min(t)));
        }
        wake
    }

    /// The lanes that hold or are about to hold a peer, or whose
    /// revocation is not settled yet.
    fn busy_lanes(&self) -> Result<BTreeSet<LocalId>> {
        let mut busy = self.lanes_in_flight()?;
        for p in self.db.peer_lanes()? {
            busy.insert(p.local_id);
        }
        Ok(busy)
    }

    /// The lanes with something not settled: an imported invitation or a
    /// claim before it is established, a revocation not confirmed, my offer
    /// to a group member (patch C2).
    pub(super) fn lanes_in_flight(&self) -> Result<BTreeSet<LocalId>> {
        use super::enroll::{
            CLAIM_ACCEPTED, CLAIM_ANSWERED, CLAIM_DELIVERED, CLAIM_PENDING, CLAIM_WELCOMED,
            IN_ACCEPTED, IN_ACK, IN_REQUESTED,
        };
        let mut busy = BTreeSet::new();
        for o in self.db.offers_out()? {
            busy.insert(o.local_id);
        }
        for r in self.db.invite_ins()? {
            if [IN_REQUESTED, IN_ACK, IN_ACCEPTED].contains(&r.state.as_str()) {
                busy.insert(r.local_id);
            }
        }
        for c in self.db.claims()? {
            if let Some(l) = c.lane_id
                && [
                    CLAIM_PENDING,
                    CLAIM_ACCEPTED,
                    CLAIM_ANSWERED,
                    CLAIM_DELIVERED,
                    CLAIM_WELCOMED,
                ]
                .contains(&c.state.as_str())
            {
                busy.insert(l);
            }
        }
        for r in self.db.revocations()? {
            if r.state == super::revoke::REV_PENDING || r.state == super::revoke::REV_APPLIED {
                busy.insert(r.local_id);
            }
        }
        Ok(busy)
    }

    /// When it runs: after E3, E4, E8 and E9 (`on_transport_event`), from
    /// `on_tick` every `LANE_CHECK_MS` and at a closing time. A change that
    /// frees a lane must end in an A3 or A4 of that lane (enrollment and
    /// revocation take keys out of its lists, and the answer syncs; LN4) or
    /// call this itself (an offer's slot, which has no key in the lists;
    /// OF7): an idle node is woken only by `next_wake`, which holds no
    /// check of its own.
    ///
    /// ADR-023 item 6: an extra lane with no peer gets a closing time
    /// `lane_idle_s` ahead (persisted, so a restart keeps it); one that gets
    /// a peer again loses it; at its time a still empty lane is closed (A2)
    /// and its row and keys are deleted (§9.3).
    pub(super) fn sync_lanes(&mut self, now: u64) -> Result<()> {
        self.lanes_check_at = now + LANE_CHECK_MS;
        let lanes: Vec<(LocalId, Option<u64>)> = self
            .dests
            .values()
            .filter(|d| matches!(d.role, Role::Lane { n } if n >= 2))
            .map(|d| (d.id, d.close_at))
            .collect();
        if lanes.is_empty() {
            return Ok(());
        }
        let busy = self.busy_lanes()?;
        for (id, close_at) in lanes {
            let empty = !busy.contains(&id);
            match close_at {
                None if empty => {
                    // rounded up: never closed before `lane_idle_s` passed
                    let at = now.div_ceil(1000) + self.lane_idle_s;
                    self.db.tx(|c| Db::set_close_at(c, id, Some(at)))?;
                    self.reload_dests()?;
                    self.bump("lane_idle");
                }
                Some(_) if !empty => {
                    self.db.tx(|c| Db::set_close_at(c, id, None))?;
                    self.reload_dests()?;
                    self.bump("lane_busy_again");
                }
                Some(t) if now >= t.saturating_mul(1000) => {
                    self.db.tx(|c| {
                        Db::delete_settled_invite_ins(c, id)?;
                        Db::delete_local_dest(c, id)
                    })?;
                    self.reload_dests()?;
                    self.lane_of.retain(|_, l| *l != id);
                    self.close_dest(id);
                    self.bump("lane_retired");
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Inside a transaction: the lane of a placement (inserting a new one).
    pub(super) fn placed_lane(
        c: &rusqlite::Connection,
        p: &Placement,
        now: u64,
    ) -> Result<(LocalId, bool)> {
        match p {
            Placement::Existing(id) => Ok((*id, false)),
            Placement::New { n, keys, hash } => Ok((
                Db::insert_local_dest(c, Role::Lane { n: *n }, keys, hash, now / 1000)?,
                true,
            )),
        }
    }

    pub(super) fn secret(&self) -> Zeroizing<[u8; 32]> {
        let mut b = Zeroizing::new([0u8; 32]);
        b.copy_from_slice(&self.signer.0.to_bytes());
        b
    }

    // ------------------------------------------------------------- events

    /// One event of the transport (ADR-025 E1 … E9, E12).
    pub fn on_transport_event(&mut self, ev: Event, now: u64) -> Result<()> {
        // the answers that settle a revocation or a placement may empty or
        // fill an extra lane (ADR-023 item 6)
        let lanes = matches!(
            ev,
            Event::LeaseSetVerified { .. }
                | Event::AllowlistApplied { .. }
                | Event::CredentialCleared { .. }
                | Event::Refused { .. }
        );
        self.transport_event(ev, now)?;
        if lanes && !self.dead {
            self.sync_lanes(now)?;
        }
        Ok(())
    }

    fn transport_event(&mut self, ev: Event, now: u64) -> Result<()> {
        match ev {
            Event::Datagram {
                id, from, bytes, ..
            } => self.on_datagram(id, from, &bytes, now),
            Event::SendRefused { id, to } => self.on_send_refused(id, to, now),
            Event::LeaseSetVerified { id, version } => self.on_leaseset_verified(id, version, now),
            Event::AllowlistApplied {
                id,
                version,
                sessions_closed,
            } => self.on_allowlist_applied(id, version, sessions_closed, now),
            Event::DestinationState { id, up } => {
                self.on_destination_state(id, up, now)?;
                if up {
                    self.boxes_ready(now)?;
                }
                Ok(())
            }
            Event::PeerKeyMismatch { id, remote_hash } => {
                self.on_peer_key_mismatch(id, remote_hash);
                Ok(())
            }
            Event::SessionDown { id, reason, .. } => {
                self.on_session_down(id, &reason);
                Ok(())
            }
            Event::Refused {
                id,
                action,
                version,
                reason,
                remote,
            } => self.on_refused(id, action, version, &reason, remote, now),
            Event::CredentialCleared {
                id,
                remote_hash,
                sessions_closed,
                ..
            } => self.on_credential_cleared(id, remote_hash, sessions_closed, now),
            Event::StreamPeer {
                id,
                remote_hash,
                state,
            } => self.on_stream_peer(id, remote_hash, state, now),
        }
    }

    /// E3: the highest verified client-list version of `id`. What waited
    /// for it leaves now (an accepted `ENROLL_RESP`, ADR-005 step 5; my
    /// `ENROLL_REQ`, step 3 as amended on 2026-12-20); a revocation whose
    /// republish it confirms is `router_confirmed`.
    pub fn on_leaseset_verified(&mut self, id: LocalId, version: Version, now: u64) -> Result<()> {
        self.begin(now)?;
        let v = self.verified.entry(id).or_default();
        if version > *v {
            *v = version;
        }
        self.bump("leaseset_verified");
        self.hello_on_verified(id, now)?;
        self.revocation_answer(id, super::revoke::Answer::Republished(version), now)?;
        self.send_ready_responses(now)?;
        self.send_ready_requests()?;
        self.rotation_verified(id);
        self.send_ready_rotations(now)?;
        self.pump(now)
    }

    /// E4: `sessions_closed` goes to the revocation this version answers.
    pub fn on_allowlist_applied(
        &mut self,
        id: LocalId,
        version: Version,
        sessions_closed: u64,
        now: u64,
    ) -> Result<()> {
        self.begin(now)?;
        self.bump("allowlist_applied");
        self.revocation_answer(
            id,
            super::revoke::Answer::Allowlist {
                version,
                sessions_closed,
            },
            now,
        )
    }

    /// E9.
    pub fn on_credential_cleared(
        &mut self,
        id: LocalId,
        remote_hash: Dest,
        sessions_closed: u64,
        now: u64,
    ) -> Result<()> {
        self.begin(now)?;
        self.bump("credential_cleared");
        if self.hello_answer(id, remote_hash, false) {
            return Ok(());
        }
        self.revocation_answer(
            id,
            super::revoke::Answer::Cleared {
                remote_hash,
                sessions_closed,
            },
            now,
        )
    }

    /// E5. While a Destination is not up nothing is handed over for it (the
    /// transport would drop it, ADR-025): the frames keep their place and
    /// their attempts, a message is `queued`. When it is, whatever is due
    /// leaves at once (Phase 5 patch P5.5).
    pub fn on_destination_state(&mut self, id: LocalId, up: bool, now: u64) -> Result<()> {
        self.begin(now)?;
        let was = self.up.insert(id, up) == Some(true);
        self.bump(if up {
            "destination_up"
        } else {
            "destination_down"
        });
        if !up {
            // the lane opens again: then `HELLO`s go (patch D3)
            self.hello_opened(id);
        } else if !was {
            // what waits for those of it leaves with their `HELLO`s
            self.hello_on_open(id, now)?;
        }
        self.pump(now)
    }

    /// This device is in another network, or the way out of it is another one:
    /// whoever knows says so once the router does (`network.changed`,
    /// docs/plans/network-changed.md §3). Destinations and sessions are the
    /// same, the ways are not: nothing measured on the old ones counts, and
    /// everybody something waits for is asked now, as if for the first time.
    /// A contact nothing waits for hears nothing, so a lane that was quiet
    /// stays so (§3a there). (Phase 5 patch P5.5)
    pub fn network_changed(&mut self, now: u64) -> Result<()> {
        self.begin(now)?;
        self.link.network_changed(now);
        self.elink.network_changed(now);
        self.bump("network_changed");
        self.pump(now)
    }

    /// Tells the frame layers whose lane is not open.
    pub(super) fn shut_lanes(&mut self) {
        let shut = |id: Option<LocalId>| id.is_none_or(|id| self.up.get(&id) != Some(&true));
        let peers = (self.dest_of.keys().copied())
            .filter(|p| shut(self.lane_of(p)))
            .collect();
        let pairs = (self.pairs.iter())
            .filter(|(_, (id, _))| shut(Some(*id)))
            .map(|(k, _)| *k)
            .collect();
        self.link.set_shut(peers);
        self.elink.set_shut(pairs);
    }

    /// E6 (§7.6): nothing was sent to that remote.
    pub fn on_peer_key_mismatch(&mut self, id: LocalId, remote_hash: Dest) {
        self.bump("peer_key_mismatch");
        self.tell(NodeEvent::PeerKeyMismatch {
            local: id,
            remote: remote_hash,
        });
    }

    /// E7.
    pub fn on_session_down(&mut self, id: LocalId, reason: &DownReason) {
        let _ = id;
        self.bump(match reason {
            DownReason::Revoked => "session_down_revoked",
            _ => "session_down",
        });
    }

    /// E8: counted per action; shown in diagnostics. A refused A3 or A5 that
    /// something waits for goes out again after a backoff (`remote` names
    /// the A5's peer, ADR-025 as amended on 2026-12-20); a refused action of
    /// a revocation makes it `failed` (an A6 only the revocation of its
    /// `remote`).
    pub fn on_refused(
        &mut self,
        id: LocalId,
        action: inim_transport_api::ActionKind,
        version: Option<Version>,
        r: &Refusal,
        remote: Option<Dest>,
        now: u64,
    ) -> Result<()> {
        self.begin(now)?;
        let _ = r;
        use inim_transport_api::ActionKind as K;
        self.bump(match action {
            K::A1 => "refused_a1",
            K::A2 => "refused_a2",
            K::A3 => "refused_a3",
            K::A4 => "refused_a4",
            K::A5 => "refused_a5",
            K::A6 => "refused_a6",
            K::A7 => "refused_a7",
            K::A10 => "refused_a10",
            K::A11 => "refused_a11",
        });
        self.rotation_refused(id, action, version, remote, now)?;
        if action == K::A6
            && let Some(h) = remote
            && self.hello_answer(id, h, true)
        {
            return Ok(());
        }
        self.revocation_answer(
            id,
            super::revoke::Answer::Refused {
                action,
                version,
                remote,
            },
            now,
        )
    }
}

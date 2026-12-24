//! Recovery of a halted (`FORKED`) group copy (ADR-021 item 10, p3-binding
//! §13; AC-T-17).
//!
//! A copy whose engine reached `Unrecoverable` (selection-relevant material
//! inside the rollback horizon is gone, Marmot `group-state.md`) stops
//! sending and applying group changes. It is repaired the way MDK repairs
//! it (`marmot-session` group recovery, `invitation-recovery.md`): the
//! halted member asks one admin of its copy at a time (`RECOVERY` request
//! with the hash of its MLS signature key); a healthy, settled admin binds
//! the exact leaf on its branch (challenge); the halted member answers with
//! a fresh KeyPackage signed with its old leaf key (grant); the admin's
//! engine checks membership, authority, the source and the proof and
//! commits one atomic `RecoverMembers` (remove and add of that leaf); the
//! commit is confirmed on the first `DELIVERED` like any other, then its
//! Welcome is released, and the halted engine installs it in place of the
//! frozen copy (it accepts a Welcome for an `Unrecoverable` copy without
//! consent: the copy is unusable, nothing usable is replaced).
//!
//! The handshake travels as `RECOVERY` frames inside the authenticated I2P
//! session (the router proves the sender, F-9; the node maps it to a peer),
//! where MDK uses its account inbox (a NIP-59 private wrap). State is kept
//! in memory: after a restart a halted copy starts a new request, and a
//! coordinator's staged commit is a frozen fanout the engine resumes (H4).

use inim_mls::cgka_traits::engine::{CgkaEngine, KeyPackage, SendIntent};
use inim_mls::cgka_traits::error::EngineError;
use inim_mls::cgka_traits::group::ProtocolProfile;
use inim_mls::cgka_traits::group_recovery::{
    GroupMemberRecovery, GroupRecoveryBody, GroupRecoveryMessage, GroupRecoverySource,
};
use inim_mls::cgka_traits::types::{EpochId, GroupId, MessageId};
use inim_wire::{FrameType, RecoveryBody, RecoverySource, RecoveryStep};

use super::{Collect, GroupStatus, Node, NodeEvent, delivered, member, random16, random32};
use crate::link::What;
use crate::{
    Npub, RECOVERY_COOLDOWN_MS, RECOVERY_MAX_SENDS, RECOVERY_MAX_SERVES, RECOVERY_REQUEST_S,
    RECOVERY_RETRY_MS, RECOVERY_SKEW_S, Result,
};

/// Where a halted copy's recovery stands ([`Node::recovery_status`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryStatus {
    /// The copy is not halted, or no episode runs.
    Inactive,
    /// Requests go out; `sends` so far in this episode.
    Pending { sends: u32 },
    /// The episode used its sends (or no admin is a peer): it waits for
    /// [`Node::retry_recovery`].
    Parked { sends: u32 },
}

/// A halted copy's request to one coordinator.
#[derive(Debug)]
pub(super) struct Ask {
    request: [u8; 32],
    /// The admin asked; `None` when no admin of the copy is a peer.
    coordinator: Option<Npub>,
    /// Unix seconds.
    expires_at: u64,
    next_send: u64,
    /// Sends of this request.
    sends: u32,
    /// Sends of the episode.
    total: u32,
    grant: Option<(RecoverySource, Vec<u8>, Vec<u8>)>,
    /// KeyPackages made for grants of this episode (deleted once repaired).
    packages: Vec<Vec<u8>>,
    parked: bool,
}

/// A recovery this node coordinates, keyed by (group, request).
#[derive(Debug)]
pub(super) struct Serve {
    peer: Npub,
    expires_at: u64,
    source: GroupRecoverySource,
    grant: Option<GroupMemberRecovery>,
    commit: Option<MessageId>,
    retry_at: u64,
}

fn wire_source(s: &GroupRecoverySource) -> RecoverySource {
    RecoverySource {
        epoch: s.epoch.0,
        epoch_authenticator_hash: s.epoch_authenticator_hash,
        leaf_index: s.leaf_index,
        leaf_hash: s.leaf_hash,
        device_key_hash: s.device_key_hash,
        coordinator_key_hash: s.coordinator_key_hash,
    }
}

fn engine_source(s: &RecoverySource) -> GroupRecoverySource {
    GroupRecoverySource {
        epoch: EpochId(s.epoch),
        epoch_authenticator_hash: s.epoch_authenticator_hash,
        leaf_index: s.leaf_index,
        leaf_hash: s.leaf_hash,
        device_key_hash: s.device_key_hash,
        coordinator_key_hash: s.coordinator_key_hash,
    }
}

fn current(bytes: Vec<u8>) -> KeyPackage {
    KeyPackage::new(bytes).with_protocol_profile(ProtocolProfile::Current)
}

/// Counter name of a refusal by the engine (none of them is retried as is).
fn refusal(e: &EngineError) -> &'static str {
    match e {
        EngineError::NotGroupAdmin { .. } => "recovery_refused_not_admin",
        EngineError::UnknownMember { .. } | EngineError::NotAMember { .. } => {
            "recovery_refused_member"
        }
        EngineError::GroupUnrecoverableRepairRequired { .. } => "recovery_refused_halted",
        EngineError::GroupRecoveryUnsettled { .. } => "recovery_refused_unsettled",
        EngineError::GroupRecoverySourceMismatch { .. } => "recovery_refused_source",
        EngineError::UnknownGroup(_) | EngineError::GroupNotHydrated(_) => "recovery_refused_group",
        _ => "recovery_refused_other",
    }
}

impl Node {
    /// Where the recovery of a halted copy of `group` stands.
    pub fn recovery_status(&self, group: &[u8]) -> RecoveryStatus {
        match self.asks.get(group) {
            None => RecoveryStatus::Inactive,
            Some(a) if a.parked => RecoveryStatus::Parked { sends: a.total },
            Some(a) => RecoveryStatus::Pending { sends: a.total },
        }
    }

    /// The user's retry of a parked recovery: a new episode, starting with
    /// the first admin again. Refused for a copy that is not halted.
    pub fn retry_recovery(&mut self, group: &[u8], now: u64) -> Result<()> {
        self.alive()?;
        if self.group_status(group)? != GroupStatus::Forked {
            return Err(crate::NodeError::Refused("group_not_forked"));
        }
        let packages = self
            .asks
            .remove(group)
            .map(|a| a.packages)
            .unwrap_or_default();
        self.start_ask(group, None, 0, packages, now)?;
        self.pump(now)
    }

    /// Halted copies found since the last pump (engine events, or at open):
    /// the user is told once per episode and a request starts.
    pub(super) fn start_due_recoveries(&mut self, now: u64) -> Result<()> {
        for group in std::mem::take(&mut self.forked_due) {
            if self.asks.contains_key(&group)
                || self.group_status(&group).ok() != Some(GroupStatus::Forked)
            {
                continue;
            }
            self.bump("group_forked");
            self.events.push(NodeEvent::GroupForked {
                group: group.clone(),
            });
            self.start_ask(&group, None, 0, Vec::new(), now)?;
        }
        Ok(())
    }

    /// A new request to the admin after `previous` (the first when `None`).
    fn start_ask(
        &mut self,
        group: &[u8],
        previous: Option<Npub>,
        total: u32,
        packages: Vec<Vec<u8>>,
        now: u64,
    ) -> Result<()> {
        let gid = GroupId::new(group.to_vec());
        let mut admins: Vec<Npub> = self
            .host
            .engine
            .admin_pubkeys(&gid)?
            .into_iter()
            .filter(|a| *a != self.npub && self.dest_of.contains_key(a))
            .collect();
        admins.sort_unstable();
        let coordinator = match previous.and_then(|p| admins.iter().position(|a| *a == p)) {
            Some(i) => admins.get((i + 1) % admins.len()).copied(),
            None => admins.first().copied(),
        };
        let parked = coordinator.is_none() || total >= RECOVERY_MAX_SENDS;
        if parked {
            self.bump("recovery_parked");
            self.events.push(NodeEvent::RecoveryParked {
                group: group.to_vec(),
            });
        }
        self.asks.insert(
            group.to_vec(),
            Ask {
                request: random32(),
                coordinator,
                expires_at: now / 1000 + RECOVERY_REQUEST_S,
                next_send: now,
                sends: 0,
                total,
                grant: None,
                packages,
                parked,
            },
        );
        Ok(())
    }

    fn send_recovery(&mut self, peer: Npub, body: &RecoveryBody) {
        let what = What::Recovery {
            group: body.group.clone(),
            request: body.request,
        };
        let older: Vec<[u8; 16]> = self
            .link
            .outbound()
            .filter(|((p, _), ob)| *p == peer && ob.what == what)
            .map(|((_, f), _)| *f)
            .collect();
        for f in older {
            self.link.remove(&peer, &f);
        }
        match body.encode() {
            Ok(b) => {
                if let Err(e) = self
                    .link
                    .enqueue(peer, FrameType::Recovery, random16(), &b, what)
                {
                    self.bump_wire(&e);
                }
            }
            Err(e) => self.bump_wire(&e),
        }
    }

    /// Whether an outbound `RECOVERY` frame still belongs to live work.
    pub(super) fn recovery_live(&self, group: &[u8], request: &[u8; 32]) -> bool {
        self.asks
            .get(group)
            .is_some_and(|a| !a.parked && a.request == *request)
            || self.serves.contains_key(&(group.to_vec(), *request))
    }

    /// Timers of both roles.
    pub(super) fn recovery_tick(&mut self, now: u64) -> Result<()> {
        let groups: Vec<Vec<u8>> = self.asks.keys().cloned().collect();
        for group in groups {
            if self.group_status(&group).ok() != Some(GroupStatus::Forked) {
                self.recovered(&group);
                continue;
            }
            let Some(a) = self.asks.get(&group) else {
                continue;
            };
            if a.parked || a.next_send > now {
                continue;
            }
            if now / 1000 >= a.expires_at {
                let (previous, total) = (a.coordinator, a.total);
                let packages = self
                    .asks
                    .remove(&group)
                    .map(|a| a.packages)
                    .unwrap_or_default();
                self.bump("recovery_request_expired");
                self.start_ask(&group, previous, total, packages, now)?;
                continue;
            }
            self.send_ask(&group, now);
        }
        let now_s = now / 1000;
        self.serves.retain(|_, s| s.expires_at > now_s);
        self.recovery_cooldown.retain(|_, until| *until > now);
        let due: Vec<(Vec<u8>, [u8; 32])> = self
            .serves
            .iter()
            .filter(|(_, s)| s.grant.is_some() && s.commit.is_none() && s.retry_at <= now)
            .map(|(k, _)| k.clone())
            .collect();
        for key in due {
            self.stage_recovery(key, now)?;
        }
        Ok(())
    }

    /// One send of the current request (or of its grant).
    fn send_ask(&mut self, group: &[u8], now: u64) {
        let gid = GroupId::new(group.to_vec());
        let Some(a) = self.asks.get_mut(group) else {
            return;
        };
        let Some(peer) = a.coordinator else {
            return;
        };
        if a.total >= RECOVERY_MAX_SENDS {
            a.parked = true;
            self.bump("recovery_parked");
            self.events.push(NodeEvent::RecoveryParked {
                group: group.to_vec(),
            });
            return;
        }
        let delay = RECOVERY_RETRY_MS[(a.sends as usize).min(RECOVERY_RETRY_MS.len() - 1)];
        a.sends += 1;
        a.total += 1;
        a.next_send = now + delay;
        let (request, expires_at) = (a.request, a.expires_at);
        let step = match &a.grant {
            Some((source, kp, sig)) => RecoveryStep::Grant {
                source: source.clone(),
                key_package: kp.clone(),
                device_signature: sig.clone(),
            },
            None => match self.host.engine.own_recovery_key_hash(&gid) {
                Ok(device_key_hash) => RecoveryStep::Request { device_key_hash },
                Err(_) => {
                    self.bump("recovery_no_key");
                    return;
                }
            },
        };
        self.bump("recovery_sent");
        self.send_recovery(
            peer,
            &RecoveryBody {
                group: group.to_vec(),
                request,
                expires_at,
                step,
            },
        );
    }

    /// The halted copy was replaced (or is usable again): the episode ends.
    pub(super) fn recovered(&mut self, group: &[u8]) {
        let Some(a) = self.asks.remove(group) else {
            return;
        };
        if let Some(peer) = a.coordinator {
            let what = What::Recovery {
                group: group.to_vec(),
                request: a.request,
            };
            let frames: Vec<[u8; 16]> = self
                .link
                .outbound()
                .filter(|((p, _), ob)| *p == peer && ob.what == what)
                .map(|((_, f), _)| *f)
                .collect();
            for f in frames {
                self.link.remove(&peer, &f);
            }
        }
        // The package the Welcome used is consumed already (a no-op here).
        for kp in a.packages {
            let _ = self.host.engine.delete_key_package(&current(kp));
        }
        self.bump("group_recovered");
        self.events.push(NodeEvent::GroupRecovered {
            group: group.to_vec(),
            coordinator: a.coordinator,
        });
    }

    /// A `RECOVERY` frame from `peer`.
    pub(super) fn on_recovery(
        &mut self,
        peer: Npub,
        id: [u8; 16],
        body: &[u8],
        now: u64,
    ) -> Result<()> {
        let b = match RecoveryBody::decode(body) {
            Ok(b) => b,
            Err(e) => {
                self.bump_wire(&e);
                return Ok(());
            }
        };
        self.send_ack(&peer, vec![delivered(id)], None);
        let now_s = now / 1000;
        if b.expires_at <= now_s || b.expires_at > now_s + RECOVERY_REQUEST_S + RECOVERY_SKEW_S {
            self.bump("recovery_expired_in");
            return Ok(());
        }
        match b.step.clone() {
            RecoveryStep::Request { device_key_hash } => {
                self.on_recovery_request(peer, &b, device_key_hash, now)
            }
            RecoveryStep::Challenge { source } => {
                self.on_recovery_challenge(peer, &b, &source, now);
                Ok(())
            }
            RecoveryStep::Grant {
                source,
                key_package,
                device_signature,
            } => self.on_recovery_grant(peer, &b, &source, key_package, device_signature, now),
        }
    }

    fn challenge(&mut self, peer: Npub, group: &[u8], request: [u8; 32], expires_at: u64) {
        let Some(s) = self.serves.get(&(group.to_vec(), request)) else {
            return;
        };
        let body = RecoveryBody {
            group: group.to_vec(),
            request,
            expires_at,
            step: RecoveryStep::Challenge {
                source: wire_source(&s.source),
            },
        };
        self.bump("recovery_challenged");
        self.send_recovery(peer, &body);
    }

    /// Coordinator: a halted member asks.
    fn on_recovery_request(
        &mut self,
        peer: Npub,
        b: &RecoveryBody,
        device_key_hash: [u8; 32],
        now: u64,
    ) -> Result<()> {
        let key = (b.group.clone(), b.request);
        if let Some(s) = self.serves.get(&key) {
            if s.peer == peer
                && s.expires_at == b.expires_at
                && s.source.device_key_hash == device_key_hash
                && s.commit.is_none()
            {
                self.challenge(peer, &b.group, b.request, b.expires_at);
            }
            return Ok(());
        }
        if self
            .recovery_cooldown
            .get(&(b.group.clone(), peer))
            .is_some_and(|until| *until > now)
        {
            self.bump("recovery_cooldown");
            return Ok(());
        }
        if self.serves.len() >= RECOVERY_MAX_SERVES {
            self.bump("recovery_capacity");
            return Ok(());
        }
        let gid = GroupId::new(b.group.clone());
        let source =
            match self
                .host
                .engine
                .group_recovery_source(&gid, &member(&peer), &device_key_hash)
            {
                Ok(s) => s,
                Err(e) => {
                    self.bump(refusal(&e));
                    return Ok(());
                }
            };
        let now_s = now / 1000;
        if self.serves.iter().any(|((g, _), s)| {
            *g == b.group && s.source.leaf_index == source.leaf_index && s.expires_at > now_s
        }) {
            self.bump("recovery_leaf_busy");
            return Ok(());
        }
        self.serves.insert(
            key,
            Serve {
                peer,
                expires_at: b.expires_at,
                source,
                grant: None,
                commit: None,
                retry_at: now,
            },
        );
        self.challenge(peer, &b.group, b.request, b.expires_at);
        Ok(())
    }

    /// Halted member: the coordinator binds the leaf; answer with a grant.
    fn on_recovery_challenge(
        &mut self,
        peer: Npub,
        b: &RecoveryBody,
        source: &RecoverySource,
        now: u64,
    ) {
        let gid = GroupId::new(b.group.clone());
        let Some(a) = self.asks.get(&b.group) else {
            self.bump("recovery_challenge_unexpected");
            return;
        };
        if a.parked
            || a.coordinator != Some(peer)
            || a.request != b.request
            || a.expires_at != b.expires_at
        {
            self.bump("recovery_challenge_unexpected");
            return;
        }
        match &a.grant {
            Some((old, ..)) if old == source => {
                // A repeated challenge: the same grant again.
                self.send_ask(&b.group, now);
                return;
            }
            // A coordinator may move its source on (its group advanced),
            // never back.
            Some((old, ..)) if source.epoch <= old.epoch => {
                self.bump("recovery_challenge_stale");
                return;
            }
            _ => {}
        }
        match self.host.engine.own_recovery_key_hash(&gid) {
            Ok(h) if h == source.device_key_hash => {}
            _ => {
                self.bump("recovery_challenge_wrong_key");
                return;
            }
        }
        let kp = match self.host.engine.fresh_key_package() {
            Ok(kp) => kp,
            Err(_) => {
                self.bump("recovery_no_key_package");
                return;
            }
        };
        let mut message = GroupRecoveryMessage {
            group_id: gid.clone(),
            request_id: b.request,
            expires_at: b.expires_at,
            body: GroupRecoveryBody::Grant {
                source: engine_source(source),
                key_package: kp.clone(),
                device_signature: Vec::new(),
            },
        };
        let sig = match self
            .host
            .engine
            .sign_group_recovery(&gid, &member(&peer), &message)
        {
            Ok(sig) => sig,
            Err(e) => {
                let _ = self.host.engine.delete_key_package(&kp);
                self.bump(refusal(&e));
                return;
            }
        };
        if let GroupRecoveryBody::Grant {
            device_signature, ..
        } = &mut message.body
        {
            device_signature.clone_from(&sig);
        }
        let Some(a) = self.asks.get_mut(&b.group) else {
            return;
        };
        a.packages.push(kp.bytes.clone());
        a.grant = Some((source.clone(), kp.bytes, sig));
        a.sends = 0;
        self.bump("recovery_granted");
        self.send_ask(&b.group, now);
    }

    /// Coordinator: the halted member's grant.
    fn on_recovery_grant(
        &mut self,
        peer: Npub,
        b: &RecoveryBody,
        source: &RecoverySource,
        key_package: Vec<u8>,
        device_signature: Vec<u8>,
        now: u64,
    ) -> Result<()> {
        let key = (b.group.clone(), b.request);
        let Some(s) = self.serves.get(&key) else {
            self.bump("recovery_grant_unexpected");
            return Ok(());
        };
        if s.peer != peer || s.expires_at != b.expires_at || wire_source(&s.source) != *source {
            self.bump("recovery_grant_unexpected");
            return Ok(());
        }
        if s.grant.is_some() {
            self.bump("recovery_grant_repeated");
            return Ok(());
        }
        let grant = GroupMemberRecovery {
            member: member(&peer),
            source: engine_source(source),
            key_package: current(key_package),
            request_id: b.request,
            expires_at: b.expires_at,
            device_signature,
        };
        let gid = GroupId::new(b.group.clone());
        if let Err(e) = self.host.engine.validate_member_recovery(&gid, &grant) {
            self.bump(refusal(&e));
            return Ok(());
        }
        if let Some(s) = self.serves.get_mut(&key) {
            s.grant = Some(grant);
            s.retry_at = now;
        }
        self.stage_recovery(key, now)
    }

    /// Coordinator: one atomic `RecoverMembers` commit, frozen (H1) and
    /// sent; its Welcome is released when the commit is confirmed.
    fn stage_recovery(&mut self, key: (Vec<u8>, [u8; 32]), now: u64) -> Result<()> {
        let Some(s) = self.serves.get(&key) else {
            return Ok(());
        };
        let Some(grant) = s.grant.clone() else {
            return Ok(());
        };
        let (peer, expires_at) = (s.peer, s.expires_at);
        let group = key.0.clone();
        let gid = GroupId::new(group.clone());
        let intent = SendIntent::RecoverMembers {
            group_id: gid.clone(),
            members: vec![grant],
        };
        match self.host.engine.send(intent) {
            Ok(result) => {
                let fanout = self.host.freeze_result(&gid, result, now)?;
                let mut w = Collect::default();
                if let Some(mut f) = fanout {
                    let id = f.message_id().clone();
                    self.host.transmit(&mut f, now, &mut w)?;
                    if let Some(s) = self.serves.get_mut(&key) {
                        s.commit = Some(id);
                    }
                }
                self.dispatch(w, now)?;
                self.recovery_cooldown
                    .insert((group.clone(), peer), now + RECOVERY_COOLDOWN_MS);
                self.bump("recovery_committed");
                self.events.push(NodeEvent::MemberRecovered {
                    group: group.clone(),
                    member: peer,
                });
                self.drain_events()?;
                self.wake(&group, now);
            }
            Err(EngineError::GroupRecoveryUnsettled { .. }) => {
                self.bump("recovery_stage_unsettled");
                if let Some(s) = self.serves.get_mut(&key) {
                    s.retry_at = now + RECOVERY_RETRY_MS[0];
                }
            }
            Err(e) => {
                self.bump(refusal(&e));
                // The source moved on (or went): challenge again with the
                // current one, or drop the request.
                let device_key_hash = self
                    .serves
                    .get(&key)
                    .map(|s| s.source.device_key_hash)
                    .unwrap_or_default();
                match self
                    .host
                    .engine
                    .group_recovery_source(&gid, &member(&peer), &device_key_hash)
                {
                    Ok(source) => {
                        if let Some(s) = self.serves.get_mut(&key) {
                            s.source = source;
                            s.grant = None;
                        }
                        self.challenge(peer, &group, key.1, expires_at);
                    }
                    Err(_) => {
                        self.serves.remove(&key);
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether recovery work keeps the node busy.
    pub(super) fn recovery_busy(&self) -> bool {
        self.asks.values().any(|a| !a.parked)
            || self
                .serves
                .values()
                .any(|s| s.grant.is_some() && s.commit.is_none())
    }

    /// When recovery work next needs a tick.
    pub(super) fn recovery_wake(&self) -> Option<u64> {
        let asks = self
            .asks
            .values()
            .filter(|a| !a.parked)
            .map(|a| a.next_send.min(a.expires_at.saturating_mul(1000)));
        let serves = self
            .serves
            .values()
            .filter(|s| s.grant.is_some() && s.commit.is_none())
            .map(|s| s.retry_at);
        asks.chain(serves).min()
    }
}

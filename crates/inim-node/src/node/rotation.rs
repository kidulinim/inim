//! Credential rotation (ADR-005 step 10, spec §6.5 step 8, as amended by
//! ADR-025 "Capacity of a lane"; Phase 4 WP4 patch C1).
//!
//! After an enrollment the inviter (one-time invitation or link) still reads
//! the invitee's lane with `kAB`, a key the invitee made and whose private
//! half crossed the network. As soon as the 1:1 group is established the
//! inviter makes `kAB'` and sends its public half in that group
//! (`inim.transport.rotate.v1`, `NewKey`). The invitee **replaces** `kAB` by
//! `kAB'` on its lane's client list in one version (no second key, so a full
//! lane rotates its last contact too), and after E3 for that version answers
//! `Applied`; the inviter then replaces its credential (A5). A bootstrap key
//! not rotated by the end of its window leaves the invitee's list; the
//! inviter is told and keeps trying; a later `NewKey` still puts its key on.
//!
//! The protocol itself is symmetric: any contact may replace its own client
//! key on my lane (`NewKey`, a growing `seq`); only the inviter starts one
//! by itself. Both messages count only in the 1:1 group of the two.
//!
//! A router that refuses the rotation's A3 (E8 with its version) gets a
//! newer client-list version after a backoff; one that refuses an A5 on a
//! lane within [`A5_ANSWER_MS`] of a rotation's A5 there gets that A5 again
//! (E8 names no remote; the transport answers an action at once). Both stop
//! at a restart, whose state resync emits every A3 and A5 anyway.

use std::collections::BTreeSet;

use inim_transport_api::{ActionKind, LocalId, Version};

use inim_i2cp::keys::x25519_public;
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::cgka_traits::engine::CgkaEngine;
use inim_mls::cgka_traits::types::GroupId;
use inim_wire::contact::{
    ContactCard, D_TAG_ROTATE, EXPIRY_SKEW_S, Rotate, RotateStep, is_usable_x25519,
};
use zeroize::Zeroizing;

use super::dests::card_remote;
use super::enroll::{CLAIM_ESTABLISHED, refused};
use super::{CrashPoint, Node, NodeEvent, member, random32};
use crate::db::{Db, InboxRow, PeerLaneRow, RotationRow};
use crate::profile::INIM_APP_KIND;
use crate::{Dest, FIRST_RETRY_MS, NodeError, Npub, RETRY_CAP_MS, Result};

pub(super) const OUT: &str = "out";
pub(super) const IN: &str = "in";
pub(super) const SENT: &str = "sent";
const DONE: &str = "done";
pub(super) const WAITING: &str = "waiting";
const CONFIRMED: &str = "confirmed";
pub(super) const EXPIRED: &str = "expired";

/// A refused A3 or A5 of a local Destination waiting to go out again
/// (memory only): an A3 that a rotation or an enrollment waits for; an A5
/// by its remote's hash, whose credential my desired state still holds
/// (patch D1: matched by E8's `remote`, no time window).
#[derive(Debug, Default)]
pub(super) struct RotationRetry {
    due: Option<u64>,
    attempt: u32,
    clients: bool,
    creds: BTreeSet<Dest>,
}

impl Node {
    pub(super) fn peer_lane(&self, npub: &Npub) -> Result<Option<PeerLaneRow>> {
        Ok(self.db.peer_lanes()?.into_iter().find(|p| p.npub == *npub))
    }

    /// Whether `group` has exactly two members, me and `peer`, and is no
    /// conversation of before: what either says there about its keys and its
    /// addresses counts for nothing any more.
    pub(super) fn one_to_one(&self, group: &[u8], peer: &Npub) -> bool {
        !self.is_former(group) && self.two_of_us(group, peer)
    }

    pub(super) fn two_of_us(&self, group: &[u8], peer: &Npub) -> bool {
        self.host
            .engine
            .members(&GroupId::new(group.to_vec()))
            .is_ok_and(|ms| {
                let ids: BTreeSet<Vec<u8>> = ms.iter().map(|m| m.id.as_slice().to_vec()).collect();
                ids.len() == 2
                    && ids.contains(self.me.as_slice())
                    && ids.contains(member(peer).as_slice())
            })
    }

    fn rotate_event(&self, r: &Rotate, created_at: u64) -> Result<MarmotAppEvent> {
        let content = r.to_content().map_err(|e| refused(&e))?;
        Ok(MarmotAppEvent::new(
            hex::encode(self.npub),
            created_at,
            INIM_APP_KIND,
            vec![vec!["d".into(), D_TAG_ROTATE.into()]],
            content,
        ))
    }

    fn send_rotate(&mut self, group: &[u8], r: &Rotate, created_at: u64, now: u64) -> Result<()> {
        let ev = self.rotate_event(r, created_at)?;
        match self.send_app_event(group, &ev, now) {
            Err(NodeError::Crashed(p)) => Err(NodeError::Crashed(p)),
            Err(_) => {
                self.bump("rotation_send_failed");
                Ok(())
            }
            Ok(()) => Ok(()),
        }
    }

    // ------------------------------------------------- the key's holder

    /// The inviter's 1:1 group with `npub` is established: the bootstrap
    /// credential is replaced by one of its own.
    pub(super) fn start_rotation(&mut self, npub: &Npub, group: &[u8], now: u64) -> Result<()> {
        let Some(p) = self.peer_lane(npub)? else {
            return Ok(());
        };
        if p.inviter != Some(self.npub) || p.bootstrap_until.is_none() {
            return Ok(());
        }
        if self.db.rotation(npub, OUT)?.is_some() {
            return Ok(());
        }
        let now_s = now / 1000;
        let row = RotationRow {
            npub: *npub,
            dir: OUT.into(),
            seq: 1,
            key: Some(Zeroizing::new(random32())),
            group_id: Some(group.to_vec()),
            wait_version: None,
            sent_at: Some(now_s),
            state: SENT.into(),
            overdue: false,
        };
        self.db.tx(|c| Db::put_rotation(c, &row, now_s))?;
        self.bump("rotation_started");
        self.hit(CrashPoint::RotateAfterPersisted)?;
        self.send_new_key(&row, now)
    }

    fn send_new_key(&mut self, r: &RotationRow, now: u64) -> Result<()> {
        let (Some(key), Some(group), Some(at)) = (&r.key, &r.group_id, r.sent_at) else {
            return Ok(());
        };
        let msg = Rotate {
            seq: r.seq,
            step: RotateStep::NewKey {
                key: x25519_public(key),
            },
        };
        self.send_rotate(&group.clone(), &msg, at, now)
    }

    /// `Applied` from the peer: my credential becomes the new key (A5).
    fn rotate_applied(&mut self, p: &PeerLaneRow, seq: u64, now: u64) -> Result<()> {
        let Some(r) = self.db.rotation(&p.npub, OUT)? else {
            self.bump("rotate_applied_unexpected");
            return Ok(());
        };
        if r.seq != seq || r.state != SENT {
            self.bump(if r.seq == seq && r.state == DONE {
                "rotate_duplicate"
            } else {
                "rotate_applied_unexpected"
            });
            return Ok(());
        }
        let Some(key) = r.key.clone() else {
            return Ok(());
        };
        let card = ContactCard::decode(&p.card).map_err(|e| refused(&e))?;
        let now_s = now / 1000;
        self.db.tx(|c| {
            Db::set_credential(c, &p.npub, &key)?;
            Db::put_rotation(
                c,
                &RotationRow {
                    key: None,
                    state: DONE.into(),
                    ..r.clone()
                },
                now_s,
            )
        })?;
        self.bump("rotation_done");
        self.emit_credential(p.local_id, card_remote(&card), *key);
        self.tell(NodeEvent::CredentialRotated { npub: p.npub });
        Ok(())
    }

    // ------------------------------------------------ the lane's owner

    /// `NewKey` from the peer: its client key on my lane is replaced in one
    /// client-list version; `Applied` follows E3 for it.
    fn rotate_in(
        &mut self,
        p: &PeerLaneRow,
        group: &[u8],
        seq: u64,
        key: [u8; 32],
        now: u64,
    ) -> Result<()> {
        if let Some(c) = self.db.rotation(&p.npub, IN)? {
            if c.seq > seq || (c.seq == seq && c.key.as_deref() != Some(&key)) {
                self.bump("rotate_stale");
                return Ok(());
            }
            if c.seq == seq {
                self.bump("rotate_duplicate");
                if c.state == CONFIRMED {
                    self.send_applied(&c, now)?;
                }
                return Ok(());
            }
        }
        let lane = p.local_id;
        let own = self.dest(lane)?.keys.x25519_ls_key().map(x25519_public);
        if !is_usable_x25519(&key) || own == Some(key) {
            self.bump("rotate_bad_key");
            return Ok(());
        }
        if self.db.client_key_in_use(&key, &p.npub)? {
            self.bump("rotate_key_in_use");
            return Ok(());
        }
        let now_s = now / 1000;
        let npub = p.npub;
        let group = group.to_vec();
        self.db.tx(|c| {
            Db::set_client_key(c, &npub, &key)?;
            Db::bump_clients(c, lane)?;
            let v: i64 = c.query_row(
                "SELECT clients_version FROM local_dest WHERE id = ?1",
                [lane],
                |r| r.get(0),
            )?;
            Db::put_rotation(
                c,
                &RotationRow {
                    npub,
                    dir: IN.into(),
                    seq,
                    key: Some(Zeroizing::new(key)),
                    group_id: Some(group.clone()),
                    wait_version: Some(v as u64),
                    sent_at: None,
                    state: WAITING.into(),
                    overdue: false,
                },
                now_s,
            )
        })?;
        self.reload_dests()?;
        self.bump("rotation_applying");
        self.hit(CrashPoint::RotateAfterApplied)?;
        self.emit_clients(lane)?;
        self.send_ready_rotations(now)
    }

    fn send_applied(&mut self, r: &RotationRow, now: u64) -> Result<()> {
        let Some(group) = r.group_id.clone() else {
            return Ok(());
        };
        let msg = Rotate {
            seq: r.seq,
            step: RotateStep::Applied,
        };
        self.send_rotate(&group, &msg, now / 1000, now)
    }

    /// The rotations whose new key a verified LeaseSet holds (E3): their
    /// `Applied` goes out (then the state is stored: after a crash in
    /// between it goes out again, which the holder ignores).
    pub(super) fn send_ready_rotations(&mut self, now: u64) -> Result<()> {
        let lanes: Vec<PeerLaneRow> = self.db.peer_lanes()?;
        for r in self.db.rotations()? {
            if r.dir != IN || r.state != WAITING {
                continue;
            }
            let Some(p) = lanes.iter().find(|p| p.npub == r.npub) else {
                continue;
            };
            let verified = self.verified.get(&p.local_id).copied().unwrap_or(0);
            if !r.wait_version.is_some_and(|w| verified >= w) {
                continue;
            }
            self.send_applied(&r, now)?;
            self.db.tx(|c| {
                Db::put_rotation(
                    c,
                    &RotationRow {
                        state: CONFIRMED.into(),
                        ..r.clone()
                    },
                    now / 1000,
                )
            })?;
            self.bump("rotation_confirmed");
            self.tell(NodeEvent::CredentialRotated { npub: r.npub });
        }
        Ok(())
    }

    // ------------------------------------------------------- the inbox

    /// A `inim.transport.rotate.v1` payload from `author` (its MLS sender).
    fn on_rotate(&mut self, group: &[u8], author: Npub, content: &str, now: u64) -> Result<()> {
        let r = Rotate::from_content(content);
        self.payload_of(author, r.as_ref().err(), now)?;
        let r = match r {
            Ok(r) => r,
            Err(_) => {
                self.bump("rotate_invalid");
                return Ok(());
            }
        };
        if !self.one_to_one(group, &author) {
            self.bump("rotate_not_one_to_one");
            return Ok(());
        }
        let Some(p) = self.peer_lane(&author)? else {
            self.bump("rotate_not_contact");
            return Ok(());
        };
        match r.step {
            RotateStep::NewKey { key } => self.rotate_in(&p, group, r.seq, key, now),
            RotateStep::Applied => self.rotate_applied(&p, r.seq, now),
        }
    }

    /// Handles the stored INIM app payloads (idempotent), each deleted once
    /// handled. Not re-entered from inside itself.
    pub(super) fn process_app_inbox(&mut self, now: u64) -> Result<()> {
        if self.in_app_inbox {
            return Ok(());
        }
        self.in_app_inbox = true;
        let r = self.process_app_inbox_inner(now);
        self.in_app_inbox = false;
        r
    }

    fn process_app_inbox_inner(&mut self, now: u64) -> Result<()> {
        for row in self.db.inbox()? {
            let InboxRow {
                group_id,
                app_event_id,
                author,
                d_tag,
                content,
            } = row;
            if d_tag == D_TAG_ROTATE {
                self.on_rotate(&group_id, author, &content, now)?;
            } else if d_tag == inim_wire::contact::D_TAG_CARD_UPDATE {
                self.on_card_update(&group_id, author, &content, now)?;
            } else if d_tag == inim_wire::contact::D_TAG_OFFER {
                self.on_offer(&group_id, author, &content, now)?;
            } else if d_tag == inim_wire::read::D_TAG_READ {
                self.on_read(&group_id, author, &content, now)?;
            } else if d_tag == inim_wire::stream::D_TAG_STREAM_KEY {
                self.on_stream_key(&group_id, author, &content, now)?;
            }
            self.db.inbox_done(&group_id, &app_event_id)?;
        }
        Ok(())
    }

    // -------------------------------------------------------- timers

    /// The end of a bootstrap window: on the lane's owner the unrotated key
    /// leaves the list (spec §6.5 step 8); the holder is told once and keeps
    /// trying.
    pub(super) fn rotation_tick(&mut self, now: u64) -> Result<()> {
        self.rotation_retries(now)?;
        let now_s = now / 1000;
        for p in self.db.peer_lanes()? {
            let Some(until) = p.bootstrap_until else {
                continue;
            };
            if p.inviter == Some(self.npub) {
                if now_s > until + EXPIRY_SKEW_S
                    && let Some(r) = self.db.rotation(&p.npub, OUT)?
                    && r.state == SENT
                    && !r.overdue
                {
                    self.db.tx(|c| {
                        Db::put_rotation(
                            c,
                            &RotationRow {
                                overdue: true,
                                ..r.clone()
                            },
                            now_s,
                        )
                    })?;
                    self.bump("rotation_overdue");
                    self.tell(NodeEvent::RotationOverdue { npub: p.npub });
                }
            } else if now_s > until {
                let lane = p.local_id;
                let npub = p.npub;
                self.db.tx(|c| {
                    Db::end_bootstrap(c, &npub)?;
                    Db::put_rotation(
                        c,
                        &RotationRow {
                            npub,
                            dir: IN.into(),
                            seq: 0,
                            key: None,
                            group_id: None,
                            wait_version: None,
                            sent_at: None,
                            state: EXPIRED.into(),
                            overdue: false,
                        },
                        now_s,
                    )?;
                    Db::bump_clients(c, lane)
                })?;
                self.reload_dests()?;
                self.emit_clients(lane)?;
                self.bump("bootstrap_expired");
                self.tell(NodeEvent::BootstrapExpired { npub });
            }
        }
        Ok(())
    }

    /// E8 for one of my actions: an A3 that a rotation or an enrollment
    /// waits for (by its version), or an A5 whose credential my desired
    /// state holds for E8's `remote` on that Destination (a peer's of a
    /// lane, an invitation's I used, a claim's at my enrollment or link
    /// Destination; at any time: after a router reconnection the
    /// transport's replay can be refused long after the node's A5), goes
    /// out again after a backoff.
    pub(super) fn rotation_refused(
        &mut self,
        id: LocalId,
        action: ActionKind,
        version: Option<Version>,
        remote: Option<Dest>,
        now: u64,
    ) -> Result<()> {
        let mut clients = false;
        let mut creds = BTreeSet::new();
        match action {
            ActionKind::A3 => {
                let Some(v) = version else {
                    return Ok(());
                };
                let lanes = self.db.peer_lanes()?;
                let rotation = self.db.rotations()?.iter().any(|r| {
                    r.dir == IN
                        && r.state == WAITING
                        && r.wait_version == Some(v)
                        && lanes.iter().any(|p| p.npub == r.npub && p.local_id == id)
                });
                let enrollment = self.enroll_waits(id, Some(v))?;
                if !rotation && !enrollment {
                    return Ok(());
                }
                self.bump(if rotation {
                    "rotation_retry"
                } else {
                    "enroll_retry"
                });
                clients = true;
            }
            ActionKind::A5 => {
                let held = match remote {
                    Some(h) => self
                        .credentials_of(id)?
                        .iter()
                        .any(|(r, _)| r.hash() == h)
                        .then_some(h),
                    None => None,
                };
                let Some(h) = held else {
                    self.bump("refused_a5_unmatched");
                    return Ok(());
                };
                self.bump(if self.rotated_for(&h)? {
                    "rotation_retry"
                } else {
                    "a5_retry"
                });
                creds.insert(h);
            }
            _ => return Ok(()),
        }
        let r = self.rotation_retry.entry(id).or_default();
        r.clients |= clients;
        r.creds.extend(creds);
        let delay = FIRST_RETRY_MS
            .saturating_mul(1u64 << r.attempt.min(16))
            .min(RETRY_CAP_MS);
        r.attempt = r.attempt.saturating_add(1);
        r.due = Some(now + delay);
        self.refresh_enroll_wake()
    }

    /// Whether the credential I hold for the Destination `h` is one my
    /// rotation toward its owner replaced (counters only).
    fn rotated_for(&self, h: &Dest) -> Result<bool> {
        let Some(npub) = self.by_dest.get(h) else {
            return Ok(false);
        };
        Ok(self
            .db
            .rotation(npub, OUT)?
            .is_some_and(|r| r.state == DONE))
    }

    /// E3 for `lane`: a refused A3 of it no longer backs off.
    pub(super) fn rotation_verified(&mut self, lane: LocalId) {
        if let Some(r) = self.rotation_retry.get_mut(&lane)
            && !r.clients
            && r.creds.is_empty()
        {
            self.rotation_retry.remove(&lane);
        }
    }

    fn rotation_retries(&mut self, now: u64) -> Result<()> {
        let due: Vec<LocalId> = self
            .rotation_retry
            .iter()
            .filter(|(_, r)| r.due.is_some_and(|d| d <= now))
            .map(|(l, _)| *l)
            .collect();
        for lane in due {
            let Some(r) = self.rotation_retry.get_mut(&lane) else {
                continue;
            };
            r.due = None;
            let clients = std::mem::take(&mut r.clients);
            let creds = std::mem::take(&mut r.creds);
            let lanes = self.db.peer_lanes()?;
            if clients {
                let rotation = self.db.rotations()?.iter().any(|r| {
                    r.dir == IN
                        && r.state == WAITING
                        && lanes.iter().any(|p| p.npub == r.npub && p.local_id == lane)
                });
                if rotation || self.enroll_waits(lane, None)? {
                    self.db.tx(|c| Db::bump_clients(c, lane))?;
                    self.reload_dests()?;
                    self.bump(if rotation {
                        "rotation_a3_again"
                    } else {
                        "enroll_a3_again"
                    });
                    self.emit_clients(lane)?;
                }
            }
            if !creds.is_empty() {
                // the credential my desired state holds for it now,
                // whatever its origin; none any more: nothing to send
                let held = self.credentials_of(lane)?;
                for h in creds {
                    let Some((remote, key)) = held.iter().find(|(r, _)| r.hash() == h) else {
                        continue;
                    };
                    self.bump(if self.rotated_for(&h)? {
                        "rotation_a5_again"
                    } else {
                        "a5_again"
                    });
                    self.emit_credential(lane, remote.clone(), **key);
                }
            }
        }
        Ok(())
    }

    /// When the next rotation timer is due (seconds), for the enrollment
    /// wake.
    pub(super) fn rotation_wakes(&self) -> Result<Vec<u64>> {
        let mut out: Vec<u64> = self
            .rotation_retry
            .values()
            .filter_map(|r| r.due.map(|d| d.div_ceil(1000)))
            .collect();
        for p in self.db.peer_lanes()? {
            let Some(until) = p.bootstrap_until else {
                continue;
            };
            if p.inviter == Some(self.npub) {
                if self
                    .db
                    .rotation(&p.npub, OUT)?
                    .is_some_and(|r| r.state == SENT && !r.overdue)
                {
                    out.push(until + EXPIRY_SKEW_S + 1);
                }
            } else {
                out.push(until + 1);
            }
        }
        Ok(out)
    }

    /// After a start: a rotation not begun before a crash begins (in the
    /// contact's conversation: an earlier enrollment of it made another); a
    /// `NewKey` never stored goes out again; the inbox is handled.
    pub(super) fn rotation_resume(&mut self, now: u64) -> Result<()> {
        for c in self.db.claims()? {
            if c.state == CLAIM_ESTABLISHED
                && let Some(g) = c.group_id.clone()
                && self.conversation_with(&c.claimant)?.as_ref() == Some(&g)
            {
                self.start_rotation(&c.claimant, &g, now)?;
            }
        }
        for r in self.db.rotations()? {
            if r.dir == OUT
                && r.state == SENT
                && let (Some(group), Some(at), Some(key)) = (&r.group_id, r.sent_at, &r.key)
            {
                let msg = Rotate {
                    seq: r.seq,
                    step: RotateStep::NewKey {
                        key: x25519_public(key),
                    },
                };
                let id = self.rotate_event(&msg, at)?.id;
                if !self.db.has_own_message(group, &id)? {
                    self.bump("rotation_resent");
                    self.send_new_key(&r, now)?;
                }
            }
        }
        self.process_app_inbox(now)
    }
}

//! Revoking a contact's access to my lane (spec §7.9 B) with its typed
//! result (B.7, ADR-025 "The typed revocation result"), and the blocklist
//! (ADR-005 "Protocol — public contact link": block, unblock).
//!
//! A revocation ends the contact's streams (A11), runs steps 3 and 4 then (A4 without the contact's statics,
//! A6 of its credential), then step 2 (A3 without its client key), and is
//! persisted before any of them is handed out (B.5): after a restart the
//! lane's full desired state no longer holds the contact, and A6 is handed
//! out again until it is answered.

use inim_transport_api::{ActionKind, LocalId, Version};
use inim_wire::contact::ContactCard;

use super::dests::card_remote;
use super::enroll::{
    CLAIM_ACCEPTED, CLAIM_ANSWERED, CLAIM_CLOSED, CLAIM_PENDING, IN_ACCEPTED, IN_ACK, IN_REQUESTED,
    refused,
};
use super::{CrashPoint, Node, NodeEvent};
use crate::db::{ClaimRow, Db, RevocationRow};
use crate::{Dest, NodeError, Npub, Result};

pub(super) const REV_PENDING: &str = "pending";
pub(super) const REV_APPLIED: &str = "applied";
const REV_CONFIRMED: &str = "router_confirmed";
const REV_FAILED: &str = "failed";

/// Where a revocation stands (§7.9 B.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevocationState {
    /// Handed out; not every answer is in.
    Pending,
    /// The router removed the statics (E4) and the credential (E9); the
    /// client list without the key is not confirmed yet.
    Applied,
    /// …and a LeaseSet without the key was verified (E3, F-5): success.
    RouterConfirmed,
    /// The transport refused one of its actions (E8).
    Failed,
}

/// The typed result of a revocation (§7.9 B.7, ADR-025).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevocationStatus {
    pub state: RevocationState,
    /// E4 and E9 are in.
    pub applied: bool,
    /// The sessions the router closed: E4's and E9's added.
    pub sessions_closed: u64,
    /// E3 for the client list without the key, after `applied`.
    pub router_confirmed: bool,
    /// Neither confirmed nor failed yet.
    pub pending: bool,
}

/// An answer of the transport that may concern a revocation.
pub(super) enum Answer {
    /// E4.
    Allowlist {
        version: Version,
        sessions_closed: u64,
    },
    /// E9.
    Cleared {
        remote_hash: Dest,
        sessions_closed: u64,
    },
    /// E3.
    Republished(Version),
    /// E8 (`remote`: the refused A5's, A6's or A7's, ADR-025 as amended on
    /// 2026-12-20).
    Refused {
        action: ActionKind,
        version: Option<Version>,
        remote: Option<Dest>,
    },
}

fn status_of(r: &RevocationRow) -> RevocationStatus {
    let state = match r.state.as_str() {
        REV_FAILED => RevocationState::Failed,
        REV_CONFIRMED => RevocationState::RouterConfirmed,
        REV_APPLIED => RevocationState::Applied,
        _ => RevocationState::Pending,
    };
    RevocationStatus {
        state,
        applied: r.allowlist_applied && r.cleared,
        sessions_closed: r.sessions_closed,
        router_confirmed: state == RevocationState::RouterConfirmed,
        pending: matches!(state, RevocationState::Pending | RevocationState::Applied),
    }
}

/// The state its answers give a revocation that has not failed.
fn derived(r: &RevocationRow) -> &'static str {
    let applied = r.allowlist_applied && r.cleared;
    if applied && r.republished {
        REV_CONFIRMED
    } else if applied {
        REV_APPLIED
    } else {
        REV_PENDING
    }
}

impl Node {
    /// Revokes a contact's access to my lane (§7.9 B): in one transaction
    /// the contact leaves its lane (`peer_lane`) and the revocation is
    /// persisted; then the contact's statics leave the lane's allowlist
    /// (A4), its credential my key ring (A6), its client key the lane's
    /// client list (A3), in that order, each with a new version; nothing
    /// more goes out to it (as [`Self::set_access`] `false`). The lane's
    /// other contacts do not change. Calling it again for a revoked contact
    /// changes nothing and hands out nothing; an npub that never was a
    /// contact in a lane is refused (`not_a_contact`). The result is
    /// followed with [`Self::revocation_status`] and
    /// [`NodeEvent::RevocationChanged`].
    pub fn revoke_contact(&mut self, npub: &Npub, now: u64) -> Result<()> {
        self.begin(now)?;
        if !self.revoke_inner(npub, now)? {
            let revoked = self.db.revocations()?.iter().any(|r| r.npub == *npub);
            if !revoked {
                return Err(NodeError::Refused("not_a_contact"));
            }
            self.bump("revoke_repeated");
            return Ok(());
        }
        self.pump(now)
    }

    /// The typed result of the latest revocation of `npub`.
    pub fn revocation_status(&self, npub: &Npub) -> Result<Option<RevocationStatus>> {
        Ok(self
            .db
            .revocations()?
            .iter()
            .rev()
            .find(|r| r.npub == *npub)
            .map(status_of))
    }

    /// Blocks an npub (ADR-005): its requests are dropped on every link and
    /// at the enrollment Destination, its queued and in-flight requests are
    /// deleted (an accepted one rolled back), my own requests to it end, and
    /// if it is a contact its access is revoked (§7.9 B). The links keep
    /// working for everyone else.
    pub fn block(&mut self, npub: &Npub, now: u64) -> Result<()> {
        self.begin(now)?;
        if *npub == self.npub {
            return Err(NodeError::Refused("own_npub"));
        }
        self.db.tx(|c| Db::block(c, npub, now / 1000))?;
        self.bump("blocked");
        self.apply_block(npub, now)?;
        self.refresh_enroll_wake()?;
        self.pump(now)
    }

    /// Removes an npub from the blocklist. A revoked access stays revoked:
    /// it comes back only with a new enrollment.
    pub fn unblock(&mut self, npub: &Npub, now: u64) -> Result<()> {
        self.begin(now)?;
        self.db.tx(|c| Db::unblock(c, npub))?;
        self.bump("unblocked");
        self.pump(now)
    }

    /// The blocklist (npubs only).
    pub fn blocklist(&self) -> Result<Vec<Npub>> {
        self.db.blocklist()
    }

    fn apply_block(&mut self, npub: &Npub, now: u64) -> Result<()> {
        self.stop_enrollments_with(npub, now)?;
        self.box_block(npub, now)?;
        // no offer to it, none of its offers kept (patch C2)
        self.db.tx(|c| {
            Db::delete_offer_out(c, npub)?;
            Db::delete_offer_in(c, npub)?;
            // the one it said in a group (that of a contact goes with its
            // access)
            if self.dest_of.contains_key(npub) {
                return Ok(());
            }
            Db::forget_stream_key(c, npub)
        })?;
        self.revoke_inner(npub, now)?;
        Ok(())
    }

    /// Every enrollment in progress with `npub` ends: as owner, its pending
    /// requests are deleted, an accepted one rolled back, an answer not
    /// sent; as requester, my requests to its invitations and links end.
    fn stop_enrollments_with(&mut self, npub: &Npub, now: u64) -> Result<()> {
        for c in self.db.claims()? {
            if c.claimant != *npub {
                continue;
            }
            match c.state.as_str() {
                CLAIM_PENDING => self.drop_claim(&c, now)?,
                CLAIM_ACCEPTED => self.roll_back_claim(&c, "blocked", now)?,
                CLAIM_ANSWERED => self.close_answer(&c, now)?,
                _ => {}
            }
        }
        self.end_asked_again(npub, now)?;
        self.db.tx(|c| Db::delete_asked_again(c, npub))?;
        for r in self.db.invite_ins()? {
            let live = [IN_REQUESTED, IN_ACK, IN_ACCEPTED].contains(&r.state.as_str());
            if r.inviter == *npub && live {
                self.end_request(&r, Some("blocked"), now)?;
            }
        }
        Ok(())
    }

    /// A `consumed` or `expired` answer that is not to go out.
    fn close_answer(&mut self, c: &ClaimRow, now: u64) -> Result<()> {
        let now_s = now / 1000;
        let hash = inim_wire::contact::EnrollReq::decode(&c.request)
            .map(|r| card_remote(&r.card).hash())
            .ok();
        let dest = self.claim_dest(c)?;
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
        if let (Some(d), Some(h)) = (dest, hash) {
            if let Some(f) = c.resp_frame {
                let pk = self.pair_key(d, h);
                self.elink.remove(&pk, &f);
            }
            self.release_remote(d, h)?;
        }
        Ok(())
    }

    /// §7.9 B for a contact placed in one of my lanes; `false` if `npub`
    /// is none.
    pub(super) fn revoke_inner(&mut self, npub: &Npub, now: u64) -> Result<bool> {
        self.revoke_and(npub, false, now)
    }

    /// [`Self::revoke_inner`]; `again`: I agreed to add the contact again,
    /// so its conversation is closed with its access, and what waits there
    /// fails for that reason.
    pub(super) fn revoke_and(&mut self, npub: &Npub, again: bool, now: u64) -> Result<bool> {
        let now_s = now / 1000;
        let Some(p) = self.db.peer_lanes()?.into_iter().find(|p| p.npub == *npub) else {
            return Ok(false);
        };
        let card = ContactCard::decode(&p.card).map_err(|e| refused(&e))?;
        let remote_hash = card_remote(&card).hash();
        let lane = p.local_id;
        let ends = if again {
            Some((self.conversation_to_close(npub)?, self.groups_shared(npub)?))
        } else {
            None
        };
        let had_streams = self.has_stream_keys(npub)?;
        let row = self.db.tx(|c| {
            Db::mark_revoked(c, npub)?;
            if let Some((group, shared)) = &ends {
                Db::put_groups_before(c, npub, shared)?;
                Db::close_conversation(c, npub, group.as_deref(), now_s)?;
            }
            Db::bump_allowlist(c, lane)?;
            Db::bump_clients(c, lane)?;
            let (cv, av): (i64, i64) = c.query_row(
                "SELECT clients_version, allowlist_version FROM local_dest WHERE id = ?1",
                [lane],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let mut r = RevocationRow {
                id: 0,
                npub: *npub,
                local_id: lane,
                remote_hash,
                allowlist_version: av as u64,
                clients_version: cv as u64,
                allowlist_applied: false,
                cleared: false,
                republished: false,
                sessions_closed: 0,
                state: REV_PENDING.into(),
            };
            r.id = Db::insert_revocation(c, &r, now_s)?;
            Ok(r)
        })?;
        self.reload_dests()?;
        self.bump("contact_revoked");
        self.hit(CrashPoint::RevokeAfterPersisted)?;
        // Its streams end first (A11), without a packet. Then steps 3 and 4,
        // then step 2 (E-5).
        self.emit_stream_clear(had_streams, lane, remote_hash);
        self.stream_over(npub);
        self.emit_allowlist(lane)?;
        self.emit_clear(lane, remote_hash);
        self.emit_clients(lane)?;
        if let Some((group, _)) = ends {
            self.conversation_closed(npub, group, now)?;
        }
        self.refuse_peer(*npub, now)?;
        if let Some(d) = self.dest_of.remove(npub) {
            self.by_dest.remove(&d);
        }
        self.lane_of.remove(npub);
        self.forget_protocol(npub)?;
        self.end_unfinished(npub, now)?;
        self.tell(NodeEvent::RevocationChanged {
            npub: *npub,
            status: status_of(&row),
        });
        Ok(true)
    }

    /// An answer of the transport for `id`, applied to its revocations not
    /// yet settled (ADR-025: `applied` from E4 and E9, `router_confirmed`
    /// from E3, `failed` from E8). One E4 answers every allowlist version
    /// up to its own; its `sessions_closed` goes to the newest revocation it
    /// answers, the one whose A4 it is.
    pub(super) fn revocation_answer(&mut self, id: LocalId, a: Answer, now: u64) -> Result<()> {
        let rows: Vec<RevocationRow> = self
            .db
            .revocations()?
            .into_iter()
            .filter(|r| r.local_id == id && (r.state == REV_PENDING || r.state == REV_APPLIED))
            .collect();
        if rows.is_empty() {
            return Ok(());
        }
        let e4_target = match &a {
            Answer::Allowlist { version, .. } => rows
                .iter()
                .filter(|r| !r.allowlist_applied && r.allowlist_version <= *version)
                .map(|r| r.id)
                .max(),
            _ => None,
        };
        let mut e9_taken = false;
        for old in rows {
            let mut r = old.clone();
            match &a {
                Answer::Allowlist {
                    version,
                    sessions_closed,
                } => {
                    if !r.allowlist_applied && r.allowlist_version <= *version {
                        r.allowlist_applied = true;
                        if Some(r.id) == e4_target {
                            r.sessions_closed += sessions_closed;
                        }
                    }
                }
                Answer::Cleared {
                    remote_hash,
                    sessions_closed,
                } => {
                    if !r.cleared && r.remote_hash == *remote_hash {
                        r.cleared = true;
                        if !e9_taken {
                            r.sessions_closed += sessions_closed;
                            e9_taken = true;
                        }
                    }
                }
                Answer::Republished(v) => {
                    if !r.republished && r.clients_version <= *v {
                        r.republished = true;
                    }
                }
                Answer::Refused {
                    action,
                    version,
                    remote,
                } => {
                    let failed = match action {
                        ActionKind::A4 => {
                            !r.allowlist_applied
                                && version.is_some_and(|v| r.allowlist_version <= v)
                        }
                        ActionKind::A3 => {
                            !r.republished && version.is_some_and(|v| r.clients_version <= v)
                        }
                        // only the revocation whose credential it was
                        ActionKind::A6 => !r.cleared && remote.is_none_or(|h| h == r.remote_hash),
                        _ => false,
                    };
                    if failed {
                        r.state = REV_FAILED.into();
                    }
                }
            }
            if r.state != REV_FAILED {
                r.state = derived(&r).into();
            }
            if r != old {
                self.db.tx(|c| Db::update_revocation(c, &r, now / 1000))?;
                if r.state != old.state {
                    self.bump(match r.state.as_str() {
                        REV_FAILED => "revocation_failed",
                        REV_CONFIRMED => "revocation_confirmed",
                        _ => "revocation_applied",
                    });
                    self.tell(NodeEvent::RevocationChanged {
                        npub: r.npub,
                        status: status_of(&r),
                    });
                }
            }
        }
        Ok(())
    }

    /// After a start: a block persisted just before a crash is carried out;
    /// A6 of an unanswered revocation goes out again (the lane's full state
    /// already left the contact out). The contact may have been added again
    /// since, at the same Destination: A6 takes whatever key the router has
    /// for that, so the new one follows it.
    pub(super) fn revoke_resume(&mut self, now: u64) -> Result<()> {
        for npub in self.db.blocklist()? {
            let busy = self.db.claims()?.iter().any(|c| {
                c.claimant == npub
                    && [CLAIM_PENDING, CLAIM_ACCEPTED, CLAIM_ANSWERED].contains(&c.state.as_str())
            }) || self.db.invite_ins()?.iter().any(|r| {
                r.inviter == npub && [IN_REQUESTED, IN_ACK, IN_ACCEPTED].contains(&r.state.as_str())
            }) || self.db.peer_lanes()?.iter().any(|p| p.npub == npub)
                || self.waits_for_me(&npub)?
                || self.looks_for(&npub)?;
            if busy {
                self.apply_block(&npub, now)?;
            }
        }
        for r in self.db.revocations()? {
            if (r.state == REV_PENDING || r.state == REV_APPLIED) && !r.cleared {
                self.emit_clear(r.local_id, r.remote_hash);
                for (remote, key) in self.credentials_of(r.local_id)? {
                    if remote.hash() == r.remote_hash {
                        self.bump("revoke_key_after_clear");
                        self.emit_credential(r.local_id, remote, *key);
                    }
                }
            }
        }
        self.refresh_enroll_wake()
    }
}

//! Public contact links on the owner's side (ADR-005 "Protocol — public
//! contact link", patch B2): a multi-use invitation (mode `link`, policy
//! `ask`, `lk` public by design) on a link Destination of its own, a queue
//! of requests the owner accepts or rejects, and its limits.
//!
//! On arrival a request gets only the cheap checks (size, CBOR, signatures,
//! link id, binding, sender, blocklist, rate); its KeyPackage is validated
//! when the owner accepts it. From the acceptance on a link request follows
//! the inviter's states of a one-time invitation (module `enroll`); the
//! requester's side is the same as for a one-time invitation.

use inim_i2cp::keys::x25519_public;
use inim_transport_api::{LocalId, RemoteRef, Role};
use inim_wire::contact::{
    DestRef, EnrollReq, Invitation, InviteMode, Policy, StaticKey, request_hash,
};
use inim_wire::text::TextKind;

use super::dests::{card_remote, hash_of, new_dest_keys};
use super::enroll::{CLAIM_ACCEPTED, CLAIM_FAILED, CLAIM_PENDING, REPLACED, clean_text, refused};
use super::standing::Standing;
use super::{CrashPoint, Node, NodeEvent, random16, random32};
use crate::db::{ClaimRow, Db, LinkOutRow};
use crate::{Dest, NodeError, Result};

/// Active public links at once (ADR-005).
pub const MAX_LINKS: usize = 4;
/// New requests a link's queue takes per hour (ADR-005); more are dropped.
pub const LINK_RATE_PER_HOUR: u64 = 20;
/// Pending requests per link (ADR-005); beyond that the oldest expires.
pub const MAX_LINK_QUEUE: usize = 100;
/// How long a queued request lives, and the requester's bootstrap key with
/// it (ADR-005, ADR-025 "Capacity of a lane"): 14 days.
pub const LINK_REQUEST_S: u64 = 14 * 86_400;
/// The longest term of a link that has one: ten years.
pub const MAX_LINK_LIFETIME_S: u64 = 3_650 * 86_400;
const HOUR_S: u64 = 3_600;

pub(super) const LINK_ACTIVE: &str = "active";
const LINK_REVOKED: &str = "revoked";
const LINK_EXPIRED: &str = "expired";

/// How a new public link is made.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkOptions {
    /// Seconds until it expires; `None` (the default): until revoked.
    pub lifetime_s: Option<u64>,
    /// An optional name hint, shown unverified (text rule).
    pub name: Option<String>,
}

/// One of my public links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkView {
    pub id: [u8; 16],
    /// `inim://i/…`, to share.
    pub uri: String,
    /// `active`, `revoked`, `expired`.
    pub state: String,
    pub expires_at: Option<u64>,
    /// Requests waiting in its queue.
    pub waiting: usize,
}

impl Node {
    /// Creates a public link (ADR-005): a link Destination of its own with
    /// `lk` as its only client key, published at once. Returns its id and
    /// its URI.
    pub fn create_link(&mut self, o: &LinkOptions, now: u64) -> Result<([u8; 16], String)> {
        self.begin(now)?;
        let now_s = now / 1000;
        if (o.lifetime_s).is_some_and(|l| l == 0 || l > MAX_LINK_LIFETIME_S) {
            return Err(NodeError::Refused("link_lifetime"));
        }
        let active = self
            .db
            .links()?
            .iter()
            .filter(|l| l.state == LINK_ACTIVE)
            .count();
        if active >= MAX_LINKS {
            return Err(NodeError::Refused("links_full"));
        }
        let name = clean_text(o.name.as_deref(), TextKind::Name)?;
        let keys = new_dest_keys();
        let hash = hash_of(&keys);
        let remote = RemoteRef::of(&keys);
        let lk = random32();
        let link_id = random16();
        let expires_at = o.lifetime_s.map(|l| now_s + l);
        let mut inv = Invitation {
            mode: InviteMode::Link,
            npub: self.npub,
            id: link_id,
            dest: DestRef {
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
            key: lk,
            expires_at,
            policy: Policy::Ask,
            name,
            sig: [0; 64],
        };
        inv.sign(&self.secret(), &random32())
            .map_err(|e| refused(&e))?;
        let bytes = inv.encode().map_err(|e| refused(&e))?;
        let uri = inv.to_uri().map_err(|e| refused(&e))?;
        let row = LinkOutRow {
            link_id,
            local_id: None,
            lk_pub: x25519_public(&lk),
            invitation: bytes,
            expires_at,
            state: LINK_ACTIVE.into(),
        };
        let id = self.db.tx(|c| {
            let id = Db::insert_local_dest(c, Role::Link { link_id }, &keys, &hash, now_s)?;
            Db::insert_link(
                c,
                &LinkOutRow {
                    local_id: Some(id),
                    ..row.clone()
                },
                now_s,
            )?;
            Ok(id)
        })?;
        self.reload_dests()?;
        self.emit_full(id)?;
        self.bump("link_created");
        self.refresh_enroll_wake()?;
        self.pump(now)?;
        Ok((link_id, uri))
    }

    /// My public links, the ended ones included.
    pub fn links(&self) -> Result<Vec<LinkView>> {
        let claims = self.db.claims()?;
        let mut out = Vec::new();
        for l in self.db.links()? {
            let uri = Invitation::decode(&l.invitation)
                .and_then(|i| i.to_uri())
                .map_err(|e| refused(&e))?;
            let waiting = claims
                .iter()
                .filter(|c| c.link && c.id == l.link_id && c.state == CLAIM_PENDING)
                .count()
                + self.link_asked_again(&l.link_id)?;
            out.push(LinkView {
                id: l.link_id,
                uri,
                state: l.state,
                expires_at: l.expires_at,
                waiting,
            });
        }
        Ok(out)
    }

    /// Revokes a public link (ADR-005): its Destination stops publishing
    /// (A2), requests naming it are dropped; its queue stays for my
    /// decisions, and its keys until the last queued request is decided or
    /// expires. The other links and the contacts are not touched.
    pub fn revoke_link(&mut self, link_id: &[u8; 16], now: u64) -> Result<()> {
        self.begin(now)?;
        let Some(l) = self.db.link(link_id)? else {
            return Err(NodeError::Refused("no_link"));
        };
        if l.state != LINK_ACTIVE {
            return Err(NodeError::Refused("link_ended"));
        }
        self.db
            .tx(|c| Db::end_link(c, link_id, LINK_REVOKED, now / 1000))?;
        self.bump("link_revoked");
        self.sync_link_session(link_id)?;
        self.refresh_enroll_wake()?;
        self.pump(now)
    }

    /// Whether a link's Destination is to be open, and whether its keys are
    /// still needed: open while the link is active or an accepted request
    /// waits for its answer; kept while a request is pending too.
    pub(super) fn link_needs(&self, l: &LinkOutRow) -> Result<(bool, bool)> {
        let (mut accepted, mut pending) = (false, false);
        for c in self.db.claims()? {
            if c.link && c.id == l.link_id {
                accepted |= c.state == CLAIM_ACCEPTED;
                pending |= c.state == CLAIM_PENDING;
            }
        }
        pending |= self.link_asked_again(&l.link_id)? > 0;
        let open = l.state == LINK_ACTIVE || accepted;
        Ok((open, open || pending))
    }

    /// Brings the link Destination to what [`Self::link_needs`] says: A1
    /// with its full state (a revoked link answering an accepted request),
    /// A2, and its keys deleted once nothing needs them.
    pub(super) fn sync_link_session(&mut self, link_id: &[u8; 16]) -> Result<()> {
        let Some(l) = self.db.link(link_id)? else {
            return Ok(());
        };
        let Some(id) = l.local_id else {
            return Ok(());
        };
        let (open, keep) = self.link_needs(&l)?;
        let is_open = self.open_dests.contains(&id);
        if open && !is_open {
            self.emit_full(id)?;
            if l.state != LINK_ACTIVE {
                self.bump("link_reopened");
            }
        } else if !open && is_open {
            self.close_dest(id);
            self.bump("link_closed");
        }
        if !keep {
            self.db.tx(|c| Db::delete_local_dest(c, id))?;
            self.reload_dests()?;
            self.bump("link_keys_deleted");
        }
        Ok(())
    }

    /// Contacts that lost me and ask again through this link (patch D10).
    fn link_asked_again(&self, link_id: &[u8; 16]) -> Result<usize> {
        Ok(self
            .db
            .asked_again_all()?
            .iter()
            .filter_map(|r| r.waiting.as_ref())
            .filter(|w| w.link && w.id == *link_id)
            .count())
    }

    /// The queue of `link_id` changed: its Destination follows, and the
    /// application learns how many requests wait.
    pub(super) fn link_queue_changed(&mut self, link_id: &[u8; 16], _now: u64) -> Result<()> {
        self.sync_link_session(link_id)?;
        let waiting = self
            .db
            .claims()?
            .iter()
            .filter(|c| c.link && c.id == *link_id && c.state == CLAIM_PENDING)
            .count()
            + self.link_asked_again(link_id)?;
        self.tell(NodeEvent::LinkRequests {
            link_id: *link_id,
            waiting,
        });
        self.refresh_enroll_wake()
    }

    /// A request at a link Destination, after the checks every request gets
    /// (decode, signatures, time, inviter, binding, sender, own, blocklist).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn on_link_req(
        &mut self,
        lid: LocalId,
        link_id: [u8; 16],
        from: Dest,
        frame: [u8; 16],
        req: &EnrollReq,
        body: &[u8],
        now: u64,
    ) -> Result<()> {
        let now_s = now / 1000;
        let claimant = req.card.npub;
        if req.id != link_id {
            self.bump("enroll_unknown_id");
            return Ok(());
        }
        let Some(l) = self.db.link(&link_id)? else {
            self.bump("enroll_unknown_id");
            return Ok(());
        };
        if l.state != LINK_ACTIVE {
            // Open again only to answer an accepted request.
            self.bump("link_revoked");
            return Ok(());
        }
        if l.expires_at.is_some_and(|e| now_s > e) {
            self.bump("link_expired");
            return Ok(());
        }
        if now_s > req.created_at.saturating_add(LINK_REQUEST_S) {
            // Older than its requester's own window: nobody waits for it.
            self.bump("link_stale");
            return Ok(());
        }
        // later than the contact I hold: that contact has me no more (D10)
        let standing = self.standing(&claimant, req.created_at)?;
        let mut replaces: Option<ClaimRow> = None;
        // an acceptance to roll back first (its rollback clears the old
        // remote)
        let mut roll_back: Option<ClaimRow> = None;
        if let Some(c) = self.db.claim(&link_id, &claimant)? {
            if request_hash(&c.request) == request_hash(body) {
                // A retry or a duplicate: acknowledged again while the link
                // Destination still holds its credential.
                self.bump("enroll_duplicate");
                if c.state == CLAIM_PENDING || c.state == CLAIM_ACCEPTED {
                    self.pair_ack(lid, from, frame);
                }
                return Ok(());
            }
            // Only a newer request takes the place of an earlier one.
            let newer =
                EnrollReq::decode(&c.request).map_or(true, |old| req.created_at > old.created_at);
            if !newer {
                self.bump("link_stale_request");
                return Ok(());
            }
            match c.state.as_str() {
                // One pending request per npub; a rolled-back one leaves
                // room for a new one.
                CLAIM_PENDING | CLAIM_FAILED => replaces = Some(c),
                // Accepted, the answer not taken: the requester has given
                // that request up, or its lane moved and the answer went to
                // the old one (patch D3). Rolled back, the new one queued.
                CLAIM_ACCEPTED => {
                    roll_back = Some(c.clone());
                    replaces = Some(c);
                }
                // It was a contact by this link and is none any more, or
                // has given the enrollment by this link up.
                _ if standing == Standing::New || standing == Standing::GivenUp => {
                    replaces = Some(c);
                }
                // The contact made by this link asks to be added again: that
                // row stays until I agree.
                _ if standing == Standing::LostMe => {}
                _ => {
                    self.bump("enroll_conflicting_request");
                    return Ok(());
                }
            }
        }
        // the same for requests through another invitation or link (patch D4)
        let Some(earlier) = self.earlier_requests(req, true)? else {
            self.bump("link_stale_request");
            return Ok(());
        };
        let accepted = roll_back.is_some() || earlier.iter().any(|c| c.state == CLAIM_ACCEPTED);
        if !accepted && standing == Standing::Met {
            self.bump("enroll_already_contact");
            return Ok(());
        }
        if self
            .db
            .arrivals_since(&link_id, now_s.saturating_sub(HOUR_S - 1))?
            >= LINK_RATE_PER_HOUR
        {
            self.bump("link_rate");
            return Ok(());
        }
        if !accepted && standing == Standing::LostMe {
            self.db.tx(|c| {
                Db::add_arrival(c, &link_id, now_s)?;
                Db::prune_arrivals(c, now_s.saturating_sub(HOUR_S - 1))
            })?;
            self.ask_again(lid, true, req, body, now)?;
            self.pair_ack(lid, from, frame);
            return self.asked_again_by_both(&claimant, now);
        }
        self.end_earlier(&earlier, now)?;
        if let Some(c) = &roll_back {
            self.roll_back_claim(c, REPLACED, now)?;
        }
        let given_up = !accepted && standing == Standing::GivenUp;
        if given_up {
            self.drop_half_made(&claimant, now)?;
        }
        if replaces.is_none() {
            let mut pending: Vec<ClaimRow> = self
                .db
                .claims()?
                .into_iter()
                .filter(|c| c.link && c.id == link_id && c.state == CLAIM_PENDING)
                .collect();
            if pending.len() >= MAX_LINK_QUEUE {
                // The queue is full: its oldest request expires.
                pending.sort_by(|a, b| {
                    a.received_at
                        .cmp(&b.received_at)
                        .then_with(|| a.claimant.cmp(&b.claimant))
                });
                self.drop_claim(&pending[0], now)?;
                self.bump("link_queue_evicted");
            }
        }
        let row = ClaimRow {
            link: true,
            id: link_id,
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
        let old_hash = replaces
            .as_ref()
            .filter(|c| c.state != CLAIM_ACCEPTED)
            .and_then(|c| EnrollReq::decode(&c.request).ok())
            .map(|r| card_remote(&r.card).hash());
        self.db.tx(|c| {
            if let Some(o) = &replaces {
                Db::delete_claim(c, true, &o.id, &o.claimant)?;
            }
            Db::insert_claim(c, &row, now_s)?;
            Db::add_arrival(c, &link_id, now_s)?;
            Db::prune_arrivals(c, now_s.saturating_sub(HOUR_S - 1))?;
            Ok(())
        })?;
        self.bump(if replaces.is_some() {
            "link_request_replaced"
        } else {
            "link_request_queued"
        });
        self.hit(CrashPoint::LinkAfterRequestPersisted)?;
        let remote = card_remote(&req.card);
        if let Some(h) = old_hash
            && h != remote.hash()
        {
            self.release_remote(lid, h)?;
        }
        self.emit_credential(lid, remote, req.kab_priv);
        self.pair_ack(lid, from, frame);
        self.link_queue_changed(&link_id, now)?;
        // I asked for it too (patch D4), or we had both agreed and it gave
        // that up under way (patch D10): no decision to wait for
        if given_up || self.asked(&claimant)? {
            self.accept_waiting(&claimant, false, now)?;
        }
        Ok(())
    }

    /// Links expire; queued requests expire after [`LINK_REQUEST_S`].
    pub(super) fn link_tick(&mut self, now: u64) -> Result<()> {
        let now_s = now / 1000;
        for l in self.db.links()? {
            if l.state == LINK_ACTIVE && l.expires_at.is_some_and(|e| now_s > e) {
                self.db
                    .tx(|c| Db::end_link(c, &l.link_id, LINK_EXPIRED, now_s))?;
                self.bump("link_expired");
                self.tell(NodeEvent::LinkExpired { link_id: l.link_id });
                self.sync_link_session(&l.link_id)?;
            }
        }
        for c in self.db.claims()? {
            if c.link && c.state == CLAIM_PENDING && now_s > c.received_at + LINK_REQUEST_S {
                self.drop_claim(&c, now)?;
                self.bump("link_request_expired");
            }
        }
        Ok(())
    }

    /// After a start: an ended link whose queue was emptied while the node
    /// was down loses its keys.
    pub(super) fn link_resume(&mut self, now: u64) -> Result<()> {
        for l in self.db.links()? {
            self.sync_link_session(&l.link_id)?;
        }
        self.refresh_enroll_wake()?;
        let _ = now;
        Ok(())
    }
}

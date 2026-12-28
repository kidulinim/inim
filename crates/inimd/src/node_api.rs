//! The node methods of the owner API (Phase 4 WP5b; design:
//! `docs/plans/p4-node-host.md`): parameters in, the node's own views out.
//! Texts are sent and taken back in `texts.rs`.
//!
//! What leaves inimd: npubs (`npub1…`), ids (hex), states, lane numbers,
//! times, and the texts people wrote — those of others marked
//! `untrusted: true` (spec §10.3, §10.5). Never a database row: rows hold
//! keys and credentials.

use std::collections::{BTreeMap, BTreeSet};

use inim_ipc::{
    BoxReadingParams, BoxScreenParams, EnrollmentParams, IdParams, InviteAcceptParams,
    InviteCreateParams, LinkCreateParams, MessagesParams, NoParams, NpubParams, OfferPolicyParams,
    ReadParams, ReceiptsPolicyParams, RejectParams, RenameParams, RequestParams, RpcError,
    SearchStartParams, UriParams, parse_params,
};
use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_node::db::{BoxReading, Direction, MessageState, OfferPolicy};
use inim_node::profile::INIM_APP_KIND;
use inim_node::{
    ChangeState, Delivery, DeliveryState, InviteOptions, LinkOptions, Node, NodeError, NodeEvent,
    OfferCheck, ProtocolMismatch, RevocationState, RevocationStatus, SearchOptions, SearchStart,
    SearchState, SearchView,
};
use inim_transport_api::{LocalId, Role};
use inim_wire::contact::Invitation;
use serde_json::value::RawValue;
use serde_json::{Value, json};

use crate::node_host::Job;

/// Default lifetime of a one-time invitation: in person (ADR-005).
pub const INVITE_TTL_S: u64 = 600;
/// Longest petname (characters).
pub const PETNAME_MAX: usize = 64;
/// How far a message of mine got at one recipient (Phase 5 patch 1).
pub fn delivery_str(s: DeliveryState) -> &'static str {
    match s {
        DeliveryState::Queued => "queued",
        DeliveryState::Sent => "sent",
        DeliveryState::Received => "received",
        DeliveryState::Delivered => "delivered",
        DeliveryState::Read => "read",
        DeliveryState::Failed => "failed",
    }
}

/// How far a change of mine got (Phase 5 patch 2).
fn change_str(s: ChangeState) -> &'static str {
    match s {
        ChangeState::Gathering => "gathering",
        ChangeState::Queued => "queued",
        ChangeState::Sent => "sent",
        ChangeState::Applied => "applied",
        ChangeState::Failed => "failed",
        ChangeState::Cancelled => "cancelled",
    }
}

pub fn delivery_json(d: &Delivery) -> Value {
    json!({
        "npub": npub_str(&d.npub), "state": delivery_str(d.state), "reason": d.reason, "at": d.at,
    })
}

/// Default and largest `messages.list` page.
pub const MESSAGES_DEFAULT: u32 = 50;
pub const MESSAGES_MAX: u32 = 1000;

// ---- encodings ---------------------------------------------------------------

/// `npub1…` of a key (hex with a `hex:` prefix should it not be a point).
pub fn npub_str(pk: &[u8; 32]) -> String {
    inim_core::identity::npub_bech32(pk).unwrap_or_else(|_| format!("hex:{}", hex::encode(pk)))
}

fn npub_opt(pk: &Option<[u8; 32]>) -> Value {
    pk.as_ref().map_or(Value::Null, |k| json!(npub_str(k)))
}

pub fn parse_npub(s: &str) -> Result<[u8; 32], RpcError> {
    inim_core::identity::parse_npub(s).map_err(|e| RpcError::invalid_params(e.to_string()))
}

pub fn parse_id16(s: &str) -> Result<[u8; 16], RpcError> {
    let v =
        hex::decode(s.trim()).map_err(|_| RpcError::invalid_params("an id is 32 hex digits"))?;
    v.try_into()
        .map_err(|_| RpcError::invalid_params("an id is 32 hex digits"))
}

pub fn untrusted(t: &Option<String>) -> Value {
    match t {
        Some(t) => json!({ "text": t, "untrusted": true }),
        None => Value::Null,
    }
}

/// What waits for a decision, as `approvals.list` and `approvals.resolve` name
/// it: a contact request and a transport offer.
pub fn request_name(id: &[u8; 16], npub: &[u8; 32]) -> String {
    format!("request:{}:{}", hex::encode(id), npub_str(npub))
}

pub fn offer_name(npub: &[u8; 32]) -> String {
    format!("offer:{}", npub_str(npub))
}

pub fn node_err(e: NodeError) -> RpcError {
    match e {
        NodeError::Refused(r) => RpcError::refused(r),
        NodeError::AccessRevoked => RpcError::app("access_revoked", e.to_string()),
        NodeError::Db(_) => RpcError::app("storage", e.to_string()),
        NodeError::Host(_) => RpcError::app("engine", e.to_string()),
        NodeError::Crashed(_) | NodeError::Damaged { .. } => {
            RpcError::app("node_failed", e.to_string())
        }
    }
}

pub fn not_found(what: &str) -> RpcError {
    RpcError::app("not_found", format!("no such {what}"))
}

/// What a contact speaks that this node does not.
fn protocol_json(p: &ProtocolMismatch) -> Value {
    json!({ "theirs": p.theirs, "needs": p.needs })
}

fn revocation_json(s: &RevocationStatus) -> Value {
    json!({
        "state": match s.state {
            RevocationState::Pending => "pending",
            RevocationState::Applied => "applied",
            RevocationState::RouterConfirmed => "router_confirmed",
            RevocationState::Failed => "failed",
        },
        "applied": s.applied,
        "sessions_closed": s.sessions_closed,
        "router_confirmed": s.router_confirmed,
        "pending": s.pending,
    })
}

fn policy_str(p: OfferPolicy) -> &'static str {
    match p {
        OfferPolicy::Auto => "auto",
        OfferPolicy::Ask => "ask",
        OfferPolicy::Never => "never",
    }
}

fn search_str(s: SearchState) -> &'static str {
    match s {
        SearchState::Placing => "placing",
        SearchState::Kept => "kept",
        SearchState::TodayOnly => "today_only",
        SearchState::Blocked => "blocked",
        SearchState::Found => "found",
        SearchState::Expired => "expired",
        SearchState::Withdrawn => "withdrawn",
    }
}

fn search_json(s: &SearchView) -> Value {
    json!({
        "id": hex::encode(s.id),
        "npub": npub_str(&s.npub),
        "state": search_str(s.state),
        "created_at": s.created_at,
        "expires_at": s.expires_at,
    })
}

/// My search with this id as it stands now.
fn search_view(n: &Node, id: &[u8; 16]) -> Result<Value, RpcError> {
    n.searches()
        .map_err(node_err)?
        .iter()
        .find(|s| s.id == *id)
        .map(search_json)
        .ok_or_else(|| not_found("search"))
}

/// `off` tells whoever shows my npub that nobody finds me by it.
fn box_json(n: &Node) -> Result<Value, RpcError> {
    let (reading, read_at) = n.db().box_reading().map_err(node_err)?;
    Ok(json!({
        "reading": match reading {
            BoxReading::Off => "off",
            BoxReading::Daily => "daily",
            BoxReading::Hourly => "hourly",
        },
        "read_at": read_at.map(|ms| ms / 1000),
    }))
}

/// The node's event as the API shows it (`type` and its fields; `id` and
/// `at` are added by the log, so what the event is about never calls its own
/// id `id`). Every variant is named: a new one does not compile until it is
/// shown here.
pub fn event_json(e: &NodeEvent) -> Value {
    fn h(b: impl AsRef<[u8]>) -> String {
        hex::encode(b)
    }
    let n = npub_str;
    match e {
        NodeEvent::GroupCreated { op, group } => {
            json!({ "type": "group.created", "op": op, "group": h(group) })
        }
        NodeEvent::Invited { op, group } => {
            json!({ "type": "group.invited", "op": op, "group": h(group) })
        }
        NodeEvent::KeyPackage {
            op,
            peer,
            key_package,
        } => json!({
            "type": "key_package", "op": op, "peer": n(peer), "bytes": key_package.len(),
        }),
        NodeEvent::OpFailed { op, reason } => {
            json!({ "type": "op.failed", "op": op, "reason": reason })
        }
        NodeEvent::WelcomeDelivered { group, to } => {
            json!({ "type": "welcome.delivered", "group": h(group), "to": n(to) })
        }
        NodeEvent::Joined { group, welcomer } => {
            json!({ "type": "group.joined", "group": h(group), "welcomer": npub_opt(welcomer) })
        }
        NodeEvent::Message {
            group,
            author,
            app_event_id,
            kind,
        } => json!({
            "type": "message", "group": h(group), "author": n(author),
            "app_event_id": app_event_id, "kind": kind,
        }),
        NodeEvent::MessageInvalidated {
            group,
            app_event_id,
            message_id,
        } => json!({
            "type": "message.invalidated", "group": h(group),
            "app_event_id": app_event_id, "message_id": h(message_id),
        }),
        NodeEvent::MessageRestored {
            group,
            app_event_id,
            message_id,
        } => json!({
            "type": "message.restored", "group": h(group),
            "app_event_id": app_event_id, "message_id": h(message_id),
        }),
        NodeEvent::NotDelivered {
            group,
            app_event_id,
            message_id,
            reason,
        } => json!({
            "type": "message.not_delivered", "group": h(group),
            "app_event_id": app_event_id, "message_id": h(message_id), "reason": reason,
        }),
        NodeEvent::Delivery {
            group,
            app_event_id,
            npub,
            state,
            reason,
        } => json!({
            "type": "message.delivery", "group": h(group), "app_event_id": app_event_id,
            "npub": n(npub), "state": delivery_str(*state), "reason": reason,
        }),
        NodeEvent::MessageQueued {
            group,
            app_event_id,
        } => json!({
            "type": "message.queued", "group": h(group), "app_event_id": app_event_id,
        }),
        NodeEvent::MessageWithdrawn {
            group,
            app_event_id,
            gone,
        } => json!({
            "type": "message.withdrawn", "group": h(group), "app_event_id": app_event_id,
            "gone": gone,
        }),
        NodeEvent::Change {
            change,
            group,
            kind,
            state,
            reason,
        } => json!({
            "type": "group.change", "change": change, "group": group.as_deref().map(h),
            "kind": kind.as_str(), "state": change_str(*state), "reason": reason,
        }),
        NodeEvent::WelcomeFailed { group, to } => {
            json!({ "type": "welcome.failed", "group": h(group), "to": n(to) })
        }
        NodeEvent::WelcomeUnusable { from, reason } => {
            json!({ "type": "welcome.unusable", "from": n(from), "reason": reason })
        }
        NodeEvent::GroupEnded { group } => json!({ "type": "group.ended", "group": h(group) }),
        NodeEvent::GroupDamaged { group, reason } => {
            json!({ "type": "group.damaged", "group": h(group), "reason": reason })
        }
        NodeEvent::ContactProtocol { npub, mismatch } => json!({
            "type": "contact.protocol", "npub": n(npub),
            "mismatch": mismatch.as_ref().map(protocol_json),
        }),
        NodeEvent::GroupReturned { group } => {
            json!({ "type": "group.returned", "group": h(group) })
        }
        NodeEvent::GroupRift { group, rift } => json!({
            "type": "group.rift", "group": h(group), "npub": n(&rift.npub),
            "kind": rift.kind.as_str(), "leads": rift.leads,
        }),
        NodeEvent::GroupMended { group, npub } => json!({
            "type": "group.mended", "group": h(group), "npub": npub.as_ref().map(n),
        }),
        NodeEvent::EngineTrouble {
            group,
            what,
            reason,
        } => json!({
            "type": "engine.trouble", "group": h(group), "what": what, "reason": reason,
        }),
        NodeEvent::ProfileUpdated { npub } => json!({ "type": "profile.updated", "npub": n(npub) }),
        NodeEvent::ChangeSuperseded {
            group,
            kind,
            outcome,
        } => json!({
            "type": "change.superseded", "group": h(group), "kind": kind, "outcome": outcome,
        }),
        NodeEvent::OfferChecked {
            group,
            welcome_id,
            state,
            copy_ahead,
        } => json!({
            "type": "rejoin.offer_checked", "group": h(group), "welcome_id": h(welcome_id),
            "state": match state {
                OfferCheck::Current => "current",
                OfferCheck::Withdrawn => "withdrawn",
                OfferCheck::Unconfirmed => "unconfirmed",
            },
            "copy_ahead": copy_ahead,
        }),
        NodeEvent::GroupForked { group } => json!({ "type": "group.forked", "group": h(group) }),
        NodeEvent::GroupRecovered { group, coordinator } => json!({
            "type": "group.recovered", "group": h(group), "coordinator": npub_opt(coordinator),
        }),
        NodeEvent::RecoveryParked { group } => {
            json!({ "type": "group.recovery_parked", "group": h(group) })
        }
        NodeEvent::MemberRecovered { group, member } => json!({
            "type": "group.member_recovered", "group": h(group), "member": n(member),
        }),
        NodeEvent::RejoinOfferChanged {
            group,
            welcome_id,
            current,
        } => json!({
            "type": "rejoin.offer_changed", "group": h(group), "welcome_id": h(welcome_id),
            "current": current,
        }),
        NodeEvent::RejoinOffered {
            group,
            welcome_id,
            welcomer,
            epoch,
        } => json!({
            "type": "rejoin.offered", "group": h(group), "welcome_id": h(welcome_id),
            "welcomer": npub_opt(welcomer), "epoch": epoch,
        }),
        NodeEvent::EnrollRequest { id, npub } => json!({
            "type": "enrollment.request", "invitation_id": h(id), "npub": n(npub),
            "approval": request_name(id, npub),
        }),
        NodeEvent::ContactAdded { npub, local } => {
            json!({ "type": "contact.added", "npub": n(npub), "local": local })
        }
        NodeEvent::EnrollmentEstablished { id, npub } => {
            json!({ "type": "enrollment.established", "invitation_id": h(id), "npub": n(npub) })
        }
        NodeEvent::EnrollmentFailed { id, npub, reason } => json!({
            "type": "enrollment.failed", "invitation_id": h(id), "npub": n(npub),
            "reason": reason,
        }),
        NodeEvent::InvitationExpired { id } => {
            json!({ "type": "invitation.expired", "invitation_id": h(id) })
        }
        NodeEvent::PeerKeyMismatch { local, remote } => {
            json!({ "type": "peer.key_mismatch", "local": local, "remote": h(remote) })
        }
        NodeEvent::LinkRequests { link_id, waiting } => {
            json!({ "type": "link.requests", "link_id": h(link_id), "waiting": waiting })
        }
        NodeEvent::LinkExpired { link_id } => {
            json!({ "type": "link.expired", "link_id": h(link_id) })
        }
        NodeEvent::BoxRequests { waiting } => {
            json!({ "type": "box.requests", "waiting": waiting })
        }
        NodeEvent::SearchChanged { id, npub, state } => json!({
            "type": "search.changed", "search_id": h(id), "npub": n(npub),
            "state": search_str(*state),
        }),
        NodeEvent::RevocationChanged { npub, status } => json!({
            "type": "revocation.changed", "npub": n(npub), "status": revocation_json(status),
        }),
        NodeEvent::CredentialRotated { npub } => {
            json!({ "type": "credential.rotated", "npub": n(npub) })
        }
        NodeEvent::BootstrapExpired { npub } => {
            json!({ "type": "bootstrap.expired", "npub": n(npub) })
        }
        NodeEvent::RotationOverdue { npub } => {
            json!({ "type": "rotation.overdue", "npub": n(npub) })
        }
        NodeEvent::LaneMigrated { n: lane, old, new } => {
            json!({ "type": "lane.migrated", "lane": lane, "old": old, "new": new })
        }
        NodeEvent::CardUpdated { npub } => json!({ "type": "card.updated", "npub": n(npub) }),
        NodeEvent::OfferRequest { group, npub } => json!({
            "type": "offer.request", "group": h(group), "npub": n(npub),
            "approval": offer_name(npub),
        }),
        NodeEvent::OfferCompleted { npub, local } => {
            json!({ "type": "offer.completed", "npub": n(npub), "local": local })
        }
        NodeEvent::OfferExpired { npub } => json!({ "type": "offer.expired", "npub": n(npub) }),
    }
}

// ---- conversations -----------------------------------------------------------

/// The groups whose members are exactly me and `peer`.
fn groups_with(node: &Node, peer: &[u8; 32]) -> Result<Vec<Vec<u8>>, RpcError> {
    let me = node.npub();
    let want: BTreeSet<Vec<u8>> = [me.to_vec(), peer.to_vec()].into();
    let host = node.host();
    let groups = host
        .storage
        .list_groups()
        .map_err(|e| RpcError::app("engine", e.to_string()))?;
    let mut out = Vec::new();
    for g in groups {
        let members: BTreeSet<Vec<u8>> = host
            .engine
            .members(&g)
            .map(|ms| ms.iter().map(|m| m.id.as_slice().to_vec()).collect())
            .unwrap_or_default();
        if members == want {
            out.push(g.as_slice().to_vec());
        }
    }
    Ok(out)
}

/// A conversation: a contact's npub, of which the node knows which group is
/// its conversation (`Node::conversation_with`), or a group id.
pub fn resolve(node: &Node, conv: &str) -> Result<Vec<u8>, RpcError> {
    let conv = conv.trim();
    if conv.starts_with("npub1") {
        let pk = parse_npub(conv)?;
        if let Some(g) = node.conversation_with(&pk).map_err(node_err)? {
            return Ok(g);
        }
        // Somebody met in a group was never added, so nothing says which of
        // several groups of the two of us it would be.
        let before = node.db().groups_before(&pk).map_err(node_err)?;
        let mut gs = groups_with(node, &pk)?;
        gs.retain(|g| !before.contains(g));
        return Err(if gs.len() > 1 {
            RpcError::app(
                "ambiguous_conversation",
                format!(
                    "{} conversations with this npub; give a group id: {}",
                    gs.len(),
                    gs.iter().map(hex::encode).collect::<Vec<_>>().join(", ")
                ),
            )
        } else {
            RpcError::app(
                "no_conversation",
                "no 1:1 conversation with this npub (not a contact yet?)",
            )
        });
    }
    let g = hex::decode(conv)
        .map_err(|_| RpcError::invalid_params("a conversation is an npub1… or a group id (hex)"))?;
    let known = node
        .host()
        .storage
        .list_groups()
        .map_err(|e| RpcError::app("engine", e.to_string()))?
        .iter()
        .any(|x| x.as_slice() == g.as_slice());
    if known {
        Ok(g)
    } else {
        Err(not_found("group"))
    }
}

/// Lane numbers of the local Destinations.
fn lane_numbers(node: &Node) -> BTreeMap<LocalId, u8> {
    node.local_destinations()
        .into_iter()
        .filter_map(|(id, role, _)| match role {
            Role::Lane { n } => Some((id, n)),
            _ => None,
        })
        .collect()
}

fn check_petname(p: &str) -> Result<String, RpcError> {
    let p = p.trim();
    if p.is_empty() || p.chars().count() > PETNAME_MAX || p.chars().any(char::is_control) {
        return Err(RpcError::invalid_params(format!(
            "a petname is 1 … {PETNAME_MAX} characters without control characters"
        )));
    }
    Ok(p.to_owned())
}

// ---- methods -----------------------------------------------------------------

fn job<F>(f: F) -> Result<Job, RpcError>
where
    F: FnOnce(&mut Node, u64) -> Result<Value, RpcError> + Send + 'static,
{
    Ok(Box::new(f))
}

/// The job of a node method, or `None` when `method` is not one. Not here:
/// `send_message` and `messages.withdraw`, which also need the profile's
/// database (`crate::texts`).
pub fn node_job(method: &str, raw: Option<&RawValue>) -> Option<Result<Job, RpcError>> {
    Some(match method {
        "invite.create" => (|| {
            let p: InviteCreateParams = parse_params(raw)?;
            let o = InviteOptions {
                lifetime_s: p.ttl_s.unwrap_or(INVITE_TTL_S),
                auto_accept: p.auto_accept,
                name: p.name,
            };
            job(move |n, now| {
                let (id, uri) = n.create_invitation(&o, now).map_err(node_err)?;
                Ok(json!({
                    "id": hex::encode(id),
                    "uri": uri,
                    "expires_at": now / 1000 + o.lifetime_s,
                    "auto_accept": o.auto_accept,
                    "state": n.invitation_state(&id).map_err(node_err)?,
                }))
            })
        })(),
        "invite.list" => (|| {
            let _: NoParams = parse_params(raw)?;
            job(|n, _| {
                let rows = n.db().invite_outs().map_err(node_err)?;
                Ok(Value::Array(
                    rows.iter()
                        // the invitation in a request of mine: `search.list`
                        .filter(|r| r.sought.is_none())
                        .map(|r| {
                            json!({
                                "id": hex::encode(r.id),
                                // stored as `expired` when revoked (D3)
                                "state": if r.revoked_at.is_some() { "revoked" } else { r.state.as_str() },
                                "revoked_at": r.revoked_at,
                                "auto_accept": r.auto_accept,
                                "expires_at": r.expires_at,
                                "consumed_by": npub_opt(&r.consumed_by),
                                "settled_at": r.settled_at,
                            })
                        })
                        .collect(),
                ))
            })
        })(),
        "invite.preview" => (|| {
            let p: UriParams = parse_params(raw)?;
            job(move |n, now| {
                let v = n.preview_invitation(&p.uri, now).map_err(node_err)?;
                Ok(json!({
                    "inviter": npub_str(&v.npub),
                    "id": hex::encode(v.id),
                    "link": v.link,
                    "expires_at": v.expires_at,
                    "auto_accept": v.auto_accept,
                    // using it takes `again` then
                    "contact": v.contact,
                    "name": untrusted(&v.name),
                }))
            })
        })(),
        "invite.accept" => (|| {
            let p: InviteAcceptParams = parse_params(raw)?;
            job(move |n, now| {
                let v = n.preview_invitation(&p.uri, now).map_err(node_err)?;
                let (name, note) = (p.name.as_deref(), p.note.as_deref());
                let id = if p.again {
                    n.use_invitation_again(&p.uri, name, note, now)
                } else {
                    n.use_invitation(&p.uri, name, note, now)
                }
                .map_err(node_err)?;
                Ok(json!({
                    "id": hex::encode(id),
                    "inviter": npub_str(&v.npub),
                    "link": v.link,
                    "state": n.enrollment_state(&id, &v.npub).map_err(node_err)?,
                }))
            })
        })(),
        "invite.state" => (|| {
            let p: IdParams = parse_params(raw)?;
            let id = parse_id16(&p.id)?;
            job(move |n, _| {
                let st = n
                    .invitation_state(&id)
                    .map_err(node_err)?
                    .ok_or_else(|| not_found("invitation"))?;
                // Whoever made it and lost the answer, or had to wait for a
                // yes, finds it here as long as somebody can use it.
                let row = n.db().invite_out(&id).map_err(node_err)?;
                let uri = row
                    .filter(|r| r.state == "outstanding" && r.sought.is_none())
                    .and_then(|r| Invitation::decode(&r.invitation?).ok()?.to_uri().ok());
                Ok(json!({ "id": hex::encode(id), "state": st, "uri": uri }))
            })
        })(),
        "invite.revoke" => (|| {
            let p: IdParams = parse_params(raw)?;
            let id = parse_id16(&p.id)?;
            job(move |n, now| {
                n.revoke_invitation(&id, now).map_err(node_err)?;
                Ok(json!({
                    "id": hex::encode(id),
                    "state": n.invitation_state(&id).map_err(node_err)?,
                }))
            })
        })(),
        "enrollment.state" => (|| {
            let p: EnrollmentParams = parse_params(raw)?;
            let id = parse_id16(&p.id)?;
            let inviter = parse_npub(&p.inviter)?;
            job(move |n, _| {
                let st = n
                    .enrollment_state(&id, &inviter)
                    .map_err(node_err)?
                    .ok_or_else(|| not_found("enrollment"))?;
                Ok(json!({ "id": hex::encode(id), "inviter": npub_str(&inviter), "state": st }))
            })
        })(),
        "enrollment.sas" => (|| {
            let p: NpubParams = parse_params(raw)?;
            let pk = parse_npub(&p.npub)?;
            job(move |n, _| {
                let sas = n
                    .enrollment_sas(&pk)
                    .map_err(node_err)?
                    .ok_or_else(|| not_found("contact"))?;
                Ok(json!({ "npub": npub_str(&pk), "sas": sas }))
            })
        })(),
        "requests.list" => (|| {
            let _: NoParams = parse_params(raw)?;
            job(|n, _| {
                let rs = n.enrollment_requests().map_err(node_err)?;
                Ok(Value::Array(
                    rs.iter()
                        .map(|r| {
                            json!({
                                "id": hex::encode(r.id),
                                "link": r.link,
                                "npub": npub_str(&r.npub),
                                "name": untrusted(&r.name),
                                "note": untrusted(&r.note),
                                "received_at": r.received_at,
                                "by_npub": r.by_npub,
                                "again": r.again,
                                "expires_at": r.expires_at,
                            })
                        })
                        .collect(),
                ))
            })
        })(),
        "requests.accept" => (|| {
            let p: RequestParams = parse_params(raw)?;
            let id = parse_id16(&p.id)?;
            let pk = parse_npub(&p.npub)?;
            job(move |n, now| {
                n.accept_request(&id, &pk, now).map_err(node_err)?;
                Ok(json!({ "id": hex::encode(id), "npub": npub_str(&pk), "state": "accepted" }))
            })
        })(),
        "requests.reject" => (|| {
            let p: RejectParams = parse_params(raw)?;
            let id = parse_id16(&p.id)?;
            let pk = parse_npub(&p.npub)?;
            let block = p.block;
            job(move |n, now| {
                n.reject_request(&id, &pk, now).map_err(node_err)?;
                if block {
                    n.block(&pk, now).map_err(node_err)?;
                }
                Ok(json!({
                    "id": hex::encode(id), "npub": npub_str(&pk), "state": "rejected",
                    "blocked": block,
                }))
            })
        })(),
        "link.create" => (|| {
            let p: LinkCreateParams = parse_params(raw)?;
            let o = LinkOptions {
                lifetime_s: p.ttl_s,
                name: p.name,
            };
            job(move |n, now| {
                let (id, uri) = n.create_link(&o, now).map_err(node_err)?;
                Ok(json!({
                    "id": hex::encode(id),
                    "uri": uri,
                    "expires_at": o.lifetime_s.map(|t| now / 1000 + t),
                }))
            })
        })(),
        "link.list" => (|| {
            let _: NoParams = parse_params(raw)?;
            job(|n, _| {
                let ls = n.links().map_err(node_err)?;
                Ok(Value::Array(
                    ls.iter()
                        .map(|l| {
                            json!({
                                "id": hex::encode(l.id),
                                "uri": l.uri,
                                "state": l.state,
                                "expires_at": l.expires_at,
                                "waiting": l.waiting,
                            })
                        })
                        .collect(),
                ))
            })
        })(),
        "link.revoke" => (|| {
            let p: IdParams = parse_params(raw)?;
            let id = parse_id16(&p.id)?;
            job(move |n, now| {
                n.revoke_link(&id, now).map_err(node_err)?;
                Ok(json!({ "id": hex::encode(id), "state": "revoked" }))
            })
        })(),
        "search.start" => (|| {
            let p: SearchStartParams = parse_params(raw)?;
            let pk = parse_npub(&p.npub)?;
            let mut o = SearchOptions {
                name: p.name,
                note: p.note,
                ..SearchOptions::default()
            };
            if let Some(t) = p.ttl_s {
                o.lifetime_s = t;
            }
            job(move |n, now| {
                let s = if p.again {
                    n.search_again(&pk, &o, now)
                } else {
                    n.search(&pk, &o, now)
                };
                match s.map_err(node_err)? {
                    SearchStart::Placed(id) => search_view(n, &id),
                    // that person had asked me already: a contact in a moment
                    SearchStart::Accepted => Ok(json!({
                        "id": Value::Null, "npub": npub_str(&pk), "state": "accepted",
                    })),
                }
            })
        })(),
        "search.list" => (|| {
            let _: NoParams = parse_params(raw)?;
            job(|n, _| {
                let s = n.searches().map_err(node_err)?;
                Ok(Value::Array(s.iter().map(search_json).collect()))
            })
        })(),
        "search.now" => (|| {
            let p: IdParams = parse_params(raw)?;
            let id = parse_id16(&p.id)?;
            job(move |n, now| {
                n.search_now(&id, now).map_err(node_err)?;
                search_view(n, &id)
            })
        })(),
        "search.withdraw" => (|| {
            let p: IdParams = parse_params(raw)?;
            let id = parse_id16(&p.id)?;
            job(move |n, now| {
                n.withdraw_search(&id, now).map_err(node_err)?;
                search_view(n, &id)
            })
        })(),
        "box.reading" => (|| {
            let p: BoxReadingParams = parse_params(raw)?;
            let set = match p.reading.as_deref() {
                None => None,
                Some("off") => Some(BoxReading::Off),
                Some("daily") => Some(BoxReading::Daily),
                Some("hourly") => Some(BoxReading::Hourly),
                Some(other) => {
                    return Err(RpcError::invalid_params(format!(
                        "reading {other:?}: expected off, daily or hourly"
                    )));
                }
            };
            job(move |n, now| {
                if let Some(m) = set {
                    n.set_box_reading(m, now).map_err(node_err)?;
                }
                box_json(n)
            })
        })(),
        "box.screen" => (|| {
            let p: BoxScreenParams = parse_params(raw)?;
            job(move |n, now| {
                n.box_screen(p.shown, now).map_err(node_err)?;
                box_json(n)
            })
        })(),
        "box.npub_copied" => (|| {
            let _: NoParams = parse_params(raw)?;
            job(|n, now| {
                n.npub_copied(now).map_err(node_err)?;
                box_json(n)
            })
        })(),
        "blocklist.add" => (|| {
            let p: NpubParams = parse_params(raw)?;
            let pk = parse_npub(&p.npub)?;
            job(move |n, now| {
                let was_contact = n.db().is_active_peer(&pk).map_err(node_err)?;
                n.block(&pk, now).map_err(node_err)?;
                Ok(json!({
                    "npub": npub_str(&pk), "blocked": true, "revoked": was_contact,
                    "revocation": n.revocation_status(&pk).map_err(node_err)?.as_ref().map(revocation_json),
                }))
            })
        })(),
        "blocklist.remove" => (|| {
            let p: NpubParams = parse_params(raw)?;
            let pk = parse_npub(&p.npub)?;
            job(move |n, now| {
                n.unblock(&pk, now).map_err(node_err)?;
                Ok(json!({ "npub": npub_str(&pk), "blocked": false }))
            })
        })(),
        "blocklist.list" => (|| {
            let _: NoParams = parse_params(raw)?;
            job(|n, _| {
                let b = n.blocklist().map_err(node_err)?;
                Ok(Value::Array(b.iter().map(|k| json!(npub_str(k))).collect()))
            })
        })(),
        "contacts.list" => (|| {
            let _: NoParams = parse_params(raw)?;
            job(|n, now| {
                let lanes = lane_numbers(n);
                let former = n.former_conversations().map_err(node_err)?;
                let rows = n.db().peer_lanes().map_err(node_err)?;
                let mut out = Vec::with_capacity(rows.len());
                for r in &rows {
                    let profile = n.profile(&r.npub).map_err(node_err)?;
                    let name = profile
                        .as_ref()
                        .and_then(|p| p.fields.display_name.clone().or(p.fields.name.clone()));
                    let conversation = n.conversation_with(&r.npub).map_err(node_err)?;
                    let unread = match &conversation {
                        Some(g) => n.unread(g).map_err(node_err)?.len(),
                        None => 0,
                    };
                    out.push(json!({
                        "npub": npub_str(&r.npub),
                        "lane": lanes.get(&r.local_id),
                        "petname": n.db().petname(&r.npub).map_err(node_err)?,
                        "name": untrusted(&name),
                        "automated": profile.as_ref().and_then(|p| p.fields.automated),
                        "bootstrap": r.bootstrap_until.is_some_and(|t| t > now / 1000),
                        // the one the npub names
                        "conversation": conversation.map(hex::encode),
                        // messages there that the user has not read
                        "unread": unread,
                        // null: we understand each other, as far as is known
                        "protocol": n.protocol_of(&r.npub).map(protocol_json),
                        // those from before the contact was added again: only read
                        "former": former
                            .iter()
                            .filter(|(_, k)| *k == r.npub)
                            .map(|(g, _)| hex::encode(g))
                            .collect::<Vec<_>>(),
                        // every group of just the two of us
                        "conversations": groups_with(n, &r.npub)?.iter().map(hex::encode).collect::<Vec<_>>(),
                    }));
                }
                Ok(Value::Array(out))
            })
        })(),
        "contacts.rename" => (|| {
            let p: RenameParams = parse_params(raw)?;
            let pk = parse_npub(&p.npub)?;
            let pet = check_petname(&p.petname)?;
            job(move |n, now| {
                if !n.db().is_active_peer(&pk).map_err(node_err)? {
                    return Err(not_found("contact"));
                }
                n.set_petname(&pk, &pet, now).map_err(node_err)?;
                Ok(json!({ "npub": npub_str(&pk), "petname": pet }))
            })
        })(),
        "contacts.revoke" => (|| {
            let p: NpubParams = parse_params(raw)?;
            let pk = parse_npub(&p.npub)?;
            job(move |n, now| {
                n.revoke_contact(&pk, now).map_err(node_err)?;
                let st = n.revocation_status(&pk).map_err(node_err)?;
                Ok(json!({
                    "npub": npub_str(&pk),
                    "revocation": st.as_ref().map(revocation_json),
                }))
            })
        })(),
        "contacts.revocation" => (|| {
            let p: NpubParams = parse_params(raw)?;
            let pk = parse_npub(&p.npub)?;
            job(move |n, _| {
                let st = n
                    .revocation_status(&pk)
                    .map_err(node_err)?
                    .ok_or_else(|| not_found("revocation"))?;
                Ok(json!({ "npub": npub_str(&pk), "revocation": revocation_json(&st) }))
            })
        })(),
        "messages.list" => (|| {
            let p: MessagesParams = parse_params(raw)?;
            let limit = p.limit.unwrap_or(MESSAGES_DEFAULT).clamp(1, MESSAGES_MAX) as usize;
            job(move |n, _| {
                let g = resolve(n, &p.conv)?;
                let mut rows = n.db().messages(&g).map_err(node_err)?;
                if p.service == Some(false) {
                    rows.retain(|r| r.kind != INIM_APP_KIND);
                }
                let skip = rows.len().saturating_sub(limit);
                let unread: BTreeSet<String> =
                    n.unread(&g).map_err(node_err)?.into_iter().collect();
                let mut out: Vec<Value> = Vec::new();
                for r in rows.iter().skip(skip) {
                    // what became of a message of mine at each recipient
                    let delivery = if r.direction == Direction::Out {
                        let d = n.deliveries(&g, &r.app_event_id).map_err(node_err)?;
                        Some(d.iter().map(delivery_json).collect::<Vec<Value>>())
                    } else {
                        None
                    };
                    out.push({
                        let text = (r.kind == 9)
                            .then(|| MarmotAppEvent::decode(&r.payload).ok().map(|a| a.content))
                            .flatten();
                        let incoming = r.direction == Direction::In;
                        json!({
                            "app_event_id": r.app_event_id,
                            "author": npub_str(&r.author),
                            "direction": if incoming { "in" } else { "out" },
                            "kind": r.kind,
                            "created_at": r.created_at,
                            "state": match r.state {
                                MessageState::Delivered => "delivered",
                                MessageState::Sent => "sent",
                                MessageState::Invalidated => "invalidated",
                            },
                            "text": text,
                            "untrusted": incoming,
                            // of others' messages: whether the user has read it
                            "read": (incoming && r.kind != INIM_APP_KIND)
                                .then(|| !unread.contains(&r.app_event_id)),
                            "delivery": delivery,
                        })
                    });
                }
                Ok(json!({ "group": hex::encode(&g), "messages": out }))
            })
        })(),
        "messages.read" => (|| {
            let p: ReadParams = parse_params(raw)?;
            job(move |n, now| {
                let g = resolve(n, &p.conv)?;
                let id = match p.app_event_id {
                    Some(id) => Some(id.trim().to_lowercase()),
                    None => {
                        let rows = n.db().messages(&g).map_err(node_err)?;
                        rows.last().map(|r| r.app_event_id.clone())
                    }
                };
                let read = match &id {
                    Some(id) => n.mark_read(&g, id, now).map_err(node_err)?,
                    None => 0,
                };
                Ok(json!({
                    "group": hex::encode(&g),
                    // of others' messages, by this call
                    "read": read,
                    "unread": n.unread(&g).map_err(node_err)?.len(),
                }))
            })
        })(),
        "receipts.policy" => (|| {
            let p: ReceiptsPolicyParams = parse_params(raw)?;
            let who = p.npub.as_deref().map(parse_npub).transpose()?;
            let set = match (p.receipts.as_deref(), &who) {
                (None, _) => None,
                (Some("on"), _) => Some(Some(true)),
                (Some("off"), _) => Some(Some(false)),
                (Some("default"), Some(_)) => Some(None),
                (Some(o), _) => {
                    return Err(RpcError::invalid_params(format!(
                        "receipts {o:?}: on or off, for one contact also default"
                    )));
                }
            };
            job(move |n, now| {
                match (set, &who) {
                    (Some(told), Some(k)) => {
                        if !n.db().is_active_peer(k).map_err(node_err)? {
                            return Err(not_found("contact"));
                        }
                        n.set_read_receipts_for(k, told, now).map_err(node_err)?;
                    }
                    (Some(told), None) => n
                        .set_read_receipts(told == Some(true), now)
                        .map_err(node_err)?,
                    (None, _) => {}
                }
                let word = |on: bool| if on { "on" } else { "off" };
                let (all, but) = n.read_receipts().map_err(node_err)?;
                Ok(json!({
                    "receipts": word(all),
                    // those for whom it was set by itself
                    "contacts": but
                        .iter()
                        .map(|(k, on)| json!({ "npub": npub_str(k), "receipts": word(*on) }))
                        .collect::<Vec<_>>(),
                }))
            })
        })(),
        "offers.policy" => (|| {
            let p: OfferPolicyParams = parse_params(raw)?;
            let set = match p.policy.as_deref() {
                None => None,
                Some("auto") => Some(OfferPolicy::Auto),
                Some("ask") => Some(OfferPolicy::Ask),
                Some("never") => Some(OfferPolicy::Never),
                Some(o) => {
                    return Err(RpcError::invalid_params(format!(
                        "policy {o:?}: auto, ask or never"
                    )));
                }
            };
            job(move |n, now| {
                if let Some(p) = set {
                    n.set_offer_policy(p, now).map_err(node_err)?;
                }
                Ok(json!({ "policy": policy_str(n.offer_policy().map_err(node_err)?) }))
            })
        })(),
        "offers.list" => (|| {
            let _: NoParams = parse_params(raw)?;
            job(|n, _| {
                let os = n.pending_offers().map_err(node_err)?;
                Ok(Value::Array(
                    os.iter()
                        .map(|(k, g)| json!({ "npub": npub_str(k), "group": hex::encode(g) }))
                        .collect(),
                ))
            })
        })(),
        "offers.accept" => (|| {
            let p: NpubParams = parse_params(raw)?;
            let pk = parse_npub(&p.npub)?;
            job(move |n, now| {
                n.accept_offer(&pk, now).map_err(node_err)?;
                Ok(json!({ "npub": npub_str(&pk), "state": "accepted" }))
            })
        })(),
        "offers.refuse" => (|| {
            let p: NpubParams = parse_params(raw)?;
            let pk = parse_npub(&p.npub)?;
            job(move |n, now| {
                n.refuse_offer(&pk, now).map_err(node_err)?;
                Ok(json!({ "npub": npub_str(&pk), "state": "refused" }))
            })
        })(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_npubs_parse_strictly() {
        assert!(parse_id16(&"ab".repeat(16)).is_ok());
        for bad in ["", "ab", &"ab".repeat(17), &"zz".repeat(16)] {
            assert!(parse_id16(bad).is_err(), "{bad}");
        }
        let pk = [7u8; 32];
        // not a curve point: shown as hex, never panics
        assert!(npub_str(&pk).starts_with("hex:") || npub_str(&pk).starts_with("npub1"));
        assert!(parse_npub(&hex::encode(pk)).is_err());
        assert!(parse_npub("nsec1qqqq").is_err());
    }

    #[test]
    fn petnames() {
        assert_eq!(check_petname("  Bob ").expect("ok"), "Bob");
        assert!(check_petname("").is_err());
        assert!(check_petname("a\nb").is_err());
        assert!(check_petname(&"x".repeat(PETNAME_MAX + 1)).is_err());
        assert!(check_petname(&"ж".repeat(PETNAME_MAX)).is_ok());
    }

    use crate::world::{MIN, World, refusal};

    fn there(w: &mut World, who: &str, conv: &str) -> Vec<Value> {
        let p = json!({"conv": conv, "service": false});
        let v = w.of(who, "messages.list", p).expect("messages");
        v["messages"].as_array().expect("rows").clone()
    }

    /// RC10 (P5.5): what was read, over the API: `messages.read`,
    /// `receipts.policy`, and where it is seen.
    #[test]
    fn rc10_read_over_the_api() {
        let mut w = World::with_contacts(&["bob"], 5_510);
        let (alice, bob) = (w.npub("alice"), w.npub("bob"));
        let policy = |w: &mut World, who: &str, p: Value| w.of(who, "receipts.policy", p);
        let v = policy(&mut w, "alice", json!({})).expect("read");
        assert_eq!(v, json!({"receipts": "off", "contacts": []}));
        let v = policy(&mut w, "alice", json!({"receipts": "on", "npub": bob})).expect("set");
        assert_eq!(
            v,
            json!({"receipts": "off", "contacts": [{"npub": bob, "receipts": "on"}]})
        );
        for bad in [
            json!({"receipts": "yes"}),
            json!({"receipts": "default"}),
            json!({"receipts": "on", "npub": "npub1"}),
        ] {
            let r = policy(&mut w, "alice", bad.clone());
            assert_eq!(refusal(&r).0, "invalid_params", "{bad}");
        }
        let r = policy(
            &mut w,
            "alice",
            json!({"receipts": "on", "npub": crate::world::stranger(3)}),
        );
        assert_eq!(refusal(&r).0, "not_found");
        policy(&mut w, "bob", json!({"receipts": "on"})).expect("set");

        let since = w.last_event();
        let mut ids = Vec::new();
        for t in ["one", "two", "three"] {
            let r = w
                .owner("send_message", json!({"to": bob, "text": t}))
                .expect("sent");
            ids.push(r["app_event_id"].as_str().expect("id").to_owned());
            w.run(1_000);
        }
        w.run(10_000);
        let of_bob = |w: &mut World| {
            w.of("bob", "contacts.list", json!({})).expect("list")[0]["unread"].clone()
        };
        assert_eq!(of_bob(&mut w), 3);
        let read = |w: &mut World, p: Value| w.of("bob", "messages.read", p);
        let r = read(&mut w, json!({"conv": alice, "app_event_id": ids[1]})).expect("read");
        assert_eq!((&r["read"], &r["unread"]), (&json!(2), &json!(1)));
        let seen: Vec<Value> = there(&mut w, "bob", &alice)
            .iter()
            .map(|m| m["read"].clone())
            .collect();
        assert_eq!(seen, [json!(true), json!(true), json!(false)]);
        w.run(10_000);
        let states: Vec<Value> = there(&mut w, "alice", &bob)
            .iter()
            .map(|m| m["delivery"][0]["state"].clone())
            .collect();
        assert_eq!(states, ["read", "read", "delivered"]);
        assert!(
            there(&mut w, "alice", &bob)
                .iter()
                .all(|m| m["read"].is_null())
        );
        // to the end, and again
        for n in [1, 0] {
            let r = read(&mut w, json!({"conv": alice})).expect("read");
            assert_eq!((&r["read"], &r["unread"]), (&json!(n), &json!(0)));
        }
        let r = read(
            &mut w,
            json!({"conv": alice, "app_event_id": "00".repeat(32)}),
        );
        assert_eq!(refusal(&r), ("refused", Some("no_such_message")));

        // what the owner's events say of one text, and that no agent is told
        w.run(10_000);
        let of_one: Vec<(String, Value)> = w
            .events_after(since)
            .iter()
            .filter(|e| e["app_event_id"] == ids[0].as_str())
            .map(|e| {
                (
                    e["type"].as_str().expect("type").to_owned(),
                    e["state"].clone(),
                )
            })
            .collect();
        assert_eq!(
            of_one,
            [
                ("message.queued".to_owned(), Value::Null),
                ("message.delivery".to_owned(), json!("delivered")),
                ("message.delivery".to_owned(), json!("read")),
            ]
        );
        let a = w.token("reads", &[("read", "all"), ("send", "all")], 20);
        for (m, p) in [
            ("messages.read", json!({"conv": bob})),
            ("receipts.policy", json!({})),
        ] {
            assert_eq!(refusal(&w.agent(&a, m, p)).0, "permission_denied", "{m}");
        }
        // nor does it see what she has read
        let b = w.token("contacts", &[("contacts.manage", ""), ("read", "all")], 20);
        for t in [&a, &b] {
            let l = w.agent(t, "contacts.list", json!({})).expect("list");
            assert!(l[0]["npub"].is_string() && l[0].get("unread").is_none());
            let l = w.agent(t, "messages.list", json!({"conv": bob}));
            let l = l.expect("list")["messages"].clone();
            let l = l.as_array().expect("rows");
            assert!(!l.is_empty() && l.iter().all(|m| m.get("read").is_none()));
        }
        // the policy is written down, what was read is not
        let row = |m: &str, p: Value| {
            crate::agent_gate::owner_row(m, Some(&crate::world::raw(&p)), &Ok(json!({})))
        };
        assert!(row("messages.read", json!({"conv": bob})).is_none());
        assert!(row("receipts.policy", json!({})).is_none());
        let (_, facts) =
            row("receipts.policy", json!({"receipts": "on", "npub": bob})).expect("a row");
        assert_eq!(facts["receipts"], "on");
        assert_eq!(facts["npub"].as_str().map(str::len), Some(8));
    }

    /// AA7 (P5.5): `again` over the API; an agent does not say it.
    #[test]
    fn aa7_again_over_the_api() {
        let mut w = World::with_contacts(&["bob"], 5_511);
        let (alice, bob) = (w.npub("alice"), w.npub("bob"));
        let old = w.conversations("alice", "bob")[0].clone();
        w.of("bob", "contacts.revoke", json!({"npub": alice}))
            .expect("revoke");
        w.run(MIN);
        let uri = w
            .of("bob", "invite.create", json!({"ttl_s": 3600}))
            .expect("invite")["uri"]
            .clone();
        w.run(MIN);
        let v = w
            .owner("invite.preview", json!({"uri": uri}))
            .expect("view");
        assert_eq!(v["contact"], true);
        for (m, p) in [
            ("invite.accept", json!({"uri": uri})),
            ("search.start", json!({"npub": bob})),
        ] {
            let r = w.owner(m, p.clone());
            assert_eq!(refusal(&r), ("refused", Some("already_contact")), "{m}");
            let a = w.token(m, &[("invite.accept", ""), ("search", "")], 20);
            let mut p = p;
            p["again"] = json!(true);
            let r = w.agent(&a, m, p);
            assert_eq!(refusal(&r), ("permission_denied", Some("owner")), "{m}");
        }
        let r = w
            .owner("invite.accept", json!({"uri": uri, "again": true}))
            .expect("again");
        assert_eq!(r["state"], "requested");
        w.run(MIN);
        let q = w.of("bob", "requests.list", json!({})).expect("requests")[0].clone();
        w.of(
            "bob",
            "requests.accept",
            json!({"id": q["id"], "npub": alice}),
        )
        .expect("accept");
        w.run(5 * MIN);
        let c = w.owner("contacts.list", json!({})).expect("list")[0].clone();
        assert_eq!(c["former"], json!([old]));
        assert_ne!(c["conversation"], json!(old));
        w.owner("send_message", json!({"to": bob, "text": "here again"}))
            .expect("sent");
        w.run(MIN);
        assert_eq!(
            there(&mut w, "bob", &alice).last().expect("one")["text"],
            "here again"
        );
    }
}

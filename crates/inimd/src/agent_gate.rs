//! What an agent's call may touch (ADR-015 §4, §5): checked on the node's
//! thread, after the conversation was found and before anything is done, in
//! one job with the method itself, which stays the one of `node_api` or, for
//! texts, of `texts`.
//!
//! A refusal does not tell: a contact outside the agent's rights, a stranger
//! and an id that does not exist get the same answer.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use inim_core::agents::{self, AgentId, Made};
use inim_core::audit::{self, Outcome};
use inim_core::origins::{self, Asked as Asks, UnderWay};
use inim_core::{Core, CoreError};
use inim_ipc::agents::{Capability, ResolveParams, is_the_owners, need};
use inim_ipc::{
    EnrollmentParams, IdParams, InviteAcceptParams, InviteCreateParams, MessageParams,
    MessagesParams, NpubParams, RejectParams, RequestParams, RpcError, SearchStartParams,
    TransitSetParams, parse_params,
};
use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::types::GroupId;
use inim_node::profile::INIM_APP_KIND;
use inim_node::{Node, SearchState, SearchView};
use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};

use crate::agents::{AGENT_INVITES, AGENT_SEARCHES, Agents, Gone, MET, New, Reach, View, Why};
use crate::approvals::{EXPORT, REQUIRED, RESOLVED, Subject, Waiting};
use crate::events::EventLog;
use crate::lists;
use crate::node_api::{node_err, node_job, not_found, parse_id16, parse_npub, resolve};
use crate::node_host::Job;
use crate::reading::{length, reading_job};
use crate::server::{Daemon, core_err};
use crate::texts::{Asked, contact_of, key_conflict, parse_message, parse_send};
use crate::transit::{Keeper, no_router};

#[cfg(test)]
mod own;
#[cfg(test)]
mod tests;

/// Takes an agent's calls to the node.
#[derive(Debug, Clone)]
pub struct Gate {
    pub agents: Arc<Agents>,
    core: Arc<Mutex<Core>>,
    pub events: Arc<EventLog>,
    /// `None`: inimd runs no router.
    transit: Option<Arc<Keeper>>,
}

/// The one method that is not the node's and may wait for a yes: so it goes
/// this way too. What became of it at the router is not known here, and its
/// answer is null.
pub const TRANSIT: &str = "transit.set";

// ---- conversations -------------------------------------------------------------

/// The other one of a conversation of two.
pub fn peer_of(n: &Node, group: &[u8]) -> Option<[u8; 32]> {
    let members: BTreeSet<Vec<u8>> = n
        .host()
        .engine
        .members(&GroupId::new(group.to_vec()))
        .ok()?
        .iter()
        .map(|m| m.id.as_slice().to_vec())
        .collect();
    let me = n.npub().to_vec();
    if members.len() != 2 || !members.contains(&me) {
        return None;
    }
    members
        .into_iter()
        .find(|m| *m != me)
        .and_then(|m| m.try_into().ok())
}

/// The conversation the owner names for a right, and whose it is.
pub fn for_owner(n: &Node, conv: &str) -> Result<(Vec<u8>, Option<[u8; 32]>), RpcError> {
    let g = resolve(n, conv)?;
    let peer = peer_of(n, &g);
    Ok((g, peer))
}

/// The conversation an agent names, if its rights reach it.
fn reached(n: &Node, reach: &Reach, conv: &str, needs: &str) -> Result<Vec<u8>, RpcError> {
    match resolve(n, conv) {
        Ok(g) if reach.covers(&g) => Ok(g),
        // It may see them all: it hears what the owner does. So does whoever
        // names nothing that could be a conversation.
        Err(e) if reach.all || e.app_code() == Some("invalid_params") => Err(e),
        _ => Err(RpcError::permission_denied(needs)),
    }
}

// ---- the call --------------------------------------------------------------------

fn raw_of<T: Serialize>(p: &T) -> Result<Box<RawValue>, RpcError> {
    serde_json::value::to_raw_value(p).map_err(|e| RpcError::app("internal", e.to_string()))
}

/// The key of a request of mine: an invitation's id is its inviter's choice.
fn request_key(id: &[u8; 16], inviter: &[u8; 32]) -> Vec<u8> {
    [&id[..], &inviter[..]].concat()
}

/// A request of mine that waits for its inviter's answer: using the
/// invitation again sends nothing new.
fn waits(state: Option<&str>) -> bool {
    matches!(state, Some("requested" | "acknowledged"))
}

fn is_open(s: &SearchView) -> bool {
    matches!(
        s.state,
        SearchState::Placing | SearchState::Kept | SearchState::TodayOnly | SearchState::Blocked
    )
}

/// Whom the call asks for: it looks for them, or uses an invitation of theirs.
fn asks_for(n: &Node, now: u64, method: &str, raw: Option<&RawValue>) -> Option<[u8; 32]> {
    match method {
        "search.start" => {
            let p: SearchStartParams = parse_params(raw).ok()?;
            parse_npub(&p.npub).ok()
        }
        "invite.accept" => {
            let p: InviteAcceptParams = parse_params(raw).ok()?;
            n.preview_invitation(&p.uri, now).ok().map(|i| i.npub)
        }
        _ => None,
    }
}

/// Whom the call would let in: it is a yes to a request.
fn lets_in(method: &str, raw: Option<&RawValue>) -> Result<Option<[u8; 32]>, RpcError> {
    Ok(match method {
        "requests.accept" => {
            let p: RequestParams = parse_params(raw)?;
            Some(parse_npub(&p.npub)?)
        }
        "approvals.resolve" => {
            let p: ResolveParams = parse_params(raw)?;
            match Waiting::parse(&p.id)? {
                Waiting::Request(_, who) if p.approve => Some(who),
                _ => None,
            }
        }
        _ => None,
    })
}

/// Whether `who` is a contact that has lost us and waits to be added again.
fn comes_back(n: &Node, who: &[u8; 32]) -> Result<bool, RpcError> {
    let all = n.enrollment_requests().map_err(node_err)?;
    Ok(all.iter().any(|r| r.again && r.npub == *who))
}

/// A call that may go on.
#[derive(Default)]
struct Passed {
    /// Its parameters, if they are others than it came with: the conversation
    /// as it was found, so that the method takes the very one that was checked.
    params: Option<Box<RawValue>>,
    /// What to do, if that is not what `node_api` does.
    job: Option<Job>,
    /// It changes nothing, and the audit log has what it asks about.
    quiet: bool,
    /// Nothing new is asked for, so it needs no yes.
    known: bool,
    /// A new text, and where it goes.
    text: Option<Subject>,
}

/// Whether what is limited is counted: not when a call runs after a yes, for
/// it was counted when the agent asked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Count {
    Yes,
    No,
}

/// Whether the call changes something; two methods only read without their
/// parameter.
pub fn changes(method: &str, raw: Option<&RawValue>) -> bool {
    let given = |key: &str| {
        raw.and_then(|r| serde_json::from_str::<Value>(r.get()).ok())
            .is_some_and(|v| !v[key].is_null())
    };
    match method {
        "box.reading" => given("reading"),
        "offers.policy" => given("policy"),
        "receipts.policy" => given("receipts"),
        m => inim_ipc::method_spec(m).is_some_and(|s| s.mutating),
    }
}

impl Gate {
    pub fn new(d: &Daemon) -> Gate {
        let transit = d.router.is_some().then(|| d.transit.clone());
        Gate::of(d.agents.clone(), d.core.clone(), d.events.clone(), transit)
    }

    pub fn of(
        agents: Arc<Agents>,
        core: Arc<Mutex<Core>>,
        events: Arc<EventLog>,
        transit: Option<Arc<Keeper>>,
    ) -> Gate {
        Gate {
            agents,
            core,
            events,
            transit,
        }
    }

    pub fn core<T>(&self, f: impl FnOnce(&Core) -> Result<T, CoreError>) -> Result<T, RpcError> {
        // Only for a moment: nobody holds this lock while waiting for the
        // node's thread.
        let g = self
            .core
            .lock()
            .map_err(|_| RpcError::app("internal", "core state poisoned"))?;
        f(&g).map_err(core_err)
    }

    /// The method `method` for the agent `id`; `now` in unix ms.
    pub fn run(
        &self,
        n: &mut Node,
        now: u64,
        id: &AgentId,
        method: &str,
        raw: Option<&RawValue>,
    ) -> Result<Value, RpcError> {
        let (page, raw) = lists::split(method, raw)?;
        let began = Instant::now();
        let r = self.checked(n, now, id, method, raw.as_deref());
        self.agents
            .used_node(id, began.elapsed(), self.agents.clock());
        lists::page(method, &page, r?)
    }

    /// What the agent may do now, the conversations that came of it included;
    /// `now` in unix ms.
    pub fn view(&self, id: &AgentId, now: u64) -> Result<View, RpcError> {
        let view = || self.agents.view(id, now / 1000).map_err(Gone::error);
        let v = view()?;
        let new = self.core(|c| self.agents.settle(c))?;
        self.wake(new);
        if new.own { view() } else { Ok(v) }
    }

    fn wake(&self, new: New) {
        if new.told {
            self.events.notify.notify_waiters();
        }
    }

    /// Between two steps of the node: who has come by an agent's way, whose
    /// way was open besides, and whose the conversations are that are new.
    /// The node forgets most of it when two people have met.
    pub fn settle(&self) {
        let r = self.core(|c| {
            let new = self.agents.settle(c)?;
            origins::clean(c.for_agents()?)?;
            Ok(new)
        });
        match r {
            Ok(new) => self.wake(new),
            Err(e) => tracing::error!(error = %e, "whose a new conversation is stays open"),
        }
    }

    /// Writes down that the gate did not let a call pass: for want of a right
    /// or, with a reason, for what is open already.
    fn refused(&self, id: &AgentId, method: &str, e: RpcError) -> RpcError {
        let d = e.data.as_ref();
        let why = match (e.app_code(), d.and_then(|d| d.reason.as_deref())) {
            (Some("permission_denied"), _) => {
                Why::Needs(d.and_then(|d| d.needs.as_deref()).unwrap_or("-"))
            }
            (Some("refused"), Some(reason)) => Why::Reason(reason),
            _ => return e,
        };
        let noted = self.core(|c| self.agents.note_refusal(c, id, method, why));
        if let Err(e) = noted {
            tracing::error!(error = %e, "a refusal is not in the audit log");
        }
        e
    }

    fn checked(
        &self,
        n: &mut Node,
        now: u64,
        id: &AgentId,
        method: &str,
        raw: Option<&RawValue>,
    ) -> Result<Value, RpcError> {
        // Its form first: a call that is not well-formed asked for nothing.
        let unknown = || RpcError::method_not_found(method);
        if !matches!(method, EXPORT | TRANSIT) {
            drop(self.owner_job(method, raw).ok_or_else(unknown)??);
        }
        let view = self.view(id, now)?;
        let needs = need(method);
        let looked = if view.may(needs) {
            // what waits already is not asked for again
            if let Some(answer) = self.asked_before(now, &view, method, raw)? {
                return Ok(answer);
            }
            self.look(n, now, &view, method, raw, Count::Yes)
        } else {
            Err(RpcError::permission_denied(needs.name()))
        };
        let passed = looked.map_err(|e| self.refused(id, method, e))?;
        let waits = match &passed.text {
            Some(t) => view.text_waits(&t.conversation),
            None => !passed.known && self.must_wait(now, &view, method, raw)?,
        };
        if waits {
            let ask = || self.ask(n, now, &view, method, raw, passed.text.as_ref());
            return self.written_down(now / 1000, id, method, raw, None, ask);
        }
        self.act(n, now, &view, method, raw, passed, None)
    }

    /// Runs what the gate has let pass.
    #[allow(clippy::too_many_arguments)] // the call, and what was found out of it
    fn act(
        &self,
        n: &mut Node,
        now: u64,
        view: &View,
        method: &str,
        raw: Option<&RawValue>,
        passed: Passed,
        approval: Option<i64>,
    ) -> Result<Value, RpcError> {
        let id = &view.id;
        let params = passed.params.as_deref().or(raw);
        let job = match passed.job {
            Some(job) => job,
            None => {
                node_job(method, params).ok_or_else(|| RpcError::method_not_found(method))??
            }
        };
        let act = || {
            let whom = asks_for(n, now, method, params);
            let shared = whom.map_or(Ok(false), |k| self.asks(now, Some(id), &k))?;
            let mut v = job(n, now)?;
            if let Err(e) = self.note(now, id, method, &v, whom.map(|k| (k, shared))) {
                tracing::error!(error = %e, "who made it is not written down");
            }
            if let Err(e) = self.say_whose(view, method, &mut v) {
                tracing::error!(error = %e, "the agent is not told whose it is");
            }
            Ok(v)
        };
        let answer = if (changes(method, raw) || method == EXPORT) && !passed.quiet {
            self.written_down(now / 1000, id, method, params, approval, act)?
        } else {
            act()?
        };
        Ok(self.cut(view, method, answer))
    }

    /// Somebody here asks for `whom`, the agent `by` or the owner: written down
    /// before the node lets in who waits ([`origins::asks`]).
    fn asks(&self, now: u64, by: Option<&AgentId>, whom: &[u8; 32]) -> Result<bool, RpcError> {
        self.core(|c| origins::asks(c.for_agents()?, now / 1000, by, whom))
    }

    /// Writes down what the answer says the agent made and, if it asked for
    /// somebody, that this is under way: both or neither. `asked`: whom, and
    /// whether somebody else's way to them is open.
    fn note(
        &self,
        now: u64,
        id: &AgentId,
        method: &str,
        answer: &Value,
        asked: Option<([u8; 32], bool)>,
    ) -> Result<(), RpcError> {
        let Some((kind, object)) = made_by(method, answer) else {
            return Ok(());
        };
        let begins = asked.and_then(|(npub, shared)| {
            let invitation = answer["id"].as_str().and_then(|s| parse_id16(s).ok())?;
            let how = match kind {
                Made::Search => Asks::Search,
                // else it was asked before, and that has ended
                Made::Request if waits(answer["state"].as_str()) => Asks::Request,
                _ => return None,
            };
            let what = UnderWay {
                agent: *id,
                id: invitation,
                npub,
            };
            Some((how, what, shared))
        });
        self.core(|c| {
            let tx = c.for_agents()?.unchecked_transaction()?;
            self.agents.note_made(c, now / 1000, id, kind, &object)?;
            if let Some((how, what, shared)) = &begins {
                origins::begun(&tx, now / 1000, *how, what, *shared)?;
            }
            Ok(tx.commit()?)
        })
    }

    /// Says of what the agent asked for whether the conversation is its own,
    /// once anybody can: `own`.
    fn say_whose(&self, v: &View, method: &str, answer: &mut Value) -> Result<(), RpcError> {
        let whose = |r: &mut Value, npub: &str| {
            let ids = r["id"].as_str().and_then(|s| parse_id16(s).ok());
            let Some((id, k)) = ids.zip(r[npub].as_str().and_then(|s| parse_npub(s).ok())) else {
                return Ok(());
            };
            let own = v.brought(id, k);
            if own || !self.core(|c| origins::is_under_way(c.for_agents()?, &id, &k))? {
                r["own"] = json!(own);
            }
            Ok(())
        };
        match method {
            // that person waited already, and is let in
            "search.start" if answer["id"].is_null() => {
                let who = parse_npub(answer["npub"].as_str().unwrap_or_default())?;
                if self.core(|c| origins::doing(c.for_agents()?, &who))? != Some(v.id) {
                    answer["own"] = json!(false);
                }
                Ok(())
            }
            "enrollment.state" if answer["state"] == "established" => whose(answer, "inviter"),
            "search.list" => {
                let rows = answer.as_array_mut().into_iter().flatten();
                let mut found = rows.filter(|r| r["state"] == "found");
                found.try_for_each(|r| whose(r, "npub"))
            }
            _ => Ok(()),
        }
    }

    /// Runs a call after a yes. Its rights are looked at once more; what was
    /// counted when the agent asked is not counted again.
    pub fn with_a_yes(
        &self,
        n: &mut Node,
        now: u64,
        view: &View,
        method: &str,
        raw: &RawValue,
        approval: i64,
    ) -> Result<Value, RpcError> {
        let passed = self.look(n, now, view, method, Some(raw), Count::No)?;
        self.act(n, now, view, method, Some(raw), passed, Some(approval))
    }

    /// Acts with a row in the audit log. The row comes first: without it
    /// nothing happens, and one that is not completed says so.
    fn written_down(
        &self,
        now: u64,
        id: &AgentId,
        method: &str,
        params: Option<&RawValue>,
        approval: Option<i64>,
        act: impl FnOnce() -> Result<Value, RpcError>,
    ) -> Result<Value, RpcError> {
        let row = self.core(|c| audit::begin(c.for_agents()?, now, id, method))?;
        let result = act();
        let (outcome, mut detail) = record_of(method, params, &result);
        if let Some(no) = approval {
            detail["approval"] = json!(no);
        }
        if let Err(e) = self.core(|c| audit::finish(c.for_agents()?, row, outcome, Some(detail))) {
            tracing::error!(error = %e, "a row of the audit log is not completed");
        }
        result
    }

    /// Whether the call may touch what it names; texts and people approached
    /// are counted here.
    fn look(
        &self,
        n: &Node,
        now: u64,
        v: &View,
        method: &str,
        raw: Option<&RawValue>,
        count: Count,
    ) -> Result<Passed, RpcError> {
        let own = |kind, object: &[u8]| self.agents.made_by(&v.id, kind, object);
        let agents = |kind, object: &[u8]| self.agents.made_by_an_agent(kind, object);
        // The yes closes the conversation there is, and says that whoever asks
        // is still that person: the owner's to say.
        if let Some(who) = lets_in(method, raw)?
            && comes_back(n, &who)?
        {
            return Err(RpcError::permission_denied("owner"));
        }
        match method {
            "messages.list" | "messages.get" => {
                let given = match method {
                    "messages.list" => {
                        let mut p: MessagesParams = parse_params(raw)?;
                        p.conv = hex::encode(reached(n, &v.read, &p.conv, "read")?);
                        // what the nodes write each other is nothing to read
                        p.service = Some(false);
                        raw_of(&p)?
                    }
                    _ => {
                        let mut p: MessageParams = parse_params(raw)?;
                        p.conv = hex::encode(reached(n, &v.read, &p.conv, "read")?);
                        raw_of(&p)?
                    }
                };
                return Ok(Passed {
                    job: reading_job(method, Some(&given), false).transpose()?,
                    ..Passed::default()
                });
            }
            "send_message" => {
                let mut p = parse_send(raw)?;
                let mut text = None;
                let (g, quiet, job) = match self.asked(n, now, Some(&v.id), &p)? {
                    Asked::Before(k) => {
                        if !v.send.covers(&k.group) {
                            return Err(RpcError::permission_denied("send"));
                        }
                        // Nothing is sent, so nothing is counted. The first
                        // time there is a row, for the one of the call before
                        // may say no more than that it was cut off; a row each
                        // time would let an agent push out its others.
                        (k.group.clone(), !k.first, self.known_job(k))
                    }
                    asked => {
                        let g = reached(n, &v.send, &p.to, "send")?;
                        if matches!(asked, Asked::Otherwise) {
                            return Err(key_conflict());
                        }
                        // The node would refuse the owner too; an agent whose
                        // right was for this one has none for the new one.
                        if n.is_former(&g) {
                            return Err(if v.send.all {
                                RpcError::refused("conversation_closed")
                            } else {
                                RpcError::permission_denied("send")
                            });
                        }
                        if count == Count::Yes {
                            self.agents
                                .take_text(v, p.text.len(), self.agents.clock())?;
                        }
                        text = Some(Subject {
                            peer: contact_of(n, &g)?,
                            conversation: g.clone(),
                        });
                        let send = parse_send(raw)?;
                        (g.clone(), false, self.send_job(v.id, g, send))
                    }
                };
                p.to = hex::encode(g);
                return Ok(Passed {
                    params: Some(raw_of(&p)?),
                    job: Some(job),
                    quiet,
                    known: text.is_none(),
                    text,
                });
            }
            "messages.withdraw" | "messages.send_again" => {
                let (conv, id) = parse_message(raw)?;
                let g = reached(n, &v.send, &conv, "send")?;
                // its own: of all others it hears what it hears of none
                if self.text_by(&id)? != Some(v.id) {
                    return Err(not_found("message"));
                }
                let params = raw_of(&MessageParams {
                    conv: hex::encode(&g),
                    app_event_id: hex::encode(id),
                })?;
                let job = if method == "messages.withdraw" {
                    self.agents.take_withdrawal(v, self.agents.clock())?;
                    self.withdraw_job(g, id)
                } else {
                    // it goes to the contact as any text does
                    let long = length(n, &g, &hex::encode(id))?;
                    self.agents.take_text(v, long, self.agents.clock())?;
                    self.again_job(g, id)
                };
                return Ok(Passed {
                    params: Some(params),
                    job: Some(job),
                    ..Passed::default()
                });
            }
            "invite.create" => {
                let p: InviteCreateParams = parse_params(raw)?;
                if p.auto_accept && !self.agents.auto_accept() {
                    // the owner's to allow, for the profile (spec §10.5)
                    return Err(RpcError::permission_denied("owner"));
                }
                let rows = n.db().invite_outs().map_err(node_err)?;
                let open = rows.iter().filter(|r| r.state == "outstanding");
                if open.filter(|r| agents(Made::Invite, &r.id)).count() >= AGENT_INVITES {
                    return Err(RpcError::refused("invitations_full"));
                }
            }
            "invite.state" | "invite.revoke" => {
                let p: IdParams = parse_params(raw)?;
                if !own(Made::Invite, &parse_id16(&p.id)?) {
                    return Err(not_found("invitation"));
                }
            }
            "invite.accept" => {
                let p: InviteAcceptParams = parse_params(raw)?;
                // the new contact takes the place of the one there is, and
                // that ends a conversation: the owner's to say, as the yes
                if p.again {
                    return Err(RpcError::permission_denied("owner"));
                }
                let i = n.preview_invitation(&p.uri, now).map_err(node_err)?;
                let state = n.enrollment_state(&i.id, &i.npub).map_err(node_err)?;
                let contact = n.db().is_active_peer(&i.npub).map_err(node_err)?;
                let pending = waits(state.as_deref());
                if (pending || (contact && state.is_some()))
                    && own(Made::Request, &request_key(&i.id, &i.npub))
                {
                    // its own, again: the node answers with the first one
                    return Ok(Passed {
                        known: true,
                        ..Passed::default()
                    });
                }
                if count == Count::Yes {
                    self.agents.take_approach(&v.id, self.agents.clock())?;
                }
                // Somebody else's request is not to become this agent's: the
                // node would answer with that one.
                if contact {
                    return Err(RpcError::refused("already_contact"));
                }
                if pending {
                    return Err(RpcError::refused("enrollment_pending"));
                }
            }
            "enrollment.state" => {
                let p: EnrollmentParams = parse_params(raw)?;
                let key = request_key(&parse_id16(&p.id)?, &parse_npub(&p.inviter)?);
                if !own(Made::Request, &key) {
                    return Err(not_found("enrollment"));
                }
            }
            "search.start" => {
                let p: SearchStartParams = parse_params(raw)?;
                if p.again {
                    return Err(RpcError::permission_denied("owner"));
                }
                let who = parse_npub(&p.npub)?;
                // before any answer: each says something about that person
                if count == Count::Yes {
                    self.agents.take_approach(&v.id, self.agents.clock())?;
                }
                let mut open = n.searches().map_err(node_err)?;
                open.retain(is_open);
                match open.iter().find(|s| s.npub == who) {
                    // The node would end that search for the new one.
                    Some(s) if !own(Made::Search, &s.id) => {
                        return Err(RpcError::refused("search_open"));
                    }
                    Some(_) => {}
                    None => {
                        open.retain(|s| agents(Made::Search, &s.id));
                        if open.len() >= AGENT_SEARCHES {
                            return Err(RpcError::refused("searches_full"));
                        }
                    }
                }
            }
            "search.now" | "search.withdraw" => {
                let p: IdParams = parse_params(raw)?;
                if !own(Made::Search, &parse_id16(&p.id)?) {
                    return Err(not_found("search"));
                }
            }
            "requests.reject" => {
                let p: RejectParams = parse_params(raw)?;
                // of a contact it ends the contact
                if p.block
                    && !v.has(Capability::ContactsManage)
                    && comes_back(n, &parse_npub(&p.npub)?)?
                {
                    return Err(RpcError::permission_denied(
                        Capability::ContactsManage.as_str(),
                    ));
                }
            }
            EXPORT => {
                if let Some(yes) = self.export_allowed(now, v, raw)? {
                    return Ok(Passed {
                        job: Some(self.export_job(yes)),
                        known: true,
                        ..Passed::default()
                    });
                }
            }
            TRANSIT => {
                let p: TransitSetParams = parse_params(raw)?;
                let keeper = self.transit.clone().ok_or_else(no_router)?;
                let new = keeper.is_new(&p)?;
                let gate = self.clone();
                return Ok(Passed {
                    job: Some(Box::new(move |_, now| {
                        if new {
                            if count == Count::Yes {
                                // before it is done, as with the audit log
                                let at = now / 1000;
                                gate.core(|c| agents::note_transit(c.for_agents()?, at))?;
                            }
                            keeper.keep(&p)?;
                        }
                        Ok(Value::Null)
                    })),
                    quiet: !new,
                    known: !new,
                    ..Passed::default()
                });
            }
            _ => {
                if let Some(job) = self.approval_job(Some(v), method, raw) {
                    return Ok(Passed {
                        job: Some(job?),
                        ..Passed::default()
                    });
                }
            }
        }
        Ok(Passed::default())
    }

    /// The owner's job for `method`; `None`: it is not one of the node's.
    pub fn owner_job(&self, method: &str, raw: Option<&RawValue>) -> Option<Result<Job, RpcError>> {
        let (page, rest) = match lists::split(method, raw) {
            Ok(x) => x,
            Err(e) => return Some(Err(e)),
        };
        let job = self.whole_job(method, rest.as_deref())?;
        let Some(method) = inim_ipc::method_spec(method).map(|m| m.name) else {
            return Some(job);
        };
        Some(
            job.map(|job| -> Job {
                Box::new(move |n, now| lists::page(method, &page, job(n, now)?))
            }),
        )
    }

    /// The same, a list in one piece.
    fn whole_job(&self, method: &str, raw: Option<&RawValue>) -> Option<Result<Job, RpcError>> {
        if let Some(job) = self.text_job(method, raw) {
            return Some(job);
        }
        if let Some(job) = reading_job(method, raw, true) {
            return Some(job);
        }
        if let Some(job) = self.approval_job(None, method, raw) {
            return Some(job);
        }
        let job = node_job(method, raw)?;
        Some(match method {
            "invite.accept" => job.and_then(|job| {
                let p: InviteAcceptParams = parse_params(raw)?;
                Ok(self.owner_asks("invite.accept", raw, self.clone().asks_again(p.uri, job)))
            }),
            "search.start" => job.map(|job| self.owner_asks("search.start", raw, job)),
            "contacts.revoke" | "blocklist.add" => job.and_then(|job| {
                let p: NpubParams = parse_params(raw)?;
                Ok(self.clone().removes(parse_npub(&p.npub)?, job))
            }),
            "requests.reject" => job.and_then(|job| {
                let p: RejectParams = parse_params(raw)?;
                Ok(match p.block {
                    true => self.clone().removes(parse_npub(&p.npub)?, job),
                    false => job,
                })
            }),
            _ => job,
        })
    }

    /// The owner asks for somebody: what agents have under way with that person
    /// is not theirs alone any more, though the node may keep no trace of it.
    fn owner_asks(&self, method: &'static str, raw: Option<&RawValue>, job: Job) -> Job {
        let (gate, raw) = (self.clone(), raw.map(ToOwned::to_owned));
        Box::new(move |n, now| {
            if let Some(whom) = asks_for(n, now, method, raw.as_deref()) {
                gate.asks(now, None, &whom)?;
            }
            job(n, now)
        })
    }

    /// The owner removes a contact: whose their next conversation is, is
    /// decided by who brings them then (ADR-015 §4). When an agent removes
    /// one, it is not: else it could make the owner's contacts its own.
    fn removes(self, who: [u8; 32], job: Job) -> Job {
        Box::new(move |n, now| {
            let r = job(n, now)?;
            if let Err(e) = self.core(|c| origins::removed(c.for_agents()?, &who)) {
                tracing::error!(error = %e, "that the owner removed a contact is not written down");
            }
            Ok(r)
        })
    }

    /// A public link may be asked again when a request to it has ended: the
    /// new one is the owner's, whoever made the last.
    fn asks_again(self, uri: String, job: Job) -> Job {
        Box::new(move |n, now| {
            let ended = n
                .preview_invitation(&uri, now)
                .ok()
                .map(|i| (i.id, i.npub))
                .filter(|(id, k)| {
                    n.enrollment_state(id, k)
                        .is_ok_and(|s| s.is_some() && !waits(s.as_deref()))
                });
            let r = job(n, now)?;
            if let Some((id, k)) = ended
                && waits(r["state"].as_str())
                && let Err(e) = self.core(|c| {
                    self.agents
                        .forget_made(c, Made::Request, &request_key(&id, &k))
                })
            {
                tracing::error!(error = %e, "whose request it is now is not written down");
            }
            Ok(r)
        })
    }

    /// The answer as far as the agent may see it.
    fn cut(&self, v: &View, method: &str, mut answer: Value) -> Value {
        // what the owner has read is the owner's alone (Phase 5 patch P5.5)
        let rows: &mut [Value] = match method {
            "contacts.list" => answer.as_array_mut().map_or(&mut [], Vec::as_mut_slice),
            "messages.list" => answer["messages"]
                .as_array_mut()
                .map_or(&mut [], Vec::as_mut_slice),
            "messages.get" => std::slice::from_mut(&mut answer["message"]),
            _ => &mut [],
        };
        for r in rows.iter_mut().filter_map(Value::as_object_mut) {
            r.remove("unread");
            r.remove("read");
        }
        if v.has(Capability::ContactsManage) {
            return answer;
        }
        let Some(rows) = answer.as_array_mut() else {
            return answer;
        };
        let own = |r: &Value, kind| {
            r["id"]
                .as_str()
                .and_then(|s| hex::decode(s).ok())
                .is_some_and(|id| self.agents.made_by(&v.id, kind, &id))
        };
        let covered = |g: &Value| {
            g.as_str()
                .and_then(|s| hex::decode(s).ok())
                .is_some_and(|g| v.read.covers(&g))
        };
        match method {
            "contacts.list" if !v.read.all => rows.retain_mut(|r| {
                // Not a word of another one: whoever may read a former
                // conversation is not told that there is a new one.
                if !covered(&r["conversation"]) {
                    r["conversation"] = Value::Null;
                    r["conversation_state"] = Value::Null;
                }
                let mut any = false;
                for k in ["conversations", "former"] {
                    if let Some(l) = r[k].as_array_mut() {
                        l.retain(covered);
                        any |= !l.is_empty();
                    }
                }
                any
            }),
            "invite.list" => rows.retain(|r| own(r, Made::Invite)),
            "search.list" => rows.retain(|r| own(r, Made::Search)),
            _ => {}
        }
        answer
    }
}

/// What the answer says was made.
fn made_by(method: &str, answer: &Value) -> Option<(Made, Vec<u8>)> {
    let id = || hex::decode(answer["id"].as_str()?).ok();
    match method {
        "invite.create" => Some((Made::Invite, id()?)),
        // no id when the person's own request was accepted instead
        "search.start" => Some((Made::Search, id()?)),
        "link.create" => Some((Made::Link, id()?)),
        "invite.accept" => {
            let inviter = parse_npub(answer["inviter"].as_str()?).ok()?;
            Some((Made::Request, [id()?, inviter.to_vec()].concat()))
        }
        _ => None,
    }
}

// ---- audit -------------------------------------------------------------------------

/// What the audit log keeps of a call of the owner to the node (ADR-015 §8):
/// of what opens or closes the profile to somebody. Not of texts, petnames,
/// or what is on the screen, nor of a call the node never got.
pub fn owner_row(
    method: &str,
    raw: Option<&RawValue>,
    result: &Result<Value, RpcError>,
) -> Option<(Outcome, Value)> {
    let quiet = matches!(
        method,
        "send_message"
            | "messages.send_again"
            | "messages.withdraw"
            | "messages.read"
            | "contacts.rename"
            | "box.screen"
            | "box.npub_copied"
    );
    let unheard = result.as_ref().is_err_and(|e| {
        matches!(
            e.app_code(),
            Some("locked" | "not_initialized" | "no_identity" | "no_router")
        )
    });
    (!quiet && !unheard && changes(method, raw)).then(|| record_of(method, raw, result))
}

/// Outcome and facts of a call for the audit log: ids, sizes, states and
/// codes. An npub is its first eight hex digits, as the display shows it.
/// Never a text, a name, a note, a URI or a token. Of a rejected request only
/// its id: rejecting leaves nothing (AC-T-30).
pub fn record_of(
    method: &str,
    raw: Option<&RawValue>,
    result: &Result<Value, RpcError>,
) -> (Outcome, Value) {
    let p: Value = raw
        .and_then(|r| serde_json::from_str(r.get()).ok())
        .unwrap_or(Value::Null);
    let answer = result.as_ref().unwrap_or(&Value::Null);
    // one that waits has made nothing yet; of a text it is known where to
    let waits = answer["state"] == "needs_approval";
    let a = if waits && method != "send_message" {
        &Value::Null
    } else {
        answer
    };
    let short = |v: &Value| {
        v.as_str()
            .and_then(|s| parse_npub(s).ok())
            .map(|k| json!(hex::encode(&k[..4])))
    };
    let mut d = Map::new();
    let mut put = |k: &str, v: Option<Value>| {
        if let Some(v) = v
            && !v.is_null()
        {
            d.insert(k.to_owned(), v);
        }
    };
    let id = |v: &Value| v["id"].as_str().map(|s| json!(s));
    match method {
        "send_message" | "messages.send_again" | "messages.withdraw" => {
            let conv = p["to"].as_str().or(p["conv"].as_str());
            let g = a["group"].as_str().or(conv);
            put(
                "conversation",
                g.filter(|g| !g.starts_with("npub")).map(|g| json!(g)),
            );
            let id = a["app_event_id"].as_str().or(p["app_event_id"].as_str());
            put("message", id.map(|m| json!(m)));
            put("bytes", p["text"].as_str().map(|t| json!(t.len())));
            put(
                "repeated",
                a["repeated"].as_bool().filter(|r| *r).map(|r| json!(r)),
            );
            put("gone", Some(a["gone"].clone()));
            for k in ["maybe", "has"] {
                put(k, a[k].as_array().map(|l| json!(l.len())));
            }
        }
        "contacts.rename" | "contacts.revoke" | "blocklist.add" | "blocklist.remove"
        | "offers.accept" | "offers.refuse" => put("npub", short(&p["npub"])),
        "invite.create" => {
            put("id", id(a));
            put("expires_at", Some(a["expires_at"].clone()));
            put("auto_accept", Some(a["auto_accept"].clone()));
        }
        "invite.accept" => {
            put("id", id(a));
            put("npub", short(&a["inviter"]));
            put("link", Some(a["link"].clone()));
        }
        "search.start" => {
            put("id", id(a));
            put("npub", short(&p["npub"]));
            put("state", Some(a["state"].clone()));
        }
        "requests.accept" => {
            put("id", id(&p));
            put("npub", short(&p["npub"]));
        }
        "requests.reject" => {
            put("id", id(&p));
            put(
                "blocked",
                p["block"].as_bool().filter(|b| *b).map(|b| json!(b)),
            );
        }
        "link.create" => put("id", id(a)),
        "invite.revoke" | "link.revoke" | "search.now" | "search.withdraw" => put("id", id(&p)),
        "box.reading" => put("reading", Some(p["reading"].clone())),
        TRANSIT => {
            for k in ["enabled", "share_percent", "max_tunnels"] {
                put(k, Some(p[k].clone()));
            }
        }
        "offers.policy" => put("policy", Some(p["policy"].clone())),
        "approvals.resolve" | "approvals.withdraw" => {
            let yes = p["approve"].as_bool();
            // of a request that is refused its id alone, as with
            // `requests.reject`
            match p["id"].as_str().map(Waiting::parse) {
                Some(Ok(Waiting::Call(no))) => put("approval", Some(json!(no))),
                Some(Ok(Waiting::Request(id, k))) => {
                    put("id", Some(json!(hex::encode(id))));
                    if yes == Some(true) {
                        put("npub", Some(json!(hex::encode(&k[..4]))));
                    }
                }
                Some(Ok(Waiting::Offer(k))) => put("npub", Some(json!(hex::encode(&k[..4])))),
                _ => {}
            }
            put("approve", yes.map(|y| json!(y)));
            put("state", Some(a["state"].clone()));
        }
        "receipts.policy" => {
            put("npub", short(&p["npub"]));
            put("receipts", Some(p["receipts"].clone()));
        }
        _ => {}
    }
    if waits {
        put("waits", call_no(answer["approval"].as_str()));
    }
    let outcome = match result {
        Ok(_) => Outcome::Ok,
        Err(e) => {
            put("code", e.app_code().map(|c| json!(c)));
            put(
                "reason",
                e.data
                    .as_ref()
                    .and_then(|x| x.reason.as_deref())
                    .map(|r| json!(r)),
            );
            let waits = e.data.as_ref().and_then(|x| x.approval.as_deref());
            put("waits", call_no(waits));
            if e.app_code() == Some("refused") {
                Outcome::Refused
            } else {
                Outcome::Failed
            }
        }
    };
    (outcome, Value::Object(d))
}

/// The number in the id of a call that waits.
fn call_no(id: Option<&str>) -> Option<Value> {
    match Waiting::parse(id?).ok()? {
        Waiting::Call(no) => Some(json!(no)),
        _ => None,
    }
}

// ---- events ------------------------------------------------------------------------

/// Whether the event is about a call of this agent.
fn asked_it(e: &Value, v: &View) -> bool {
    e["agent"].as_str() == Some(&*hex::encode(v.id))
}

/// The event as an agent sees it, if it may (ADR-015 §4). `made`: whether
/// this agent made an object. **A type that is not named here is hidden.**
pub fn shown(e: &Value, v: &View, made: impl Fn(Made, &[u8]) -> bool) -> Option<Value> {
    use Capability::*;
    let bytes = |k: &str| e[k].as_str().and_then(|s| hex::decode(s).ok());
    // an event that does not say its conversation is only for who reads all
    let covered = |r: &Reach| r.all || bytes("group").is_some_and(|g| r.covers(&g));
    let own = |c, kind, key: &str| v.has(c) && bytes(key).is_some_and(|object| made(kind, &object));
    let own_invite = || own(InviteCreate, Made::Invite, "invitation_id");
    let own_request = || {
        v.has(InviteAccept)
            && bytes("invitation_id").is_some_and(|id| {
                e["npub"]
                    .as_str()
                    .and_then(|s| parse_npub(s).ok())
                    .is_some_and(|k| made(Made::Request, &[id, k.to_vec()].concat()))
            })
    };
    // what the agent began with this person: a link is an invitation for many,
    // a search one for this person alone
    let began = || {
        own_invite()
            || own_request()
            || own(Admin, Made::Link, "invitation_id")
            || own(Search, Made::Search, "invitation_id")
    };
    // the conversation is its own
    let brought = || {
        let id = bytes("invitation_id").and_then(|id| id.try_into().ok());
        let npub = e["npub"].as_str().and_then(|s| parse_npub(s).ok());
        id.zip(npub).is_some_and(|(id, k)| v.brought(id, k))
    };
    // only the owner knows of the call, and who made it
    let owners = || e["method"].as_str().is_none_or(is_the_owners);
    let see = match e["type"].as_str()? {
        "node.started" | "node.stopped" | "resync" => true,
        "node.failed" => {
            // the detail may name files
            let mut e = e.clone();
            e.as_object_mut()?.remove("detail");
            return Some(e);
        }
        "message" => e["kind"] != INIM_APP_KIND && covered(&v.read),
        // (events.rs leaves out what tells the agent of a text of its own)
        "message.queued"
        | "message.withdrawn"
        | "message.invalidated"
        | "message.restored"
        | "group.created"
        | "group.invited"
        | "group.joined"
        | "group.forked"
        | "group.recovered"
        | "group.recovery_parked"
        | "group.member_recovered"
        | "group.ended"
        | "group.returned"
        | "group.rift"
        | "group.mended" => covered(&v.read),
        // null while the group is being founded
        "group.change" => !e["group"].is_null() && covered(&v.read),
        "message.delivery" | "message.not_delivered" => covered(&v.send),
        "contact.added" | "revocation.changed" | "profile.updated" | "welcome.failed"
        | "welcome.unusable" => v.has(ContactsManage),
        "enrollment.established" => {
            if !(v.has(ContactsManage) || began() || brought()) {
                return None;
            }
            let mut e = e.clone();
            e["own"] = json!(brought());
            return Some(e);
        }
        MET => asked_it(e, v),
        "enrollment.failed" => v.has(ContactsManage) || began(),
        "enrollment.request" => v.has(ApprovalsResolve) || own_invite(),
        "invitation.expired" => own_invite(),
        "search.changed" => v.has(ContactsManage) || own(Search, Made::Search, "search_id"),
        "link.requests" | "box.requests" | "offer.request" | "offer.completed"
        | "offer.expired" => v.has(ApprovalsResolve),
        REQUIRED => v.has(ApprovalsResolve) && !owners() && !asked_it(e, v),
        RESOLVED => asked_it(e, v) || (v.has(ApprovalsResolve) && !owners()),
        "link.expired" | "lane.migrated" | "peer.key_mismatch" | "credential.rotated"
        | "bootstrap.expired" | "rotation.overdue" | "card.updated" | "op.failed" => v.has(Admin),
        _ => false,
    };
    see.then(|| e.clone())
}

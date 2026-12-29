//! Approvals (ADR-015 §9; Phase 6 patch P6.3a). A call of an agent whose right
//! asks is kept until somebody decides; after the yes that very call runs,
//! once, under the agent's name. What others ask of the profile, contact
//! requests and transport offers, is the node's and stays there: it is listed
//! beside the calls, and decided by the functions of `requests.*` and
//! `offers.*`.
//!
//! All of it runs on the node's thread, one call after another. When inimd
//! dies in the middle of a yes, the next start finds the call `running`: a
//! text is sent by its key, once and only once (ADR-015 §11); any other call
//! may have been done, and is not done again.

use inim_core::agents::AgentId;
use inim_core::approvals::{self, Approval, Ask, State, Tells};
use inim_core::{Core, CoreError, agents, texts};
use inim_ipc::agents::{
    ApprovalParams, ApprovalsParams, Capability, ResolveParams, is_the_owners, need, waits,
};
use inim_ipc::{ExportIdentityParams, InviteAcceptParams, RpcError, SendParams, parse_params};
use inim_node::{Node, Npub};
use serde_json::value::RawValue;
use serde_json::{Value, json};

use crate::agent_gate::{Gate, TRANSIT, changes};
use crate::agents::{Gone, View};
use crate::node_api::{
    node_err, node_job, not_found, npub_str, parse_id16, parse_npub, request_name, untrusted,
};
use crate::node_host::Job;
use crate::texts::{is_there, key_conflict, may_be_sent, names, parse_send};

#[cfg(test)]
mod tests;

/// The types of its events.
pub const REQUIRED: &str = "approval.required";
pub const RESOLVED: &str = "approval.resolved";
/// The one call the agent makes itself after the yes: its result is a secret
/// and is kept nowhere.
pub const EXPORT: &str = "export_identity";

/// Of what a call says, `approvals.list` shows so many characters a field:
/// all that can wait at once has to fit into one answer
/// ([`inim_ipc::MAX_LINE`]). `approvals.state` shows the whole call.
const SHOWN: usize = 500;
/// How many calls that are over the list has at most.
const SETTLED_SHOWN: usize = 100;
/// The longest call that waits, as JSON; a text may be as long as any other.
const MAX_CALL: usize = 8 * 1024;

// ---- names -----------------------------------------------------------------------

/// What waits for a decision, by the id the API gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waiting {
    /// A call of an agent, kept here.
    Call(i64),
    /// Somebody asks to be a contact (the node's).
    Request([u8; 16], Npub),
    /// A transport offer (the node's).
    Offer(Npub),
}

impl Waiting {
    pub fn parse(s: &str) -> Result<Waiting, RpcError> {
        let parts: Vec<&str> = s.trim().split(':').collect();
        match parts[..] {
            ["call", n] => n.parse().ok().filter(|n: &i64| *n > 0).map(Waiting::Call),
            ["request", id, npub] => parse_id16(id)
                .ok()
                .zip(parse_npub(npub).ok())
                .map(|(id, k)| Waiting::Request(id, k)),
            ["offer", npub] => parse_npub(npub).ok().map(Waiting::Offer),
            _ => None,
        }
        .ok_or_else(|| {
            RpcError::invalid_params("id is that of a row of approvals.list, for instance call:17")
        })
    }

    pub fn name(&self) -> String {
        match self {
            Waiting::Call(n) => format!("call:{n}"),
            Waiting::Request(id, k) => request_name(id, k),
            Waiting::Offer(k) => crate::node_api::offer_name(k),
        }
    }
}

fn name_of(a: &Approval) -> String {
    Waiting::Call(a.id).name()
}

// ---- what is told ------------------------------------------------------------------

/// Puts the fields of `more` into `o`.
fn put_all(o: &mut Value, more: Option<&str>) {
    let more: Option<Value> = more.and_then(|m| serde_json::from_str(m).ok());
    if let (Some(o), Some(Value::Object(m))) = (o.as_object_mut(), more) {
        o.extend(m);
    }
}

/// The event `kind` about a call: ids and codes, never what it says.
fn told(kind: &'static str) -> impl FnOnce(&Approval) -> Tells {
    move |a| {
        let mut o = json!({
            "approval": name_of(a),
            "agent": hex::encode(a.agent),
            "method": a.method,
        });
        if let Some(g) = &a.conversation {
            o["group"] = json!(hex::encode(g));
        }
        if kind == RESOLVED {
            o["state"] = json!(a.state.as_str());
            put_all(&mut o, a.outcome.as_deref());
        }
        (kind, o.to_string())
    }
}

/// What is kept of an answer: ids, never a URI.
fn came_of(method: &str, v: &Value) -> Value {
    match method {
        "send_message" => json!({ "app_event_id": v["app_event_id"] }),
        "invite.create" => json!({ "invitation_id": v["id"] }),
        "invite.accept" => json!({ "invitation_id": v["id"], "npub": v["inviter"] }),
        // no id when the person had asked already and is let in
        "search.start" => json!({ "search_id": v["id"] }),
        "link.create" => json!({ "link_id": v["id"] }),
        _ => json!({}),
    }
}

fn why(code: Option<&str>, reason: Option<&str>) -> Value {
    json!({ "error": code, "reason": reason })
}

fn error_of(e: &RpcError) -> Value {
    why(
        e.app_code(),
        e.data.as_ref().and_then(|d| d.reason.as_deref()),
    )
}

/// The answer to a call that waits, or did.
fn waiting(a: &Approval, repeated: bool) -> Result<Value, RpcError> {
    if a.method == EXPORT {
        return Err(RpcError::approval_required(&name_of(a)));
    }
    let mut o = json!({
        "state": "needs_approval",
        "approval": name_of(a),
        "repeated": repeated,
    });
    if a.state.is_settled() {
        o["state"] = json!(a.state.as_str());
    } else {
        o["expires_at"] = json!(a.expires_at);
    }
    if let Some(g) = &a.conversation {
        o["group"] = json!(hex::encode(g));
    }
    Ok(o)
}

/// A call as it is compared with another one: its fields in order.
fn canonical(raw: Option<&RawValue>) -> String {
    raw.and_then(|r| serde_json::from_str::<Value>(r.get()).ok())
        .unwrap_or_else(|| json!({}))
        .to_string()
}

fn params_of(a: &Approval) -> Result<Box<RawValue>, RpcError> {
    let p = a.params.clone().unwrap_or_default();
    RawValue::from_string(p).map_err(|e| RpcError::app("internal", e.to_string()))
}

/// What a call that waits is for, checked and found.
pub struct Subject {
    pub conversation: Vec<u8>,
    pub peer: Option<Npub>,
}

// ---- asking ------------------------------------------------------------------------

impl Gate {
    /// Whether the call waits for a yes. Of texts the gate finds out itself:
    /// it depends on the conversation. Transit is not switched often without
    /// one, whatever the right is.
    pub fn must_wait(
        &self,
        now: u64,
        v: &View,
        method: &str,
        raw: Option<&RawValue>,
    ) -> Result<bool, RpcError> {
        if !waits(method) || (method != EXPORT && !changes(method, raw)) {
            return Ok(false);
        }
        if method == TRANSIT && !v.waits(need(method)) {
            return self.core(|c| agents::transit_is_used_up(c.for_agents()?, now / 1000));
        }
        Ok(v.waits(need(method)))
    }

    /// The answer to a call that waits already, or that somebody has said no
    /// to: nothing is asked twice.
    pub fn asked_before(
        &self,
        now: u64,
        v: &View,
        method: &str,
        raw: Option<&RawValue>,
    ) -> Result<Option<Value>, RpcError> {
        if method != "send_message" {
            if !self.must_wait(now, v, method, raw)? {
                return Ok(None);
            }
            let call = canonical(raw);
            let a = self.approval(now, |c| {
                approvals::same(c.for_agents()?, &v.id, method, &call)
            })?;
            return a.map(|a| waiting(&a, true)).transpose();
        }
        let p = parse_send(raw)?;
        let Some(key) = &p.idempotency_key else {
            return Ok(None);
        };
        let a = self.approval(now, |c| approvals::with_key(c.for_agents()?, &v.id, key))?;
        // One that ran has its message, and one that failed has none: the key
        // says so as it does of every other text.
        let Some(a) = a.filter(|a| {
            matches!(
                a.state,
                State::Open | State::Running | State::Rejected | State::Withdrawn | State::Expired
            )
        }) else {
            return Ok(None);
        };
        let group = a.conversation.as_deref().unwrap_or_default();
        if !v.send.covers(group) {
            // refused as without a key
            return Ok(None);
        }
        let text = params_of(&a).ok().and_then(|r| parse_send(Some(&r)).ok());
        // of a call that is settled nobody can say any more what it said
        let same = a.state.is_settled()
            || text.is_some_and(|t| t.text == p.text && t.reply_to == p.reply_to);
        if !same || !names(&p.to, group, a.peer.as_ref()) {
            return Err(key_conflict());
        }
        waiting(&a, true).map(Some)
    }

    fn approval(
        &self,
        now: u64,
        f: impl FnOnce(&Core) -> Result<Option<Approval>, CoreError>,
    ) -> Result<Option<Approval>, RpcError> {
        self.core(|c| {
            self.end_approvals(c, now)?;
            f(c)
        })
    }

    /// Keeps the call until somebody decides. The agent hears that, and of
    /// an export that it has to come again.
    pub fn ask(
        &self,
        n: &Node,
        now: u64,
        v: &View,
        method: &str,
        raw: Option<&RawValue>,
        text: Option<&Subject>,
    ) -> Result<Value, RpcError> {
        let (params, key) = match text {
            Some(t) => {
                let mut p = parse_send(raw)?;
                may_be_sent(n, now, &t.conversation, &p)?;
                p.to = hex::encode(&t.conversation);
                // the key makes sure that it is sent once, whatever happens
                let key = match p.idempotency_key.take() {
                    Some(k) => k,
                    None => inim_ipc::new_idempotency_key()
                        .map_err(|e| RpcError::app("internal", e.to_string()))?,
                };
                p.idempotency_key = Some(key.clone());
                let p = serde_json::to_string(&p)
                    .map_err(|e| RpcError::app("internal", e.to_string()))?;
                (p, Some(key))
            }
            None => (canonical(raw), None),
        };
        if text.is_none() && params.len() > MAX_CALL {
            return Err(RpcError::refused("text_too_long"));
        }
        let a = Ask {
            agent: &v.id,
            method,
            capability: need(method).name(),
            conversation: text.map(|t| &t.conversation[..]),
            peer: text.and_then(|t| t.peer.as_ref()),
            params: &params,
            key: key.as_deref(),
        };
        let kept = self.core(|c| {
            self.end_approvals(c, now)?;
            approvals::ask(c.for_agents()?, now, &a, told(REQUIRED))
        })?;
        self.events.notify.notify_waiters();
        waiting(&kept, false)
    }

    /// Ends what waited too long, and what waits in vain: the token has ended,
    /// or its right for this. The caller holds the core's lock.
    pub fn end_approvals(&self, core: &Core, now: u64) -> Result<(), CoreError> {
        let conn = core.for_agents()?;
        let live = approvals::live(conn)?;
        if live.is_empty() {
            return Ok(());
        }
        if !self.agents.is_loaded() {
            self.agents.load(core)?;
        }
        let mut told_any = false;
        for a in live.iter().filter(|a| a.state != State::Running) {
            let reason = if a.expires_at <= now / 1000 {
                "too_late"
            } else if let Some(r) = self.in_vain(a, now) {
                r
            } else {
                continue;
            };
            let why = json!({ "reason": reason }).to_string();
            told_any |= approvals::settle(
                conn,
                now,
                a.id,
                State::Expired,
                Some(&why),
                None,
                told(RESOLVED),
            )?;
        }
        if told_any {
            self.events.notify.notify_waiters();
        }
        Ok(())
    }

    /// Why nothing can come of a call any more, whatever is decided.
    fn in_vain(&self, a: &Approval, now: u64) -> Option<&'static str> {
        let v = match self.agents.view(&a.agent, now / 1000) {
            Ok(v) => v,
            Err(Gone::Ended) => return Some("token_ended"),
            Err(Gone::Locked) => return None,
        };
        let reaches = match &a.conversation {
            Some(g) => v.send.covers(g),
            None => v.may(need(&a.method)),
        };
        (!reaches).then_some("right_ended")
    }

    /// Now and then: ends what has to end, and forgets what is long over.
    pub fn tidy_approvals(&self, now: u64) {
        let r = self.core(|c| {
            self.end_approvals(c, now)?;
            approvals::forget_old(c.for_agents()?, now)
        });
        if let Err(e) = r {
            tracing::error!(error = %e, "approvals that are over stay");
        }
    }

    // ---- running ----

    /// Runs a call that has its yes, and settles it. `None`: nobody can say
    /// yet what became of it; the next start of the node finds out.
    fn carry_out(
        &self,
        n: &mut Node,
        now: u64,
        a: &Approval,
    ) -> Result<Option<Approval>, RpcError> {
        let r = self.run_approved(n, now, a);
        let (state, outcome) = match r {
            Ok(v) => (State::Done, came_of(&a.method, &v)),
            Err(e) if e.app_code() == Some("permission_denied") => {
                (State::Expired, json!({ "reason": "right_ended" }))
            }
            Err(e) if e.app_code() == Some("unauthorized") => {
                (State::Expired, json!({ "reason": "token_ended" }))
            }
            Err(e) if !may_be_done(&e) => (State::Failed, error_of(&e)),
            Err(e) if a.method == "send_message" => {
                if self.is_written_down(now, a)? {
                    tracing::warn!(error = %e, "a text with its yes: the next start finds out");
                    return Ok(None);
                }
                (State::Failed, error_of(&e))
            }
            Err(e) => (State::Unsure, error_of(&e)),
        };
        self.end(now, a.id, state, &outcome, None).map(Some)
    }

    /// Whether the key of a text is spent: the node may have it.
    fn is_written_down(&self, now: u64, a: &Approval) -> Result<bool, RpcError> {
        let Some(key) = &a.key else {
            return Ok(false);
        };
        self.core(|c| {
            texts::key_use(c.for_agents()?, now / 1000, Some(&a.agent), key).map(|k| k.is_some())
        })
    }

    fn run_approved(&self, n: &mut Node, now: u64, a: &Approval) -> Result<Value, RpcError> {
        let v = self.view(&a.agent, now)?;
        let needs = need(&a.method);
        if !v.may(needs) {
            return Err(RpcError::permission_denied(needs.name()));
        }
        let raw = params_of(a)?;
        self.with_a_yes(n, now, &v, &a.method, &raw, a.id)
    }

    /// Settles a call; the event is written with it.
    fn end(
        &self,
        now: u64,
        id: i64,
        state: State,
        outcome: &Value,
        by: Option<&AgentId>,
    ) -> Result<Approval, RpcError> {
        let by = approvals::decider(by);
        let outcome = outcome.to_string();
        let a = self.core(|c| {
            let conn = c.for_agents()?;
            approvals::settle(
                conn,
                now,
                id,
                state,
                Some(&outcome),
                Some(&by),
                told(RESOLVED),
            )?;
            approvals::get(conn, id)
        })?;
        self.events.notify.notify_waiters();
        a.ok_or_else(|| not_found("approval"))
    }

    /// The node is there: what the last run was cut off in is brought to its
    /// end.
    pub fn finish_approvals(&self, n: &mut Node, now: u64) {
        let r = self.core(|c| {
            if !self.agents.is_loaded() {
                self.agents.load(c)?;
            }
            approvals::cut_off(c.for_agents()?)
        });
        let cut_off = match r {
            Ok(l) => l,
            Err(e) => {
                tracing::error!(error = %e, "approvals cannot be read");
                return;
            }
        };
        for a in cut_off {
            if let Err(e) = self.finish(n, now, &a) {
                tracing::error!(error = %e, approval = a.id, "it stays open what became of it");
            }
        }
    }

    fn finish(&self, n: &mut Node, now: u64, a: &Approval) -> Result<(), RpcError> {
        if a.method != "send_message" {
            let why = json!({ "reason": "interrupted" });
            self.end(now, a.id, State::Unsure, &why, None)?;
            return Ok(());
        }
        // The node may have it, and then it goes, whatever has become of the
        // right since.
        let key = a.key.as_deref().unwrap_or_default();
        let sent =
            self.core(|c| texts::key_use(c.for_agents()?, now / 1000, Some(&a.agent), key))?;
        if let Some(k) = sent
            && is_there(n, &k.conversation, &k.message).map_err(node_err)?
        {
            let id = json!({ "app_event_id": hex::encode(k.message) });
            self.end(now, a.id, State::Done, &id, None)?;
            return Ok(());
        }
        self.carry_out(n, now, a).map(drop)
    }

    // ---- the methods ----

    /// `approvals.*` for the owner (`by`: none) or an agent; `None`: another
    /// method.
    pub fn approval_job(
        &self,
        by: Option<&View>,
        method: &str,
        raw: Option<&RawValue>,
    ) -> Option<Result<Job, RpcError>> {
        let gate = self.clone();
        let who = Who::from(by);
        Some(match method {
            "approvals.list" => parse_params::<ApprovalsParams>(raw).map(|p| -> Job {
                Box::new(move |n, now| gate.waiting_list(n, now, &who, p.settled))
            }),
            "approvals.state" => parse_id(raw)
                .map(|w| -> Job { Box::new(move |n, now| gate.state_of(n, now, &who, &w)) }),
            "approvals.withdraw" => parse_id(raw)
                .map(|w| -> Job { Box::new(move |_, now| gate.take_back(now, &who, &w)) }),
            "approvals.resolve" => {
                parse_params::<ResolveParams>(raw).and_then(|p| {
                    let w = Waiting::parse(&p.id)?;
                    Ok(Box::new(move |n: &mut Node, now: u64| {
                        gate.resolve(n, now, &who, &w, p.approve)
                    }) as Job)
                })
            }
            _ => return None,
        })
    }

    /// The call `no`, if `who` may know of it.
    fn call_for(&self, now: u64, who: &Who, no: i64) -> Result<Approval, RpcError> {
        self.approval(now, |c| approvals::get(c.for_agents()?, no))?
            .filter(|a| who.sees(a))
            .ok_or_else(|| not_found("approval"))
    }

    fn resolve(
        &self,
        n: &mut Node,
        now: u64,
        who: &Who,
        w: &Waiting,
        yes: bool,
    ) -> Result<Value, RpcError> {
        let no = match w {
            Waiting::Request(id, k) => {
                let method = if yes {
                    "requests.accept"
                } else {
                    "requests.reject"
                };
                let p = json!({ "id": hex::encode(id), "npub": npub_str(k) });
                let v = run_job(n, now, method, &p)?;
                return Ok(json!({ "approval": w.name(), "state": v["state"] }));
            }
            Waiting::Offer(k) => {
                let method = if yes {
                    "offers.accept"
                } else {
                    "offers.refuse"
                };
                let v = run_job(n, now, method, &json!({ "npub": npub_str(k) }))?;
                return Ok(json!({ "approval": w.name(), "state": v["state"] }));
            }
            Waiting::Call(no) => *no,
        };
        let a = self.call_for(now, who, no)?;
        let by = who.agent.as_ref();
        if by == Some(&a.agent) {
            return Err(RpcError::refused("own_request"));
        }
        let over = || RpcError::refused("not_waiting");
        if a.state != State::Open {
            return Err(over());
        }
        if !yes {
            return self
                .end(now, no, State::Rejected, &json!({}), by)
                .map(|a| decided(&a));
        }
        if a.method == EXPORT {
            let given =
                self.core(|c| approvals::allow(c.for_agents()?, now, no, by, told(RESOLVED)))?;
            self.events.notify.notify_waiters();
            return if given {
                self.call_for(now, who, no).map(|a| decided(&a))
            } else {
                Err(over())
            };
        }
        if !self.core(|c| approvals::begin(c.for_agents()?, now, no, by))? {
            return Err(over());
        }
        match self.carry_out(n, now, &a)? {
            Some(a) => Ok(decided(&a)),
            None => self.call_for(now, who, no).map(|a| decided(&a)),
        }
    }

    fn take_back(&self, now: u64, who: &Who, w: &Waiting) -> Result<Value, RpcError> {
        let a = match w {
            Waiting::Call(no) => self.call_for(now, who, *no)?,
            _ => return Err(not_found("approval")),
        };
        if who.agent != Some(a.agent) {
            return Err(not_found("approval"));
        }
        if !matches!(a.state, State::Open | State::Allowed) {
            return Err(RpcError::refused("not_waiting"));
        }
        self.end(now, a.id, State::Withdrawn, &json!({}), who.agent.as_ref())
            .map(|a| decided(&a))
    }

    /// The `nsec`, for the agent that has the yes to it: once.
    pub fn export_job(&self, a: Approval) -> Job {
        let gate = self.clone();
        Box::new(move |_, now| {
            // First it is spent, then handed out: a yes is good for one.
            gate.end(now, a.id, State::Done, &json!({}), None)?;
            let nsec = gate.core(|c| c.export_identity_for_agent())?;
            Ok(json!({ "nsec": nsec.expose() }))
        })
    }

    /// The yes this agent has to an export.
    pub fn export_allowed(
        &self,
        now: u64,
        v: &View,
        raw: Option<&RawValue>,
    ) -> Result<Option<Approval>, RpcError> {
        let p: ExportIdentityParams = parse_params(raw)?;
        if !p.confirm {
            return Err(RpcError::app(
                "confirmation_required",
                "this gives the identity itself away; confirm it",
            ));
        }
        self.approval(now, |c| {
            approvals::allowed(c.for_agents()?, now, &v.id, EXPORT)
        })
    }

    // ---- showing ----

    fn waiting_list(
        &self,
        n: &Node,
        now: u64,
        who: &Who,
        settled: bool,
    ) -> Result<Value, RpcError> {
        let mut rows = Vec::new();
        if who.decides {
            rows.extend(self.theirs(n)?);
        }
        let calls = self.core(|c| {
            self.end_approvals(c, now)?;
            let of = who.agent.as_ref().filter(|_| !who.decides);
            let settled = if settled { SETTLED_SHOWN } else { 0 };
            approvals::list(c.for_agents()?, of, settled)
        })?;
        for a in calls.iter().filter(|a| who.sees(a)) {
            let mut row = self.call_json(n, a, now)?;
            shorten(&mut row);
            rows.push(row);
        }
        rows.sort_by_key(|r| r["created_at"].as_u64());
        Ok(Value::Array(rows))
    }

    fn state_of(&self, n: &Node, now: u64, who: &Who, w: &Waiting) -> Result<Value, RpcError> {
        if let Waiting::Call(no) = w {
            let a = self.call_for(now, who, *no)?;
            return self.call_json(n, &a, now);
        }
        let name = w.name();
        let theirs = if who.decides { self.theirs(n)? } else { vec![] };
        theirs
            .into_iter()
            .find(|r| r["id"] == name.as_str())
            .ok_or_else(|| not_found("approval"))
    }

    /// What others ask of the profile, as the node has it.
    fn theirs(&self, n: &Node) -> Result<Vec<Value>, RpcError> {
        let mut rows = Vec::new();
        for r in n.enrollment_requests().map_err(node_err)? {
            rows.push(json!({
                "id": request_name(&r.id, &r.npub),
                "kind": "request",
                "state": "open",
                "npub": npub_str(&r.npub),
                "name": untrusted(&r.name),
                "note": untrusted(&r.note),
                "link": r.link,
                "by_npub": r.by_npub,
                "again": r.again,
                "created_at": r.received_at,
                "expires_at": r.expires_at,
            }));
        }
        for (k, g) in n.pending_offers().map_err(node_err)? {
            rows.push(json!({
                "id": Waiting::Offer(k).name(),
                "kind": "offer",
                "state": "open",
                "npub": npub_str(&k),
                "group": hex::encode(g),
            }));
        }
        Ok(rows)
    }

    /// A call as it is shown to who may decide about it, or who made it.
    fn call_json(&self, n: &Node, a: &Approval, now: u64) -> Result<Value, RpcError> {
        let mut o = json!({
            "id": name_of(a),
            "kind": "call",
            "state": a.state.as_str(),
            "agent": hex::encode(a.agent),
            "agent_name": self.agents.name_of(&a.agent),
            "method": a.method,
            "created_at": a.created_at,
            "expires_at": a.expires_at,
            "settled_at": a.settled_at,
            "decided_by": a.decided_by,
        });
        if let Some(g) = &a.conversation {
            o["group"] = json!(hex::encode(g));
            o["npub"] = json!(a.peer.as_ref().map(npub_str));
        }
        if a.params.is_some() {
            o["call"] = shown_call(n, a, now)?;
        }
        put_all(&mut o, a.outcome.as_deref());
        Ok(o)
    }
}

/// Who asks for `approvals.*`.
struct Who {
    /// `None`: the owner.
    agent: Option<AgentId>,
    /// Whether it decides about others.
    decides: bool,
}

impl Who {
    fn from(by: Option<&View>) -> Who {
        Who {
            agent: by.map(|v| v.id),
            decides: by.is_none_or(|v| v.has(Capability::ApprovalsResolve)),
        }
    }

    /// Its own, and those it decides about.
    fn sees(&self, a: &Approval) -> bool {
        match &self.agent {
            None => true,
            Some(id) => *id == a.agent || (self.decides && !is_the_owners(&a.method)),
        }
    }
}

fn parse_id(raw: Option<&RawValue>) -> Result<Waiting, RpcError> {
    Waiting::parse(&parse_params::<ApprovalParams>(raw)?.id)
}

/// Whether the error leaves open what was done: it speaks of inimd and not of
/// the call.
fn may_be_done(e: &RpcError) -> bool {
    matches!(
        e.app_code(),
        Some("node_failed" | "internal" | "storage" | "io" | "engine")
    )
}

fn run_job(n: &mut Node, now: u64, method: &str, p: &Value) -> Result<Value, RpcError> {
    let raw = RawValue::from_string(p.to_string())
        .map_err(|e| RpcError::app("internal", e.to_string()))?;
    let job = node_job(method, Some(&raw)).ok_or_else(|| RpcError::method_not_found(method))??;
    job(n, now)
}

/// The answer to who decided.
fn decided(a: &Approval) -> Value {
    let mut o = json!({ "approval": name_of(a), "state": a.state.as_str() });
    if a.state == State::Allowed {
        o["expires_at"] = json!(a.expires_at);
    }
    put_all(&mut o, a.outcome.as_deref());
    o
}

/// Cuts what the call of a row says to [`SHOWN`] characters a field, and marks
/// it then.
fn shorten(row: &mut Value) {
    let Some(o) = row.get_mut("call").and_then(Value::as_object_mut) else {
        return;
    };
    let mut cut = false;
    for v in o.values_mut() {
        if let Value::String(s) = v
            && let Some((end, _)) = s.char_indices().nth(SHOWN)
        {
            s.truncate(end);
            cut = true;
        }
    }
    if cut {
        o.insert("cut".into(), json!(true));
    }
}

/// What the call says, for who decides. An agent wrote it, perhaps at the
/// bidding of a text it had read.
fn shown_call(n: &Node, a: &Approval, now: u64) -> Result<Value, RpcError> {
    let raw = params_of(a)?;
    let mut o = match a.method.as_str() {
        "send_message" => {
            let p: SendParams = parse_params(Some(&raw))?;
            json!({ "text": p.text, "reply_to": p.reply_to })
        }
        // whom it is for; the link itself is a secret of the two
        "invite.accept" => {
            let p: InviteAcceptParams = parse_params(Some(&raw))?;
            let i = n.preview_invitation(&p.uri, now).ok();
            json!({
                "inviter": i.as_ref().map(|i| npub_str(&i.npub)),
                "link": i.as_ref().map(|i| i.link),
                "name": p.name,
                "note": p.note,
            })
        }
        _ => {
            serde_json::from_str(raw.get()).map_err(|e| RpcError::app("internal", e.to_string()))?
        }
    };
    if let Some(o) = o.as_object_mut() {
        if a.method != "invite.accept" {
            // null is as good as nothing, and 1.0 as 1
            o.retain(|_, v| !v.is_null());
            for v in o.values_mut() {
                if v.as_u64().is_none()
                    && let Some(n) = v.as_f64()
                {
                    *v = json!(n as u64);
                }
            }
        }
        // An agent may say no more than that it does not want it (`Gate`), and
        // that says nothing to who decides. `Call` has no such field.
        o.remove("again");
        o.insert("untrusted".into(), json!(true));
    }
    Ok(o)
}

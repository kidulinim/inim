//! Agents at the daemon (ADR-015, Phase 6 patch P6.1): who holds which right
//! now, their connections, their limits, the steps of their calls, and the
//! owner's commands `agents.*`.
//!
//! The rights in memory are a copy of the database, made under the core's
//! lock at the first call after an unlock and after every change, and dropped
//! before the core locks. inimd is the only writer, so the copy is never old.
//!
//! What a call of a node method may touch is checked on the node's thread
//! ([`crate::agent_gate`]).
//!
//! Locks: the core's before [`Agents`]' own; [`Agents`] takes none while it
//! holds its own.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use inim_core::agents::{self, Agent, AgentId, Made, NewAgent, NewRight, Right, Scope, TokenCheck};
use inim_core::approvals::Tells;
use inim_core::audit::{self, Outcome};
use inim_core::core::now_unix;
use inim_core::origins::{self, Own, UnderWay};
use inim_core::{Core, CoreError};
use inim_ipc::agents::{
    AgentCreateParams, AgentGrantParams, AgentPolicyParams, AgentRenewParams, AgentRevokeParams,
    CAPABILITIES_LATER, Capability, Form, GiveCapability, Need, need,
};
use inim_ipc::{NoParams, RpcError, TransitSetParams, WaitEventsParams, parse_params};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

use crate::agent_gate::{self, Gate, TRANSIT};
use crate::events;
use crate::lists;
use crate::node_host::now_ms;
use crate::server::{Daemon, core_err, ensure_node, node_call, with_core, with_core_t};

/// Connections of all agents together, apart from the owner's.
pub const MAX_CONNECTIONS: usize = 32;
/// Connections of one agent.
pub const MAX_CONNECTIONS_EACH: usize = 8;
/// What a locked profile answers an agent: come back then (s).
pub const LOCKED_RETRY_S: u64 = 5;
/// People a token may approach in an hour: invitations used and searches
/// begun, together. Each shows the profile's npub to somebody.
pub const APPROACHES_PER_HOUR: usize = 10;
/// Of the node's eight open invitations and 32 searches, what all agents
/// together may hold; the rest stays with the owner.
pub const AGENT_INVITES: usize = 6;
pub const AGENT_SEARCHES: usize = 24;
/// Equal refusals within this time are one row of the audit log.
const REFUSALS_JOINED: Duration = Duration::from_secs(60);

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3600);

// ---- limits --------------------------------------------------------------------

/// So much at once, and so much a second after that.
#[derive(Debug, Clone, Copy)]
struct Rate {
    at_once: f64,
    per_s: f64,
}

/// Calls: 600 a minute, 100 at once.
const CALLS: Rate = Rate {
    at_once: 100.0,
    per_s: 10.0,
};
/// Seconds on the node's thread: 15 a minute, 5 at once.
const NODE_TIME: Rate = Rate {
    at_once: 5.0,
    per_s: 0.25,
};

/// Bytes of texts: four of the longest at once, and as an agent may send more
/// texts, more of them: 2 KiB for each it may send a minute, 57 MiB a day with
/// the 20 it has if nobody says otherwise.
fn text_bytes(sends_per_min: u32) -> Rate {
    Rate {
        at_once: 1024.0 * 1024.0,
        per_s: f64::from(sends_per_min) * 2048.0 / 60.0,
    }
}

#[derive(Debug)]
struct Bucket {
    level: f64,
    at: Duration,
}

impl Bucket {
    fn full(r: Rate, at: Duration) -> Bucket {
        Bucket {
            level: r.at_once,
            at,
        }
    }

    fn fill(&mut self, r: Rate, now: Duration) {
        let dt = now.saturating_sub(self.at).as_secs_f64();
        self.level = (self.level + dt * r.per_s).min(r.at_once);
        self.at = now;
    }

    /// Whether there is `n`; else the seconds until there is.
    fn has(&mut self, r: Rate, n: f64, now: Duration) -> Result<(), u64> {
        self.fill(r, now);
        if self.level >= n {
            return Ok(());
        }
        Err((((n - self.level) / r.per_s).ceil() as u64).max(1))
    }

    fn take(&mut self, n: f64) {
        self.level -= n;
    }
}

/// No more than `limit` within any `window`.
#[derive(Debug, Default)]
struct Window(VecDeque<Duration>);

impl Window {
    fn take(&mut self, limit: usize, window: Duration, now: Duration) -> Result<(), u64> {
        while self.0.front().is_some_and(|t| *t + window <= now) {
            self.0.pop_front();
        }
        if self.0.len() < limit {
            self.0.push_back(now);
            return Ok(());
        }
        let free = self.0.front().map_or(window, |t| *t + window);
        Err(free.saturating_sub(now).as_secs().max(1))
    }
}

/// What one agent has used up; outlasts a lock.
#[derive(Debug)]
struct Meter {
    calls: Bucket,
    node: Bucket,
    sends: Window,
    text_bytes: Bucket,
    withdrawals: Window,
    approaches: Window,
}

pub fn too_much(what: &str, retry_after_s: u64) -> RpcError {
    RpcError::retry_after("rate_limited", what, retry_after_s)
}

// ---- rights --------------------------------------------------------------------

/// Why an agent has no rights at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gone {
    /// The profile is locked: its rights lie in the database.
    Locked,
    /// The token was revoked or has ended.
    Ended,
}

impl Gone {
    pub fn error(self) -> RpcError {
        match self {
            Gone::Locked => locked(),
            Gone::Ended => RpcError::unauthorized(),
        }
    }
}

pub fn locked() -> RpcError {
    RpcError::retry_after("locked", "the profile is locked", LOCKED_RETRY_S)
}

/// What came of one agent (the scope *own*, [`inim_core::origins`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct CameOf {
    /// The conversations, and with whom each is.
    groups: HashMap<Vec<u8>, [u8; 32]>,
    /// The enrollments that made them: the invitation's id and the contact.
    enrollments: HashSet<([u8; 16], [u8; 32])>,
}

/// The conversations a capability holds for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reach {
    pub all: bool,
    pub groups: HashSet<Vec<u8>>,
    own: Option<Arc<CameOf>>,
}

impl Reach {
    pub fn covers(&self, group: &[u8]) -> bool {
        self.all
            || self.groups.contains(group)
            || self
                .own
                .as_ref()
                .is_some_and(|o| o.groups.contains_key(group))
    }

    /// Reaches as far as `s` as well; `own`: what came of the agent. False:
    /// `s` names no conversation.
    fn add(&mut self, s: &Scope, own: &Arc<CameOf>) -> bool {
        match s {
            Scope::All => self.all = true,
            Scope::Own => self.own = Some(own.clone()),
            Scope::Conversation(g) => {
                self.groups.insert(g.clone());
            }
            Scope::None => return false,
        }
        true
    }
}

/// What an agent may do at one moment, in either form of a right.
#[derive(Debug, Clone)]
pub struct View {
    pub id: AgentId,
    caps: HashSet<Capability>,
    pub read: Reach,
    pub send: Reach,
    /// What it may without a yes: the capabilities, and where it may write.
    outright: HashSet<Capability>,
    send_outright: Reach,
    came_of: Arc<CameOf>,
    /// When the token ends (unix s).
    pub ends: u64,
    sends_per_min: u32,
    /// As the agent itself is shown it.
    pub json: Value,
}

impl View {
    pub fn has(&self, c: Capability) -> bool {
        self.caps.contains(&c)
    }

    /// Whether a change that needs `n` waits for a yes. Of texts:
    /// [`Self::text_waits`].
    pub fn waits(&self, n: Need) -> bool {
        match n {
            Need::Of(list) => !list.iter().any(|c| self.outright.contains(c)),
            _ => false,
        }
    }

    /// Whether a text into `group` waits for a yes.
    pub fn text_waits(&self, group: &[u8]) -> bool {
        !self.send_outright.covers(group)
    }

    /// Whether the conversation the enrollment `id` made with `npub` came of
    /// the agent.
    pub fn brought(&self, id: [u8; 16], npub: [u8; 32]) -> bool {
        self.came_of.enrollments.contains(&(id, npub))
    }

    /// Whether the agent may call a method that needs `n`; the scope is
    /// another matter.
    pub fn may(&self, n: Need) -> bool {
        match n {
            Need::Owner => false,
            Need::Any => true,
            Need::Of(list) => list.iter().any(|c| self.has(*c)),
        }
    }
}

fn scope_json(s: &Scope) -> Value {
    match s {
        Scope::None => Value::Null,
        Scope::All => json!("all"),
        Scope::Own => json!("own"),
        Scope::Conversation(g) => json!(hex::encode(g)),
    }
}

fn right_json(r: &Right) -> Value {
    json!({
        "id": r.id,
        "capability": r.capability,
        "conversation": scope_json(&r.scope),
        "npub": r.npub.as_ref().map(crate::node_api::npub_str),
        "ask": r.ask,
        "expires_at": r.expires_at,
    })
}

/// An agent as it is shown itself: the rights that hold.
fn agent_json(a: &Agent, now: u64) -> Value {
    json!({
        "id": hex::encode(a.id),
        "name": a.name,
        "expires_at": a.expires_at,
        "sends_per_min": a.sends_per_min,
        "rights": a.rights.iter().filter(|r| r.holds(now)).map(right_json).collect::<Vec<_>>(),
    })
}

fn view_of(a: &Agent, now: u64, own: &Arc<CameOf>) -> View {
    let mut v = View {
        id: a.id,
        caps: HashSet::new(),
        read: Reach::default(),
        send: Reach::default(),
        outright: HashSet::new(),
        send_outright: Reach::default(),
        came_of: own.clone(),
        ends: a.expires_at,
        sends_per_min: a.sends_per_min,
        json: agent_json(a, now),
    };
    for r in a.rights.iter().filter(|r| r.holds(now)) {
        // a capability of a later version gives nothing here, nor does one in
        // a form it is not given in
        let Some(c) = Capability::parse(&r.capability).filter(|c| fits(*c, r.ask)) else {
            continue;
        };
        match (c, &r.scope) {
            (Capability::Read, s) if v.read.add(s, own) => {}
            (Capability::Send, s) if v.send.add(s, own) => {
                if !r.ask {
                    v.send_outright.add(s, own);
                }
            }
            (c, Scope::None) if !c.is_scoped() => {}
            // a scope where none belongs, or none where one does: no right
            _ => continue,
        }
        v.caps.insert(c);
        if !r.ask {
            v.outright.insert(c);
        }
    }
    v
}

/// Whether `c` is given in this form.
fn fits(c: Capability, ask: bool) -> bool {
    match c.form() {
        Form::Either => true,
        Form::Ask => ask,
        Form::Outright => !ask,
    }
}

// ---- state -----------------------------------------------------------------------

#[derive(Debug, Default)]
struct Live {
    agents: HashMap<AgentId, Agent>,
    made: HashMap<(Made, Vec<u8>), AgentId>,
    came_of: HashMap<AgentId, Arc<CameOf>>,
    /// Whether agents may make invitations that accept whoever uses them.
    auto_accept: bool,
}

/// What [`Agents::settle`] has found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct New {
    /// A conversation that is an agent's own.
    pub own: bool,
    /// One that is not, and an agent was told so.
    pub told: bool,
}

/// The event for an agent: whom it asked for, or who came by its invitation,
/// is a contact now, and what it began is over; the conversation is not its
/// own.
pub const MET: &str = "enrollment.met";

fn not_its_own(a: &UnderWay) -> Tells {
    let e = json!({
        "agent": hex::encode(a.agent),
        "invitation_id": hex::encode(a.id),
        "npub": crate::node_api::npub_str(&a.npub),
    });
    (MET, e.to_string())
}

impl Live {
    fn add(&mut self, o: Own) {
        let c = Arc::make_mut(self.came_of.entry(o.agent).or_default());
        if let Some(id) = o.invite_id {
            c.enrollments.insert((id, o.npub));
        }
        c.groups.insert(o.group, o.npub);
    }
}

#[derive(Debug)]
struct Conns {
    n: usize,
    end: watch::Sender<bool>,
}

/// What a refusal is written down with.
#[derive(Debug, Clone, Copy)]
pub enum Why<'a> {
    /// The capability that was lacking, or `owner`.
    Needs(&'a str),
    Reason(&'a str),
}

/// Equal refusals: the row that counts them.
#[derive(Debug)]
struct Refusals {
    row: i64,
    since: Duration,
    times: u32,
}

#[derive(Debug, Default)]
struct Inner {
    /// `None` while the profile is locked (or nobody has asked yet).
    live: Option<Live>,
    conns: HashMap<AgentId, Conns>,
    meters: HashMap<AgentId, Meter>,
    refusals: HashMap<(AgentId, String, String), Refusals>,
    /// When the log last said what somebody did at the agents' socket.
    logged: Option<Duration>,
}

/// The agent socket as `info` shows it to the owner.
#[derive(Debug, Clone)]
pub struct SocketInfo {
    pub path: PathBuf,
    pub group: Option<u32>,
}

#[derive(Debug)]
pub struct Agents {
    inner: Mutex<Inner>,
    /// Slots for connections of agents.
    pub slots: Arc<Semaphore>,
    pub socket: Option<SocketInfo>,
    start: Instant,
    /// Time that passed for the limits alone.
    #[cfg(test)]
    pub ahead: Mutex<Duration>,
}

/// A connection of an agent; ends its count when dropped.
#[derive(Debug)]
pub struct AgentConn {
    pub id: AgentId,
    agents: Arc<Agents>,
    /// Turns true when the token is revoked.
    pub end: watch::Receiver<bool>,
    _slot: OwnedSemaphorePermit,
}

impl Drop for AgentConn {
    fn drop(&mut self) {
        let mut g = self.agents.inner();
        if let Some(c) = g.conns.get_mut(&self.id) {
            c.n = c.n.saturating_sub(1);
            if c.n == 0 {
                g.conns.remove(&self.id);
            }
        }
    }
}

impl Agents {
    pub fn new(socket: Option<SocketInfo>) -> Agents {
        Agents {
            inner: Mutex::new(Inner::default()),
            slots: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
            socket,
            start: Instant::now(),
            #[cfg(test)]
            ahead: Mutex::default(),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        // nothing here panics halfway through a change
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The clock of the limits.
    pub fn clock(&self) -> Duration {
        let t = self.start.elapsed();
        #[cfg(test)]
        let t = t + *self.ahead.lock().expect("clock");
        t
    }

    /// Whether the log may say what somebody does at the agents' socket: once
    /// a minute, for whoever may connect there must not fill the disk.
    pub fn may_be_logged(&self) -> bool {
        let now = self.clock();
        let mut g = self.inner();
        let may = g.logged.is_none_or(|t| now.saturating_sub(t) >= MINUTE);
        if may {
            g.logged = Some(now);
        }
        may
    }

    /// Reads the rights anew; the caller holds the core's lock. Whose the
    /// newest conversations are [`Self::settle`] finds out.
    pub fn load(&self, core: &Core) -> Result<(), CoreError> {
        let conn = core.for_agents()?;
        let agents = agents::load(conn, false)?;
        let made = agents::all_made(conn)?;
        let mut live = Live {
            agents: agents.into_iter().map(|a| (a.id, a)).collect(),
            made: made.into_iter().map(|(k, o, a)| ((k, o), a)).collect(),
            came_of: HashMap::new(),
            auto_accept: agents::auto_accept(conn)?,
        };
        for o in origins::all(conn)? {
            live.add(o);
        }
        let mut g = self.inner();
        g.live = Some(live);
        let known: HashSet<AgentId> = g
            .live
            .iter()
            .flat_map(|l| l.agents.keys().copied())
            .collect();
        g.meters.retain(|id, _| known.contains(id));
        Ok(())
    }

    /// Finds out of whom the conversations came that are new. It has to be
    /// known before anything is decided or shown by it; the caller holds the
    /// core's lock, and wakes whoever waits for events if one was written.
    pub fn settle(&self, core: &Core) -> Result<New, CoreError> {
        let new = origins::settle(core.for_agents()?, now_ms(), not_its_own)?;
        let own = !new.own.is_empty();
        if let Some(l) = self.inner().live.as_mut() {
            new.own.into_iter().for_each(|o| l.add(o));
        }
        Ok(New {
            own,
            told: new.told,
        })
    }

    /// The conversations that came of `id`, and with whom each is.
    fn came_of(&self, id: &AgentId) -> Vec<Value> {
        let g = self.inner();
        let own = g.live.as_ref().and_then(|l| l.came_of.get(id));
        let all: BTreeMap<_, _> = own.iter().flat_map(|o| &o.groups).collect();
        all.into_iter()
            .map(|(g, k)| json!({ "group": hex::encode(g), "npub": crate::node_api::npub_str(k) }))
            .collect()
    }

    /// Whether agents may make invitations that accept whoever uses them.
    pub fn auto_accept(&self) -> bool {
        self.inner().live.as_ref().is_some_and(|l| l.auto_accept)
    }

    /// Forgets the rights; the caller holds the core's lock and locks it.
    pub fn clear(&self) {
        self.inner().live = None;
    }

    pub fn is_loaded(&self) -> bool {
        self.inner().live.is_some()
    }

    /// What `id` may do at `now` (unix s).
    pub fn view(&self, id: &AgentId, now: u64) -> Result<View, Gone> {
        let g = self.inner();
        let live = g.live.as_ref().ok_or(Gone::Locked)?;
        match live.agents.get(id) {
            Some(a) if a.holds(now) => {
                let own = live.came_of.get(id).cloned().unwrap_or_default();
                Ok(view_of(a, now, &own))
            }
            _ => Err(Gone::Ended),
        }
    }

    /// The name of an agent whose token was not revoked.
    pub fn name_of(&self, id: &AgentId) -> Option<String> {
        let g = self.inner();
        let agents = g.live.as_ref().map(|l| &l.agents)?;
        agents.get(id).map(|a| a.name.clone())
    }

    /// Whether `id` made `object`.
    pub fn made_by(&self, id: &AgentId, kind: Made, object: &[u8]) -> bool {
        self.inner()
            .live
            .as_ref()
            .and_then(|l| l.made.get(&(kind, object.to_vec())))
            == Some(id)
    }

    /// Whether it was an agent that made `object`, and not the owner.
    pub fn made_by_an_agent(&self, kind: Made, object: &[u8]) -> bool {
        let g = self.inner();
        let made = g.live.as_ref().map(|l| &l.made);
        made.is_some_and(|m| m.contains_key(&(kind, object.to_vec())))
    }

    /// `id` made `object`: written down, then known here. The caller holds
    /// the core's lock.
    pub fn note_made(
        &self,
        core: &Core,
        now: u64,
        id: &AgentId,
        kind: Made,
        object: &[u8],
    ) -> Result<(), CoreError> {
        agents::made(core.for_agents()?, now, id, kind, object)?;
        if let Some(l) = self.inner().live.as_mut() {
            l.made.insert((kind, object.to_vec()), *id);
        }
        Ok(())
    }

    /// The owner made `object` anew. The caller holds the core's lock.
    pub fn forget_made(&self, core: &Core, kind: Made, object: &[u8]) -> Result<(), CoreError> {
        agents::forget_made(core.for_agents()?, kind, object)?;
        if let Some(l) = self.inner().live.as_mut() {
            l.made.remove(&(kind, object.to_vec()));
        }
        Ok(())
    }

    // ---- limits ----

    fn meter<R>(
        &self,
        id: &AgentId,
        now: Duration,
        f: impl FnOnce(&mut Meter) -> Result<R, u64>,
    ) -> Result<R, u64> {
        let mut g = self.inner();
        f(g.meters.entry(*id).or_insert_with(|| Meter {
            calls: Bucket::full(CALLS, now),
            node: Bucket::full(NODE_TIME, now),
            sends: Window::default(),
            // as full whatever the agent may send
            text_bytes: Bucket::full(text_bytes(0), now),
            withdrawals: Window::default(),
            approaches: Window::default(),
        }))
    }

    /// One more call.
    pub fn take_call(&self, id: &AgentId, now: Duration) -> Result<(), RpcError> {
        self.meter(id, now, |m| {
            m.calls.has(CALLS, 1.0, now)?;
            m.calls.take(1.0);
            Ok(())
        })
        .map_err(|s| too_much("too many calls", s))
    }

    /// Whether the agent has time left, on the node's thread and with the log
    /// of events. What it used is counted afterwards ([`Self::used_node`]), so
    /// the last call may take longer than was left; the next then waits
    /// longer.
    pub fn has_node_time(&self, id: &AgentId, now: Duration) -> Result<(), RpcError> {
        self.meter(id, now, |m| m.node.has(NODE_TIME, 0.001, now))
            .map_err(|s| too_much("too much of the node's time", s))
    }

    pub fn used_node(&self, id: &AgentId, used: Duration, now: Duration) {
        let _ = self.meter(id, now, |m| {
            m.node.fill(NODE_TIME, now);
            m.node.take(used.as_secs_f64());
            Ok(())
        });
    }

    /// What is left (s), as it stood at the last call.
    #[cfg(test)]
    pub fn node_time_left(&self, id: &AgentId) -> f64 {
        self.inner().meters[id].node.level
    }

    /// One more text, over all conversations.
    pub fn take_text(&self, v: &View, bytes: usize, now: Duration) -> Result<(), RpcError> {
        let (rate, bytes) = (text_bytes(v.sends_per_min), bytes as f64);
        self.meter(&v.id, now, |m| m.text_bytes.has(rate, bytes, now))
            .map_err(|s| too_much("too much text", s))?;
        self.meter(&v.id, now, |m| {
            m.sends.take(v.sends_per_min as usize, MINUTE, now)?;
            m.text_bytes.take(bytes);
            Ok(())
        })
        .map_err(|s| too_much("too many texts", s))
    }

    /// One more text taken back: as many a minute as may be sent, counted
    /// apart. Whoever has just sent too much is not to wait for it.
    pub fn take_withdrawal(&self, v: &View, now: Duration) -> Result<(), RpcError> {
        self.meter(&v.id, now, |m| {
            m.withdrawals.take(v.sends_per_min as usize, MINUTE, now)
        })
        .map_err(|s| too_much("too many texts taken back", s))
    }

    /// One more person approached.
    pub fn take_approach(&self, id: &AgentId, now: Duration) -> Result<(), RpcError> {
        self.meter(id, now, |m| {
            m.approaches.take(APPROACHES_PER_HOUR, HOUR, now)
        })
        .map_err(|s| too_much("too many people approached", s))
    }

    // ---- audit ----

    /// A refusal in the audit log; equal ones within a minute are one row
    /// with their number. The caller holds the core's lock.
    pub fn note_refusal(
        &self,
        core: &Core,
        id: &AgentId,
        action: &str,
        why: Why,
    ) -> Result<(), CoreError> {
        let conn = core.for_agents()?;
        let clock = self.clock();
        let (name, word) = match why {
            Why::Needs(w) => ("needs", w),
            Why::Reason(w) => ("reason", w),
        };
        let detail = |times: u32| Some(json!({ name: word, "times": times }));
        let key = (*id, action.to_owned(), word.to_owned());
        let mut g = self.inner();
        g.refusals.retain(|_, r| clock < r.since + REFUSALS_JOINED);
        if let Some(r) = g.refusals.get_mut(&key) {
            r.times += 1;
            return audit::finish(conn, r.row, Outcome::Refused, detail(r.times));
        }
        let row = audit::record_agent(conn, now_unix(), id, action, Outcome::Refused, detail(1))?;
        g.refusals.insert(
            key,
            Refusals {
                row,
                since: clock,
                times: 1,
            },
        );
        Ok(())
    }

    // ---- connections ----

    /// A connection of `id` begins, or it has too many.
    pub fn connect(
        self: &Arc<Self>,
        id: AgentId,
        slot: OwnedSemaphorePermit,
    ) -> Result<AgentConn, RpcError> {
        let mut g = self.inner();
        let c = g.conns.entry(id).or_insert_with(|| Conns {
            n: 0,
            end: watch::channel(false).0,
        });
        if c.n >= MAX_CONNECTIONS_EACH {
            return Err(too_much("too many connections of this agent", 1));
        }
        c.n += 1;
        Ok(AgentConn {
            id,
            agents: self.clone(),
            end: c.end.subscribe(),
            _slot: slot,
        })
    }

    /// Ends every connection of `id`; how many there were.
    fn disconnect(&self, id: &AgentId) -> usize {
        self.inner().conns.get(id).map_or(0, |c| {
            c.end.send_replace(true);
            c.n
        })
    }

    fn connections(&self, id: &AgentId) -> usize {
        self.inner().conns.get(id).map_or(0, |c| c.n)
    }

    /// The `agents` section of the owner's `info`.
    pub fn info_json(&self) -> Value {
        let g = self.inner();
        json!({
            "socket": self.socket.as_ref().map(|s| &s.path),
            "group": self.socket.as_ref().and_then(|s| s.group),
            "tokens": g.live.as_ref().map(|l| l.agents.len()),
            "connections": g.conns.values().map(|c| c.n).sum::<usize>(),
        })
    }
}

// ---- hello -------------------------------------------------------------------------

/// Loads the rights if they are not there; `locked` while the profile is.
async fn loaded(d: &Arc<Daemon>) -> Result<(), RpcError> {
    if d.agents.is_loaded() {
        return Ok(());
    }
    let agents = d.agents.clone();
    with_core_t(d, move |c| agents.load(c)).await
}

/// What `id` may do now.
pub async fn view_now(d: &Arc<Daemon>, id: &AgentId) -> Result<View, RpcError> {
    loaded(d).await.map_err(for_an_agent)?;
    d.agents.view(id, now_unix()).map_err(Gone::error)
}

/// What an agent hears when it is not the call that is at fault: `locked` of
/// a profile that is not open; nothing of agents in one that was never
/// initialized; and of a node that failed not the detail, which may name
/// files.
pub fn for_an_agent(e: RpcError) -> RpcError {
    match e.app_code() {
        Some("locked") => locked(),
        Some("not_initialized") => RpcError::unauthorized(),
        Some("node_failed") => RpcError::app("node_failed", "the node failed; its owner sees why"),
        _ => e,
    }
}

/// `hello` with an agent's token: the session's answer and the connection.
pub async fn hello(
    d: &Arc<Daemon>,
    token: String,
    slot: Option<OwnedSemaphorePermit>,
) -> Result<(Value, AgentConn), RpcError> {
    let token = zeroize::Zeroizing::new(token);
    if !agents::is_token(&token) {
        return Err(RpcError::unauthorized());
    }
    let reg = d.agents.clone();
    let id = with_core_t(d, move |c| {
        match agents::check(c.for_agents()?, now_unix(), &token)? {
            TokenCheck::Good(id) => {
                if !reg.is_loaded() {
                    reg.load(c)?;
                }
                Ok(Some(id))
            }
            TokenCheck::Refused { id, reason } => {
                tracing::debug!(agent = %hex::encode(id), reason, "agent refused");
                if let Err(e) = reg.note_refusal(c, &id, "hello", Why::Reason(reason)) {
                    tracing::error!(error = %e, "a refusal is not in the audit log");
                }
                Ok(None)
            }
            TokenCheck::Unknown => Ok(None),
        }
    })
    .await
    .map_err(for_an_agent)?
    .ok_or_else(RpcError::unauthorized)?;
    let slot = match slot {
        Some(s) => s,
        // it came in at the owner's socket: it counts as an agent from here
        None => d
            .agents
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| too_much("too many connections of agents", 1))?,
    };
    let conn = d.agents.connect(id, slot)?;
    let view = d.agents.view(&id, now_unix()).map_err(Gone::error)?;
    Ok((
        json!({
            "api_version": inim_ipc::API_VERSION,
            "daemon_version": env!("CARGO_PKG_VERSION"),
            "state": "unlocked",
            "agent": view.json,
        }),
        conn,
    ))
}

// ---- an agent's call -------------------------------------------------------------------

/// An answer, and whether the connection ends with it.
pub struct Answer {
    pub result: Result<Value, RpcError>,
    pub end: bool,
}

impl From<Result<Value, RpcError>> for Answer {
    fn from(result: Result<Value, RpcError>) -> Answer {
        let end = result
            .as_ref()
            .is_err_and(|e| e.app_code() == Some("unauthorized"));
        Answer { result, end }
    }
}

/// One call of the agent `id` (the steps: docs/plans/p6-plan.md §4).
pub async fn call(
    d: &Arc<Daemon>,
    id: AgentId,
    method: &str,
    params: Option<Box<RawValue>>,
) -> Answer {
    call_inner(d, id, method, params).await.into()
}

async fn call_inner(
    d: &Arc<Daemon>,
    id: AgentId,
    method: &str,
    params: Option<Box<RawValue>>,
) -> Result<Value, RpcError> {
    d.agents.take_call(&id, d.agents.clock())?;
    if method == "hello" {
        return Err(RpcError::invalid_request("already authenticated"));
    }
    if inim_ipc::method_spec(method).is_none() {
        return Err(RpcError::method_not_found(method));
    }
    let n = need(method);
    if n == Need::Owner {
        return Err(refuse(d, id, method, "owner").await);
    }
    if method == "describe" {
        return crate::server::describe(params.as_deref());
    }
    let view = view_now(d, &id).await?;
    if !view.may(n) {
        return Err(refuse(d, id, method, n.name()).await);
    }
    match method {
        "info" => info(d, params.as_deref(), &view).await,
        "wait_events" => {
            let p: WaitEventsParams = parse_params(params.as_deref())?;
            events::wait(d, Some(&id), p).await
        }
        "list_audit_log" => crate::server::audit_log(d, params).await,
        "transit.get" => {
            let _: NoParams = parse_params(params.as_deref())?;
            Ok(d.transit.for_an_agent(d.router.as_deref()))
        }
        TRANSIT => {
            let _: TransitSetParams = parse_params(params.as_deref())?;
            let router = d.router.clone().ok_or_else(crate::transit::no_router)?;
            let v = node_method(d, id, method.to_owned(), params).await?;
            if !v.is_null() {
                // it waits for a yes
                return Ok(v);
            }
            // the router is not for the node's thread to wait for
            let reach = d.transit.reaches(&router).await;
            let mut v = d.transit.for_an_agent(Some(&router));
            v["state"] = json!(reach.as_str());
            Ok(v)
        }
        "lock" => {
            let _: NoParams = parse_params(params.as_deref())?;
            // The row goes before the lock closes the database.
            with_core_t(d, move |c| {
                audit::record_agent(c.for_agents()?, now_unix(), &id, "lock", Outcome::Ok, None)
            })
            .await?;
            d.lock_with_node(inim_core::LockReason::Explicit).await
        }
        _ => node_method(d, id, method.to_owned(), params).await,
    }
}

/// A refusal for want of a right, written down unless the profile is locked.
async fn refuse(d: &Arc<Daemon>, id: AgentId, method: &str, needs: &'static str) -> RpcError {
    let (reg, action) = (d.agents.clone(), method.to_owned());
    let noted = with_core_t(d, move |c| {
        reg.note_refusal(c, &id, &action, Why::Needs(needs))
    })
    .await;
    if let Err(e) = noted
        && e.app_code() != Some("locked")
    {
        tracing::error!(error = %e, "a refusal is not in the audit log");
    }
    RpcError::permission_denied(needs)
}

/// The agent's `info` (ADR-015 §5): no path, socket, counter or other agent.
async fn info(d: &Arc<Daemon>, raw: Option<&RawValue>, v: &View) -> Result<Value, RpcError> {
    let _: NoParams = parse_params(raw)?;
    let i = with_core(d, |c| Ok(c.info())).await?;
    Ok(json!({
        "api_version": inim_ipc::API_VERSION,
        "daemon_version": env!("CARGO_PKG_VERSION"),
        "state": i["state"],
        "npub": i["identity"]["npub"],
        "node": d.node.as_ref().map_or("not_configured", |n| n.state().as_str()),
        "agent": v.json,
    }))
}

/// A node method: checked and run on the node's thread. No activity, and it
/// does not hold the idle lock off (ADR-015 §6).
async fn node_method(
    d: &Arc<Daemon>,
    id: AgentId,
    method: String,
    params: Option<Box<RawValue>>,
) -> Result<Value, RpcError> {
    let Some(node) = d.node.clone() else {
        return Err(crate::server::no_router());
    };
    d.agents.has_node_time(&id, d.agents.clock())?;
    ensure_node(d, &node).await.map_err(for_an_agent)?;
    let gate = Gate::new(d);
    node.call(Box::new(move |n, now| {
        gate.run(n, now, &id, &method, params.as_deref())
    }))
    .await
    .map_err(for_an_agent)
}

// ---- the owner's commands ------------------------------------------------------------------

fn parse_agent(s: &str) -> Result<AgentId, RpcError> {
    hex::decode(s.trim())
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| RpcError::invalid_params("an agent's id is 16 hex digits"))
}

/// The capability and what it is for, checked for form.
fn parse_capability(g: &GiveCapability) -> Result<(Capability, Option<&str>), RpcError> {
    let Some(c) = Capability::parse(&g.capability) else {
        return Err(RpcError::invalid_params(
            if CAPABILITIES_LATER.contains(&g.capability.as_str()) {
                format!("{} is not to be had yet", g.capability)
            } else {
                format!("unknown capability {:?}", g.capability)
            },
        ));
    };
    if !fits(c, asks(g, c)) {
        return Err(RpcError::invalid_params(if asks(g, c) {
            format!("{} cannot ask: it changes nothing itself", c.as_str())
        } else {
            format!("{} is given in the form ask only", c.as_str())
        }));
    }
    match (&g.conv, c.is_scoped()) {
        (Some(v), true) => Ok((c, Some(v.trim()))),
        (None, false) => Ok((c, None)),
        (None, true) => Err(RpcError::invalid_params(format!(
            "{} needs conv: an npub1…, a group id (hex), \"own\" or \"all\"",
            c.as_str()
        ))),
        (Some(_), false) => Err(RpcError::invalid_params(format!(
            "{} is for no conversation",
            c.as_str()
        ))),
    }
}

/// Whether the right is to ask: as is said, or as it is with this one.
fn asks(g: &GiveCapability, c: Capability) -> bool {
    g.ask.unwrap_or(c.asks_unless_said())
}

/// Refuses what may not come together in one token: to switch transit without
/// a question, and to be shown words that others chose, for these could be what
/// has it switched. `rights`: each with whether it asks.
fn may_be_together<'a>(
    rights: impl Iterator<Item = (&'a str, bool)> + Clone,
) -> Result<(), CoreError> {
    let transit = Capability::TransitConfigure.as_str();
    // (one that this version does not know: nobody can say)
    let shows = |c: &str| Capability::parse(c).is_none_or(Capability::shows_others_words);
    if rights.clone().any(|(c, ask)| c == transit && !ask) && rights.clone().any(|(c, _)| shows(c))
    {
        return Err(CoreError::Refused("transit_has_to_ask"));
    }
    Ok(())
}

/// A conversation the owner named, as the node knows it: the group and, for
/// one of two, whose it is.
pub type Found = (Vec<u8>, Option<[u8; 32]>);

/// The conversations named in `give`, for [`agent_gate::for_owner`].
pub fn named(give: &[GiveCapability]) -> Result<Vec<String>, RpcError> {
    let mut out = Vec::new();
    for g in give {
        if let (_, Some(conv)) = parse_capability(g)?
            && !matches!(conv, "all" | "own")
        {
            out.push(conv.to_owned());
        }
    }
    Ok(out)
}

/// The rights in `give`; `found`: what [`named`] gave, looked up.
pub fn make_rights(
    give: &[GiveCapability],
    found: Vec<Found>,
    now: u64,
) -> Result<Vec<NewRight>, RpcError> {
    let mut found = found.into_iter();
    give.iter()
        .map(|g| {
            let (c, conv) = parse_capability(g)?;
            let (scope, npub) = match conv {
                None => (Scope::None, None),
                Some("all") => (Scope::All, None),
                Some("own") => (Scope::Own, None),
                Some(_) => {
                    let (group, npub) = found
                        .next()
                        .ok_or_else(|| RpcError::app("internal", "a conversation went missing"))?;
                    (Scope::Conversation(group), npub)
                }
            };
            Ok(NewRight {
                capability: c.as_str().to_owned(),
                scope,
                ask: asks(g, c),
                npub,
                expires_at: g
                    .ttl_s
                    .map(|t| agents::end_after(now, Some(t)))
                    .transpose()
                    .map_err(core_err)?,
            })
        })
        .collect()
}

/// Turns what the owner named into rights; conversations are looked up at
/// the node.
async fn rights(
    d: &Arc<Daemon>,
    give: &[GiveCapability],
    now: u64,
) -> Result<Vec<NewRight>, RpcError> {
    let named = named(give)?;
    // everything else is checked before the node is asked
    make_rights(give, vec![(Vec::new(), None); named.len()], now)?;
    let found: Vec<Found> = if named.is_empty() {
        Vec::new()
    } else {
        let v = node_call(
            d,
            Box::new(move |n, _| {
                named
                    .iter()
                    .map(|c| agent_gate::for_owner(n, c))
                    .collect::<Result<Vec<Found>, _>>()
                    .map(|v| json!(v))
            }),
        )
        .await?;
        serde_json::from_value(v).map_err(|e| RpcError::app("internal", e.to_string()))?
    };
    make_rights(give, found, now)
}

fn state(revoked_at: Option<u64>, holds: bool) -> &'static str {
    match (revoked_at, holds) {
        (Some(_), _) => "revoked",
        (None, true) => "active",
        (None, false) => "expired",
    }
}

/// `agents.*`, for the owner; `None` when `method` is another one.
pub async fn owner_method(
    d: &Arc<Daemon>,
    method: &str,
    raw: Option<&RawValue>,
) -> Option<Result<Value, RpcError>> {
    Some(match method {
        "agents.create" => create(d, raw).await,
        "agents.list" => list(d, raw).await,
        "agents.grant" => grant(d, raw).await,
        "agents.revoke" => revoke(d, raw).await,
        "agents.renew" => renew(d, raw).await,
        "agents.policy" => policy(d, raw).await,
        _ => return None,
    })
}

async fn create(d: &Arc<Daemon>, raw: Option<&RawValue>) -> Result<Value, RpcError> {
    let p: AgentCreateParams = parse_params(raw)?;
    let now = now_unix();
    let new = NewAgent {
        name: agents::check_name(&p.name).map_err(core_err)?,
        sends_per_min: p.sends_per_min.unwrap_or(agents::DEFAULT_SENDS_PER_MIN),
        expires_at: agents::end_after(now, p.ttl_s).map_err(core_err)?,
        rights: rights(d, &p.capabilities, now).await?,
    };
    may_be_together(new.rights.iter().map(|r| (&*r.capability, r.ask))).map_err(core_err)?;
    let reg = d.agents.clone();
    let (a, token) = with_core_t(d, move |c| {
        let made = agents::create(c.for_owner()?, now, &new)?;
        audit::record(
            c.for_owner()?,
            now,
            "agents.create",
            Outcome::Ok,
            Some(json!({
                "agent": hex::encode(made.0.id),
                "rights": made.0.rights.len(),
                "expires_at": made.0.expires_at,
            })),
        )?;
        reg.load(c)?;
        Ok(made)
    })
    .await?;
    let mut v = agent_json(&a, now);
    v["created_at"] = json!(a.created_at);
    v["token"] = json!(token.expose());
    Ok(v)
}

/// The rights for a conversation from before its contact was added again.
pub fn former(n: &inim_node::Node, all: &[Agent]) -> Vec<i64> {
    all.iter()
        .flat_map(|a| &a.rights)
        .filter(|r| match &r.scope {
            Scope::Conversation(g) => r.revoked_at.is_none() && n.is_former(g),
            _ => false,
        })
        .map(|r| r.id)
        .collect()
}

/// `agents.list`: the agents, the revoked ones too, with the state of each
/// right and the conversations that came of each.
pub fn list_json(all: &[Agent], former: &[i64], now: u64, reg: &Agents) -> Value {
    all.iter()
        .map(|a| {
            let mut v = agent_json(a, now);
            v["created_at"] = json!(a.created_at);
            v["state"] = json!(state(a.revoked_at, a.holds(now)));
            v["connections"] = json!(reg.connections(&a.id));
            v["own"] = json!(reg.came_of(&a.id));
            v["rights"] = a
                .rights
                .iter()
                .map(|r| {
                    let mut j = right_json(r);
                    j["state"] = json!(match state(r.revoked_at, r.holds(now)) {
                        "active" if former.contains(&r.id) => "former",
                        s => s,
                    });
                    j
                })
                .collect();
            v
        })
        .collect()
}

async fn list(d: &Arc<Daemon>, raw: Option<&RawValue>) -> Result<Value, RpcError> {
    let (page, raw) = lists::split("agents.list", raw)?;
    let _: NoParams = parse_params(raw.as_deref())?;
    let all = Arc::new(with_core_t(d, |c| agents::load(c.for_owner()?, true)).await?);
    // without its node a daemon knows of no other conversation either
    let left: Vec<i64> = match &d.node {
        Some(node) if node.is_up() => {
            let all = all.clone();
            let v = node_call(d, Box::new(move |n, _| Ok(json!(former(n, &all))))).await?;
            serde_json::from_value(v).map_err(|e| RpcError::app("internal", e.to_string()))?
        }
        _ => Vec::new(),
    };
    let all = list_json(&all, &left, now_unix(), &d.agents);
    lists::page("agents.list", &page, all)
}

async fn grant(d: &Arc<Daemon>, raw: Option<&RawValue>) -> Result<Value, RpcError> {
    let p: AgentGrantParams = parse_params(raw)?;
    let id = parse_agent(&p.id)?;
    let now = now_unix();
    let give = [GiveCapability {
        capability: p.capability,
        conv: p.conv,
        ask: p.ask,
        ttl_s: p.ttl_s,
    }];
    let Some(new) = rights(d, &give, now).await?.pop() else {
        return Err(RpcError::app("internal", "no right was made"));
    };
    let reg = d.agents.clone();
    let r = with_core_t(d, move |c| {
        let all = agents::load(c.for_owner()?, false)?;
        let has = all.iter().filter(|a| a.id == id).flat_map(|a| &a.rights);
        let has = has
            .filter(|r| r.holds(now))
            .map(|r| (&*r.capability, r.ask));
        may_be_together(has.chain([(&*new.capability, new.ask)]))?;
        let r = agents::grant(c.for_owner()?, now, &id, &new)?;
        audit::record(
            c.for_owner()?,
            now,
            "agents.grant",
            Outcome::Ok,
            Some(json!({
                "agent": hex::encode(id),
                "right": r.id,
                "capability": r.capability,
                "conversation": scope_json(&r.scope),
            })),
        )?;
        reg.load(c)?;
        Ok(r)
    })
    .await?;
    let mut v = right_json(&r);
    v["state"] = json!("active");
    Ok(v)
}

async fn revoke(d: &Arc<Daemon>, raw: Option<&RawValue>) -> Result<Value, RpcError> {
    let p: AgentRevokeParams = parse_params(raw)?;
    let id = parse_agent(&p.id)?;
    let right = p.right;
    let (reg, gate) = (d.agents.clone(), Gate::new(d));
    with_core_t(d, move |c| {
        let now = now_unix();
        let conn = c.for_owner()?;
        match right {
            Some(r) => agents::revoke_right(conn, now, &id, r)?,
            None => agents::revoke(conn, now, &id)?,
        }
        audit::record(
            conn,
            now,
            "agents.revoke",
            Outcome::Ok,
            Some(json!({ "agent": hex::encode(id), "right": right })),
        )?;
        reg.load(c)?;
        // what it asked for with that right
        gate.end_approvals(c, crate::node_host::now_ms())
    })
    .await?;
    // From here on no call of the token passes; now its connections end.
    let closed = match right {
        None => d.agents.disconnect(&id),
        Some(_) => 0,
    };
    Ok(json!({
        "id": hex::encode(id), "right": right, "state": "revoked", "connections_closed": closed,
    }))
}

/// What the owner allows agents of this profile at all.
async fn policy(d: &Arc<Daemon>, raw: Option<&RawValue>) -> Result<Value, RpcError> {
    let p: AgentPolicyParams = parse_params(raw)?;
    let reg = d.agents.clone();
    let on = with_core_t(d, move |c| {
        if let Some(on) = p.auto_accept {
            let (conn, now) = (c.for_owner()?, now_unix());
            agents::set_auto_accept(conn, now, on)?;
            let facts = json!({ "auto_accept": on });
            audit::record(conn, now, "agents.policy", Outcome::Ok, Some(facts))?;
            reg.load(c)?;
        }
        agents::auto_accept(c.for_owner()?)
    })
    .await?;
    Ok(json!({ "auto_accept": on }))
}

async fn renew(d: &Arc<Daemon>, raw: Option<&RawValue>) -> Result<Value, RpcError> {
    let p: AgentRenewParams = parse_params(raw)?;
    let id = parse_agent(&p.id)?;
    let now = now_unix();
    let ends = agents::end_after(now, p.ttl_s).map_err(core_err)?;
    let reg = d.agents.clone();
    with_core_t(d, move |c| {
        agents::renew(c.for_owner()?, &id, ends)?;
        audit::record(
            c.for_owner()?,
            now,
            "agents.renew",
            Outcome::Ok,
            Some(json!({ "agent": hex::encode(id), "expires_at": ends })),
        )?;
        reg.load(c)
    })
    .await?;
    Ok(json!({ "id": hex::encode(id), "expires_at": ends }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    /// AG13, the parts without a node: calls, texts, people, node time.
    #[test]
    fn ag13_buckets_and_windows() {
        let a = Agents::new(None);
        let (one, two) = ([1u8; 8], [2u8; 8]);
        let retry = |r: Result<(), RpcError>| {
            let e = r.expect_err("limited");
            assert_eq!(e.app_code(), Some("rate_limited"));
            e.data.and_then(|d| d.retry_after_s).expect("retry")
        };
        let mut t = Duration::ZERO;
        for _ in 0..100 {
            a.take_call(&one, t).expect("at once");
        }
        assert_eq!(retry(a.take_call(&one, t)), 1);
        a.take_call(&two, t).expect("another agent");
        t += S;
        for _ in 0..10 {
            a.take_call(&one, t).expect("ten a second");
        }
        retry(a.take_call(&one, t));
        // a greedy caller, every 10 ms for an hour: never above 700 a minute
        let b = Agents::new(None);
        let mut passed: VecDeque<Duration> = VecDeque::new();
        let mut most = 0;
        for k in 0..360_000u64 {
            let t = Duration::from_millis(10 * k);
            while passed.front().is_some_and(|x| *x + MINUTE <= t) {
                passed.pop_front();
            }
            if b.take_call(&one, t).is_ok() {
                passed.push_back(t);
                most = most.max(passed.len());
            }
        }
        assert!((600..=700).contains(&most), "{most} within a minute");

        // time on the node's thread
        a.has_node_time(&one, t).expect("fresh");
        a.used_node(&one, 5 * S, t);
        assert!(retry(a.has_node_time(&one, t)) >= 1);
        a.has_node_time(&two, t).expect("another agent");
        a.has_node_time(&one, t + S).expect("a quarter second back");
        a.used_node(&one, 20 * S, t + S);
        let wait = retry(a.has_node_time(&one, t + S));
        assert!((75..=81).contains(&wait), "20 s used too much: {wait}");

        // people: ten in any hour
        for k in 0..10 {
            a.take_approach(&one, k * MINUTE).expect("ten");
        }
        assert_eq!(retry(a.take_approach(&one, 10 * MINUTE)), 3000);
        a.take_approach(&one, HOUR)
            .expect("the first is an hour ago");
        retry(a.take_approach(&one, HOUR));
        a.take_approach(&two, 10 * MINUTE).expect("another agent");
    }

    /// SF1: whatever comes in at the agents' socket, the log says so once a
    /// minute.
    #[test]
    fn sf1_once_a_minute() {
        let a = Agents::new(None);
        let mut lines = 0;
        // for an hour, five times a second
        for k in 0..18_000 {
            *a.ahead.lock().expect("clock") = k * S / 5;
            lines += u32::from(a.may_be_logged());
        }
        assert_eq!(lines, 60);
    }

    /// AG13, time on the node's thread: the gate measures it, and without any
    /// left the node is not asked.
    #[tokio::test(flavor = "multi_thread")]
    async fn ag13_node_time() {
        let t = tempfile::tempdir().expect("tmp");
        let d = Daemon::for_tests(t.path(), None, true);
        d.core
            .lock()
            .expect("core")
            .generate_identity()
            .expect("identity");
        let (one, two) = (
            d.agent_for_tests("one", &["contacts.manage"]),
            d.agent_for_tests("two", &["contacts.manage"]),
        );
        d.reconcile_node().await;
        let list = async |id| call(&d, id, "contacts.list", None).await.result;
        list(one).await.expect("fresh");
        assert!(
            d.agents.node_time_left(&one) < NODE_TIME.at_once,
            "measured"
        );
        d.agents.used_node(&one, 6 * S, d.agents.clock());
        let e = list(one).await.expect_err("used up");
        assert_eq!(e.app_code(), Some("rate_limited"));
        let wait = e.data.and_then(|d| d.retry_after_s).expect("retry");
        assert!((3..=5).contains(&wait), "{wait}");
        list(two).await.expect("another agent");
        node_call(&d, Box::new(|_, _| Ok(Value::Null)))
            .await
            .expect("the owner");
        *d.agents.ahead.lock().expect("clock") += Duration::from_secs(wait);
        list(one).await.expect("after that time");
        d.stop_node("test").await.expect("it ran");
    }
}

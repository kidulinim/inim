//! The node and the transport inside `inimd` (Phase 4 WP5b; design:
//! `docs/plans/p4-node-host.md`).
//!
//! One thread owns the [`Node`] (synchronous SQLCipher work never runs on
//! the async workers) and its [`Transport`]. It waits for the next owner
//! request, transport event or node timer, runs it, then hands the node's
//! actions to the transport (those of the request box, A8 and A9, too) and
//! its events to the [`EventLog`]: the driver of ADR-025, the same as the
//! stand tests' (`stand_support::Profile`).
//!
//! The node runs while the profile is unlocked and has an identity, and only
//! when inimd has a router (its own, `--router`, or one it is attached to).
//! It is stopped before the profile locks: the keys it holds leave memory
//! with it.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use inim_core::{NodeKeys, ProfilePaths};
use inim_ipc::RpcError;
use inim_node::{LANE_IDLE_S, Node, NodeError, NodeOptions, WayView, WaysReader};
use inim_transport::{Config, Output, StatsReader, Transport};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc, oneshot};

use crate::node_api::event_json;

/// Events kept in memory for `wait_events` (persistence: Phase 6).
pub const EVENT_LOG_CAP: usize = 10_000;
/// How long a stop waits for the node thread to finish its current step.
pub const STOP_WAIT: Duration = Duration::from_secs(30);

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Where the transport finds the router.
#[derive(Debug, Clone)]
pub struct NetConfig {
    pub i2cp: PathBuf,
    pub control: PathBuf,
    /// Session options of every Destination (test networks only).
    pub session_options: BTreeMap<String, String>,
    /// Contacts per lane ([`inim_node::LANE_KEYS`]; less on test networks only).
    pub lane_keys: usize,
    /// `supervised` (inimd's own router) or `attached`.
    pub mode: &'static str,
}

// ---- events ------------------------------------------------------------------

/// The events of this inimd run, numbered 1, 2, 3 …; `run` names the run so
/// a client can tell a restarted inimd (its numbers start over).
#[derive(Debug)]
pub struct EventLog {
    pub run: String,
    inner: Mutex<LogInner>,
    pub notify: Notify,
}

#[derive(Debug, Default)]
struct LogInner {
    next: u64,
    buf: VecDeque<Value>,
}

impl EventLog {
    pub fn new() -> EventLog {
        let mut b = [0u8; 8];
        // a run name, not a secret: on failure the time is unique enough
        if getrandom::fill(&mut b).is_err() {
            b = now_ms().to_be_bytes();
        }
        EventLog {
            run: hex::encode(b),
            inner: Mutex::new(LogInner {
                next: 1,
                buf: VecDeque::new(),
            }),
            notify: Notify::new(),
        }
    }

    /// Appends `body` (an object with `type`) with its id and time.
    pub fn push(&self, mut body: Value) {
        debug_assert!(body.get("id").is_none(), "`id` is the event's number");
        if let Ok(mut g) = self.inner.lock() {
            let id = g.next;
            g.next += 1;
            body["id"] = json!(id);
            body["at"] = json!(now_ms());
            g.buf.push_back(body);
            while g.buf.len() > EVENT_LOG_CAP {
                g.buf.pop_front();
            }
        }
        self.notify.notify_waiters();
    }

    /// The last id given (0: none yet).
    pub fn last(&self) -> u64 {
        self.inner.lock().map(|g| g.next - 1).unwrap_or(0)
    }

    /// Events with an id above `since`, at most `limit`; and whether older
    /// events than the first returned were dropped from memory (`gap`).
    pub fn since(&self, since: u64, limit: usize) -> (Vec<Value>, bool) {
        let (events, gap, _) = self.since_shown(since, limit, |e| Some(e.clone()));
        (events, gap)
    }

    /// [`Self::since`] for a caller that may not see everything: `show` gives
    /// an event as it may be seen, or `None`. What is hidden is passed over
    /// and does not count for `limit`; the last part is the id to go on from.
    pub fn since_shown(
        &self,
        since: u64,
        limit: usize,
        show: impl Fn(&Value) -> Option<Value>,
    ) -> (Vec<Value>, bool, u64) {
        let Ok(g) = self.inner.lock() else {
            return (vec![], false, since);
        };
        let id_of = |v: &Value| v["id"].as_u64().unwrap_or(0);
        let first = g.buf.front().map_or(g.next, id_of);
        let gap = since + 1 < first && since < g.next - 1;
        let mut out = Vec::new();
        let mut next = since;
        for e in g.buf.iter().filter(|e| id_of(e) > since) {
            if out.len() == limit {
                break;
            }
            next = id_of(e);
            out.extend(show(e));
        }
        (out, gap, next)
    }
}

impl Default for EventLog {
    fn default() -> Self {
        Self::new()
    }
}

// ---- host --------------------------------------------------------------------

/// A request run on the node thread: the node, the time (unix ms).
pub type Job = Box<dyn FnOnce(&mut Node, u64) -> Result<Value, RpcError> + Send>;

enum Cmd {
    Job(Job, oneshot::Sender<Result<Value, RpcError>>),
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeState {
    Stopped,
    Starting,
    Running,
    Failed,
}

impl NodeState {
    pub fn as_str(self) -> &'static str {
        match self {
            NodeState::Stopped => "stopped",
            NodeState::Starting => "starting",
            NodeState::Running => "running",
            NodeState::Failed => "failed",
        }
    }
}

#[derive(Debug)]
struct Status {
    state: NodeState,
    detail: Option<String>,
    npub: Option<String>,
    started_at: Option<u64>,
    starts: u64,
    step_errors: u64,
    /// The transport's counters, as they are when somebody asks.
    stats: Option<StatsReader>,
    /// The node's own counters (counts only, as the transport's).
    counters: BTreeMap<&'static str, u64>,
    /// The way to each contact, as it is when somebody asks. Contacts are
    /// named, so it goes with the node.
    ways: Option<WaysReader>,
}

#[derive(Debug)]
struct Shared {
    status: Mutex<Status>,
    events: Arc<EventLog>,
}

impl Shared {
    fn set(&self, state: NodeState, detail: Option<String>) {
        if let Ok(mut s) = self.status.lock() {
            s.state = state;
            s.detail = detail;
            s.ways = None;
        }
    }
}

struct Running {
    tx: mpsc::UnboundedSender<Cmd>,
    thread: std::thread::JoinHandle<()>,
}

/// Starts, stops and calls the node.
pub struct NodeHost {
    net: NetConfig,
    paths: ProfilePaths,
    shared: Arc<Shared>,
    running: Mutex<Option<Running>>,
}

impl std::fmt::Debug for NodeHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeHost")
            .field("net", &self.net)
            .finish_non_exhaustive()
    }
}

impl NodeHost {
    pub fn new(net: NetConfig, paths: ProfilePaths, events: Arc<EventLog>) -> NodeHost {
        NodeHost {
            net,
            paths,
            shared: Arc::new(Shared {
                status: Mutex::new(Status {
                    state: NodeState::Stopped,
                    detail: None,
                    npub: None,
                    started_at: None,
                    starts: 0,
                    step_errors: 0,
                    stats: None,
                    counters: BTreeMap::new(),
                    ways: None,
                }),
                events,
            }),
            running: Mutex::new(None),
        }
    }

    pub fn state(&self) -> NodeState {
        self.shared
            .status
            .lock()
            .map(|s| s.state)
            .unwrap_or(NodeState::Failed)
    }

    /// Whether the node thread is there (starting or running).
    pub fn is_up(&self) -> bool {
        self.running
            .lock()
            .map(|r| r.as_ref().is_some_and(|r| !r.thread.is_finished()))
            .unwrap_or(false)
    }

    /// The `node` section of `info`.
    pub fn info_json(&self) -> Value {
        let s = match self.shared.status.lock() {
            Ok(s) => s,
            Err(_) => return json!({ "state": "failed", "detail": "status poisoned" }),
        };
        json!({
            "state": s.state.as_str(),
            "detail": s.detail,
            "npub": s.npub,
            "started_at": s.started_at,
            "starts": s.starts,
            "step_errors": s.step_errors,
            "router": self.net.mode,
            "i2cp": self.net.i2cp,
            "control": self.net.control,
            "session_options": self.net.session_options.keys().collect::<Vec<_>>(),
            "events": { "run": self.shared.events.run, "last": self.shared.events.last() },
            "transport": s.stats.as_ref().map(StatsReader::read).unwrap_or_default(),
            "counters": s.counters,
            "ways": ways_json(&s.ways.as_ref().map(WaysReader::read).unwrap_or_default()),
        })
    }

    /// Starts the node with `keys` unless it is up. Returns at once; the
    /// node opens on its thread (`starting`, then `running` or `failed`).
    pub fn start(&self, keys: NodeKeys, rt: tokio::runtime::Handle) {
        let Ok(mut running) = self.running.lock() else {
            return;
        };
        if running.as_ref().is_some_and(|r| !r.thread.is_finished()) {
            return;
        }
        if let Some(old) = running.take() {
            let _ = old.thread.join();
        }
        if let Ok(mut s) = self.shared.status.lock() {
            s.state = NodeState::Starting;
            s.detail = None;
            s.starts += 1;
            // the counts of this run of the node, not of the one before
            s.stats = None;
            s.counters.clear();
            s.ways = None;
        }
        let (tx, rx) = mpsc::unbounded_channel();
        let opts = NodeOptions {
            inim_db: self.paths.db(),
            engine_db: self.paths.engine_db(),
            root: keys.root.clone(),
            nostr_secret: keys.nostr_secret.clone(),
            clock: None,
            monotonic: None,
            lane_keys: self.net.lane_keys,
            lane_idle_s: LANE_IDLE_S,
            event_row: None,
        };
        drop(keys);
        let cfg = Config {
            i2cp: self.net.i2cp.clone(),
            control: self.net.control.clone(),
            session_options: self.net.session_options.clone(),
        };
        let shared = self.shared.clone();
        let spawned = std::thread::Builder::new()
            .name("inim-node".into())
            .spawn(move || node_thread(opts, cfg, rx, shared, rt));
        match spawned {
            Ok(thread) => *running = Some(Running { tx, thread }),
            Err(e) => self
                .shared
                .set(NodeState::Failed, Some(format!("node thread: {e}"))),
        }
    }

    /// Stops the node (if up) and waits until its thread ended: the node and
    /// the transport are dropped (their Destinations close, the databases
    /// close, the keys are zeroized).
    pub async fn stop(&self, reason: &str) {
        let r = self.running.lock().ok().and_then(|mut g| g.take());
        let Some(r) = r else {
            return;
        };
        let _ = r.tx.send(Cmd::Stop);
        drop(r.tx);
        let joined = tokio::task::spawn_blocking(move || r.thread.join());
        match tokio::time::timeout(STOP_WAIT, joined).await {
            Ok(_) => {
                let was = self.state();
                if was != NodeState::Failed {
                    self.shared.set(NodeState::Stopped, None);
                }
                self.shared
                    .events
                    .push(json!({ "type": "node.stopped", "reason": reason }));
                tracing::info!(reason, "node stopped");
            }
            Err(_) => {
                tracing::error!("node thread did not stop in {} s", STOP_WAIT.as_secs());
                self.shared
                    .set(NodeState::Failed, Some("did not stop".into()));
            }
        }
    }

    /// Runs `job` on the node thread.
    pub async fn call(&self, job: Job) -> Result<Value, RpcError> {
        let tx = self
            .running
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|r| r.tx.clone()));
        let Some(tx) = tx else {
            return Err(self.not_running());
        };
        let (rtx, rrx) = oneshot::channel();
        if tx.send(Cmd::Job(job, rtx)).is_err() {
            return Err(self.not_running());
        }
        match rrx.await {
            Ok(r) => r,
            Err(_) => Err(self.not_running()),
        }
    }

    fn not_running(&self) -> RpcError {
        let s = self.shared.status.lock();
        match s.as_ref().map(|s| (s.state, s.detail.clone())) {
            Ok((NodeState::Failed, d)) => RpcError::app(
                "node_failed",
                format!("the node failed: {}", d.unwrap_or_else(|| "-".into())),
            ),
            _ => RpcError::app("locked", "the node is not running (the profile is locked)"),
        }
    }
}

/// The way to each contact (`info.node.ways`): the names of
/// [`inim_node::WayView`]. `lost`: what had to go again less what turned out
/// to have arrived.
fn ways_json(ways: &[WayView]) -> Value {
    ways.iter()
        .map(|w| {
            json!({
                "npub": crate::node_api::npub_str(&w.npub),
                "answers": w.answers,
                "half_ms": w.half_ms,
                "most_ms": w.most_ms,
                "longest_ms": w.longest_ms,
                "sent": w.sent,
                "again": w.again,
                "lost": w.again.saturating_sub(w.twice),
                "asked": w.asked,
            })
        })
        .collect()
}

/// Clears `running` state on any exit of the node thread; a panic leaves it
/// `failed`.
struct ExitGuard {
    shared: Arc<Shared>,
    clean: bool,
}

impl Drop for ExitGuard {
    fn drop(&mut self) {
        if !self.clean {
            self.shared
                .set(NodeState::Failed, Some("the node thread panicked".into()));
            self.shared
                .events
                .push(json!({ "type": "node.failed", "detail": "panic" }));
        }
    }
}

enum Wake {
    Cmd(Option<Cmd>),
    Output(Option<Output>),
    Timer,
}

fn node_thread(
    opts: NodeOptions,
    cfg: Config,
    mut rx: mpsc::UnboundedReceiver<Cmd>,
    shared: Arc<Shared>,
    rt: tokio::runtime::Handle,
) {
    let mut guard = ExitGuard {
        shared: shared.clone(),
        clean: false,
    };
    let opened = Node::open(&opts, now_ms());
    drop(opts);
    let mut node = match opened {
        Ok(n) => n,
        Err(e) => {
            let detail = format!("open: {e}");
            tracing::error!(error = %e, "node did not open");
            shared.set(NodeState::Failed, Some(detail.clone()));
            shared
                .events
                .push(json!({ "type": "node.failed", "detail": detail }));
            rx.close();
            while let Ok(c) = rx.try_recv() {
                if let Cmd::Job(_, reply) = c {
                    let _ = reply.send(Err(RpcError::app("node_failed", detail.clone())));
                }
            }
            guard.clean = true;
            return;
        }
    };
    let npub = crate::node_api::npub_str(&node.npub());
    let mut tr = {
        let _g = rt.enter();
        Transport::spawn(cfg)
    };
    if let Ok(mut s) = shared.status.lock() {
        s.state = NodeState::Running;
        s.npub = Some(npub.clone());
        s.started_at = Some(now_ms());
        s.stats = Some(tr.stats_reader());
        s.ways = Some(node.ways_reader());
    }
    shared
        .events
        .push(json!({ "type": "node.started", "npub": npub }));
    tracing::info!("node running");

    'run: loop {
        flush(&mut node, &tr, &shared);
        // the node's counters as of this pass (a small map; `info.node`
        // reads them without waking the node)
        if let Ok(mut s) = shared.status.lock()
            && s.counters != *node.stats()
        {
            s.counters = node.stats().clone();
        }
        let wait = node
            .next_wake()
            .map(|t| Duration::from_millis(t.saturating_sub(now_ms())))
            .unwrap_or(Duration::from_secs(3600));
        let w = rt.block_on(async {
            tokio::select! {
                biased;
                c = rx.recv() => Wake::Cmd(c),
                o = tr.next_output() => Wake::Output(o),
                _ = tokio::time::sleep(wait) => Wake::Timer,
            }
        });
        match w {
            Wake::Cmd(None) | Wake::Cmd(Some(Cmd::Stop)) => break 'run,
            Wake::Cmd(Some(Cmd::Job(job, reply))) => {
                let r = job(&mut node, now_ms());
                let _ = reply.send(r);
            }
            Wake::Output(Some(o)) => {
                if step_failed(on_output(&mut node, o), &shared) {
                    break 'run;
                }
            }
            Wake::Output(None) => {
                shared.set(NodeState::Failed, Some("the transport stopped".into()));
                break 'run;
            }
            Wake::Timer => {}
        }
        while let Some(o) = tr.try_output() {
            if step_failed(on_output(&mut node, o), &shared) {
                break 'run;
            }
        }
        if node.next_wake().is_some_and(|t| t <= now_ms())
            && step_failed(node.on_tick(now_ms()), &shared)
        {
            break 'run;
        }
    }
    // Nothing more is handed to the transport: dropping it closes every
    // Destination's session; dropping the node closes its databases.
    for e in node.take_events() {
        shared.events.push(event_json(&e));
    }
    rx.close();
    while let Ok(c) = rx.try_recv() {
        if let Cmd::Job(_, reply) = c {
            let _ = reply.send(Err(RpcError::app(
                "locked",
                "the node stopped (the profile is locked)",
            )));
        }
    }
    drop(tr);
    drop(node);
    guard.clean = true;
}

fn on_output(node: &mut Node, o: Output) -> Result<(), NodeError> {
    match o {
        Output::Event(e) => node.on_transport_event(e, now_ms()),
        Output::Netdb(e) => node.on_netdb_event(e, now_ms()),
    }
}

/// One round's output: actions to the transport, events to the log.
fn flush(node: &mut Node, tr: &Transport, shared: &Shared) {
    tr.apply(node.take_actions());
    tr.apply_netdb(node.take_netdb_actions());
    for e in node.take_events() {
        shared.events.push(event_json(&e));
    }
}

/// Logs a failed step; true when the node must stop (`Crashed`).
fn step_failed(r: Result<(), NodeError>, shared: &Shared) -> bool {
    let Err(e) = r else {
        return false;
    };
    if let Ok(mut s) = shared.status.lock() {
        s.step_errors += 1;
    }
    match e {
        NodeError::Crashed(p) => {
            tracing::error!(?p, "node crashed");
            shared.set(NodeState::Failed, Some(format!("crashed at {p:?}")));
            true
        }
        e => {
            tracing::warn!(error = %e, "node step failed");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PC11: what `info` shows of the way to a contact, and that nobody is
    /// named in it once the node has stopped (the profile is locked).
    #[test]
    fn pc11_info_shows_the_ways() {
        let v = ways_json(&[WayView {
            npub: [7; 32],
            answers: 40,
            half_ms: Some(900),
            most_ms: Some(1_500),
            longest_ms: Some(21_000),
            sent: 50,
            again: 6,
            twice: 2,
            asked: 3,
        }]);
        assert_eq!(
            v,
            json!([{
                "npub": crate::node_api::npub_str(&[7; 32]),
                "answers": 40, "half_ms": 900, "most_ms": 1_500, "longest_ms": 21_000,
                "sent": 50, "again": 6, "lost": 4, "asked": 3,
            }])
        );
        assert_eq!(ways_json(&[]), json!([]));
        for end in [NodeState::Stopped, NodeState::Failed] {
            let shared = Shared {
                status: Mutex::new(Status {
                    state: NodeState::Running,
                    detail: None,
                    npub: None,
                    started_at: None,
                    starts: 1,
                    step_errors: 0,
                    stats: None,
                    counters: BTreeMap::new(),
                    ways: Some(WaysReader::default()),
                }),
                events: Arc::new(EventLog::new()),
            };
            shared.set(end, None);
            assert!(shared.status.lock().expect("status").ways.is_none());
        }
    }

    /// NU4: ids from 1, `since`, `limit`, the window of EVENT_LOG_CAP and
    /// `gap` once older events were dropped.
    #[test]
    fn event_log_window() {
        let log = EventLog::new();
        assert_eq!(log.run.len(), 16);
        assert_eq!(log.last(), 0);
        assert_eq!(log.since(0, 10), (vec![], false));
        for i in 0..5 {
            log.push(json!({ "type": "t", "n": i }));
        }
        assert_eq!(log.last(), 5);
        let (e, gap) = log.since(0, 10);
        assert!(!gap);
        let ids: Vec<u64> = e.iter().filter_map(|v| v["id"].as_u64()).collect();
        assert_eq!(ids, [1, 2, 3, 4, 5]);
        assert!(
            e.iter()
                .all(|v| v["at"].as_u64().is_some() && v["type"] == "t")
        );
        let (e, _) = log.since(3, 10);
        assert_eq!(e.len(), 2);
        assert_eq!(log.since(1, 2).0.len(), 2);
        assert_eq!(log.since(5, 10).0.len(), 0);
        for i in 0..EVENT_LOG_CAP {
            log.push(json!({ "type": "u", "n": i }));
        }
        let last = log.last();
        assert_eq!(last, 5 + EVENT_LOG_CAP as u64);
        let (e, gap) = log.since(0, EVENT_LOG_CAP + 10);
        assert!(gap, "events 1 … 5 were dropped");
        assert_eq!(e.len(), EVENT_LOG_CAP);
        assert_eq!(e[0]["id"], 6);
        let (_, gap) = log.since(5, 1);
        assert!(!gap, "nothing after 5 was dropped");
        let (_, gap) = log.since(last, 1);
        assert!(!gap);
        assert_ne!(EventLog::new().run, log.run);
    }
}

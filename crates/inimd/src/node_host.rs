//! The node and the transport inside `inimd` (Phase 4 WP5b; design:
//! `docs/plans/p4-node-host.md`).
//!
//! One thread owns the [`Node`] (synchronous SQLCipher work never runs on
//! the async workers) and its [`Transport`]. It waits for the next owner
//! request, transport event or node timer, runs it, then hands the node's
//! actions to the transport (those of the request box, A8 and A9, too): the
//! driver of ADR-025, the same as the stand tests'
//! (`stand_support::Profile`). The node writes its events into the
//! [`EventLog`] itself; what else is written there is written here.
//!
//! The node runs while the profile is unlocked and has an identity, and only
//! when inimd has a router (its own, `--router`, or one it is attached to).
//! It is stopped before the profile locks: the keys it holds leave memory
//! with it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use inim_core::{NodeKeys, ProfilePaths};
use inim_ipc::RpcError;
use inim_node::{LANE_IDLE_S, Node, NodeError, NodeOptions, WayView, WaysReader};
use inim_transport::{Config, Output, StatsReader, Transport};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::agent_gate::Gate;
use crate::events::{self, EventLog, Owed, Stop};

/// How long a stop waits for the node thread to finish its current step.
pub const STOP_WAIT: Duration = Duration::from_secs(30);
/// How often old events are dropped.
const DROP_EVERY: Duration = Duration::from_secs(3600);
/// Until the next lot, when there is more of them.
const DROP_ON: Duration = Duration::from_secs(1);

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
    /// Everything the last run did has its event, or a `resync` stands for it.
    told: AtomicBool,
}

impl Shared {
    fn set(&self, state: NodeState, detail: Option<String>) {
        if let Ok(mut s) = self.status.lock() {
            s.state = state;
            s.detail = detail;
            s.ways = None;
        }
    }

    /// The node failed: whoever looks and whoever waits hears of it.
    fn failed(&self, detail: String) {
        self.set(NodeState::Failed, Some(detail.clone()));
        self.events.failed(&detail);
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
    /// Calls of agents that were cut off are finished when the node is there.
    gate: Gate,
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
    pub fn new(net: NetConfig, paths: ProfilePaths, gate: Gate) -> NodeHost {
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
                events: gate.events.clone(),
                told: AtomicBool::new(true),
            }),
            gate,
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
            "transport": s.stats.as_ref().map(StatsReader::read).unwrap_or_default(),
            "counters": s.counters,
            "ways": ways_json(&s.ways.as_ref().map(WaysReader::read).unwrap_or_default()),
        })
    }

    /// Waits, up to ten seconds, until the thread of a node that has failed is
    /// gone. It says that it failed a moment before that; whoever asks in
    /// between would find it still there, not start another one and hear of the
    /// old failure once more, though what was the matter has been put right
    /// (EL14, CI run 51820226021).
    pub async fn ended(&self) {
        for _ in 0..1_000 {
            if self.state() != NodeState::Failed || !self.is_up() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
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
            look_at_files: true,
            // the transport does not carry them yet (E13.3)
            streams: false,
            event_row: Some(events::rows()),
        };
        drop(keys);
        let cfg = Config {
            i2cp: self.net.i2cp.clone(),
            control: self.net.control.clone(),
            session_options: self.net.session_options.clone(),
        };
        let (shared, gate) = (self.shared.clone(), self.gate.clone());
        let spawned = std::thread::Builder::new()
            .name("inim-node".into())
            .spawn(move || node_thread(opts, cfg, rx, shared, gate, rt));
        match spawned {
            Ok(thread) => *running = Some(Running { tx, thread }),
            Err(e) => self
                .shared
                .set(NodeState::Failed, Some(format!("node thread: {e}"))),
        }
    }

    /// Stops the node (if up) and waits until its thread ended: the node and
    /// the transport are dropped (their Destinations close, the databases
    /// close, the keys are zeroized). The caller tells it
    /// ([`EventLog::stopped`]).
    pub async fn stop(&self, reason: &'static str) -> Option<Stop> {
        let r = self.running.lock().ok().and_then(|mut g| g.take())?;
        let _ = r.tx.send(Cmd::Stop);
        drop(r.tx);
        let joined = tokio::task::spawn_blocking(move || r.thread.join());
        match tokio::time::timeout(STOP_WAIT, joined).await {
            Ok(_) => {
                let failed = self.state() == NodeState::Failed;
                if !failed {
                    self.shared.set(NodeState::Stopped, None);
                }
                tracing::info!(reason, "node stopped");
                Some(Stop {
                    reason,
                    clean: !failed && self.shared.told.load(Ordering::SeqCst),
                })
            }
            Err(_) => {
                tracing::error!("node thread did not stop in {} s", STOP_WAIT.as_secs());
                self.shared
                    .set(NodeState::Failed, Some("did not stop".into()));
                None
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
        self.shared.why_not()
    }
}

impl Shared {
    /// Why there is no node to ask.
    fn why_not(&self) -> RpcError {
        let s = self.status.lock();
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
            self.shared.failed("the node thread panicked".into());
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
    gate: Gate,
    rt: tokio::runtime::Handle,
) {
    let mut guard = ExitGuard {
        shared: shared.clone(),
        clean: false,
    };
    shared.events.run_begins();
    // before the node goes on with what the last run left in the middle
    gate.settle();
    let opened = Node::open(&opts, now_ms());
    drop(opts);
    let mut node = match opened {
        Ok(n) => n,
        Err(e) => {
            let detail = format!("open: {e}");
            tracing::error!(error = %e, "node did not open");
            shared.failed(detail.clone());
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
    shared.events.started(&npub);
    gate.finish_approvals(&mut node, now_ms());
    tracing::info!("node running");

    let mut owed = Owed::default();
    let mut drop_at = Instant::now();
    'run: loop {
        if flush(&mut node, &tr, &shared, &mut owed) {
            gate.settle();
        }
        let now = Instant::now();
        owed.pay(now, |why| shared.events.read_again(why));
        if drop_at <= now {
            let more = shared.events.drop_old();
            gate.tidy_approvals(now_ms());
            drop_at = now + if more { DROP_ON } else { DROP_EVERY };
        }
        // the node's counters as of this pass (a small map; `info.node`
        // reads them without waking the node)
        if let Ok(mut s) = shared.status.lock()
            && s.counters != *node.stats()
        {
            s.counters = node.stats().clone();
        }
        let own = owed.when(now).map_or(drop_at, |t| t.min(drop_at));
        let wait = node
            .next_wake()
            .map(|t| Duration::from_millis(t.saturating_sub(now_ms())))
            .map_or(own - now, |w| w.min(own - now));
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
                // before it changes who is a contact, and by what
                gate.settle();
                let r = job(&mut node, now_ms());
                let code = r.as_ref().err().and_then(|e| e.app_code());
                let failed = matches!(code, Some("storage" | "engine" | "node_failed"));
                if failed {
                    owed.note(NODE_ERROR);
                }
                // it may have met a damaged database: whoever asked is told
                // that, and nobody is asked again
                let dead = if failed {
                    let e = NodeError::Db(code.unwrap_or_default().to_owned());
                    node.step_failed(&e, now_ms()).err()
                } else {
                    None
                };
                let _ = reply.send(match &dead {
                    Some(d) => Err(RpcError::app("node_failed", d.to_string())),
                    None => r,
                });
                if let Some(d) = dead {
                    stopped_by(&d, &shared);
                    break 'run;
                }
            }
            Wake::Output(Some(o)) => {
                let r = on_output(&mut node, o);
                if step_failed(r, &mut node, &shared, &mut owed) {
                    break 'run;
                }
            }
            Wake::Output(None) => {
                shared.failed("the transport stopped".into());
                break 'run;
            }
            Wake::Timer => {}
        }
        while let Some(o) = tr.try_output() {
            let r = on_output(&mut node, o);
            if step_failed(r, &mut node, &shared, &mut owed) {
                break 'run;
            }
        }
        if node.next_wake().is_some_and(|t| t <= now_ms()) {
            let r = node.on_tick(now_ms());
            if step_failed(r, &mut node, &shared, &mut owed) {
                break 'run;
            }
        }
    }
    // Nothing more is handed to the transport: dropping it closes every
    // Destination's session; dropping the node closes its databases.
    let told = owed.settle(|why| shared.events.read_again(why));
    shared.told.store(told, Ordering::SeqCst);
    shared.events.notify.notify_waiters();
    rx.close();
    while let Ok(c) = rx.try_recv() {
        if let Cmd::Job(_, reply) = c {
            let _ = reply.send(Err(shared.why_not()));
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

/// One round's output: actions to the transport; its events are in the log
/// already, and who waits for them is woken. Whether there were any.
fn flush(node: &mut Node, tr: &Transport, shared: &Shared, owed: &mut Owed) -> bool {
    tr.apply(node.take_actions());
    tr.apply_netdb(node.take_netdb_actions());
    let told = node.take_numbered_events();
    let lost = told.iter().filter(|t| t.seq.is_none()).count();
    if lost > 0 {
        tracing::error!(lost, "events of the node are not written");
        owed.note(NOT_WRITTEN);
    }
    if !told.is_empty() {
        shared.events.notify.notify_waiters();
    }
    !told.is_empty()
}

/// Why `resync` may be owed: a step of the node ended in the middle, or an
/// event was not written.
const NODE_ERROR: &str = "node_error";
const NOT_WRITTEN: &str = "not_written";

/// The node cannot go on, and why is what `info`, the event `node.failed` and
/// every call say.
fn stopped_by(e: &NodeError, shared: &Shared) {
    tracing::error!(error = %e, "the node stops");
    shared.failed(e.to_string());
}

/// Logs a failed step; true when the node must stop: it crashed, or one of its
/// databases is damaged (Phase 5 patch P5.5): what it had to send stays here.
fn step_failed(
    r: Result<(), NodeError>,
    node: &mut Node,
    shared: &Shared,
    owed: &mut Owed,
) -> bool {
    let Err(e) = r else {
        return false;
    };
    // what it wrote before it failed was not told
    owed.note(NODE_ERROR);
    if let Ok(mut s) = shared.status.lock() {
        s.step_errors += 1;
    }
    match e {
        NodeError::Crashed(p) => {
            tracing::error!(?p, "node crashed");
            shared.failed(format!("crashed at {p:?}"));
            true
        }
        e => {
            tracing::warn!(error = %e, "node step failed");
            match node.step_failed(&e, now_ms()) {
                Ok(()) => false,
                Err(d) => {
                    stopped_by(&d, shared);
                    true
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// OW4: whose a new conversation is, is found out on the node's thread before
    /// anything can change it, and nobody has to ask: before the node goes on
    /// after a restart, before a call, and after a step that told something.
    #[tokio::test(flavor = "multi_thread")]
    async fn ow4_the_thread_looks() {
        let t = tempfile::tempdir().expect("tmp");
        let mut core = crate::world::new_profile(&t.path().join("alice"));
        let (keys, paths) = (core.node_keys().expect("keys"), core.paths().clone());
        let d = crate::server::Daemon::with_core(core, false);
        let net = NetConfig {
            i2cp: t.path().join("none"),
            control: t.path().join("none"),
            session_options: BTreeMap::new(),
            lane_keys: inim_node::LANE_KEYS,
            mode: "attached",
        };
        // a conversation, as a step of the node leaves it
        let there_is = |group: u8| {
            let c = d.core.lock().expect("core");
            let sql = "INSERT INTO conversation (group_id, npub, since) VALUES (?1, ?2, 1)";
            let row = (vec![group], vec![group; 32]);
            let conn = c.for_agents().expect("db");
            conn.execute(sql, row).expect("a conversation");
        };
        let decided = async |group: u8| {
            for _ in 0..3_000 {
                let there = {
                    let c = d.core.lock().expect("core");
                    let sql = "SELECT count(*) FROM conversation_origin WHERE group_id = ?1";
                    let conn = c.for_agents().expect("db");
                    let n = conn.query_row(sql, [vec![group]], |r| r.get::<_, i64>(0));
                    n.expect("sql") == 1
                };
                if there {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            false
        };
        there_is(1);
        let host = NodeHost::new(net, paths, Gate::new(&d));
        host.start(keys, tokio::runtime::Handle::current());
        assert!(decided(1).await, "after a restart");
        while host.state() == NodeState::Starting {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        there_is(2);
        host.call(Box::new(|_, _| Ok(Value::Null)))
            .await
            .expect("the node runs");
        assert!(decided(2).await, "before a call");
        // it tells of itself that the invitation has ended
        let ends = inim_node::InviteOptions {
            lifetime_s: 1,
            auto_accept: false,
            name: None,
        };
        host.call(Box::new(move |n, now| {
            n.create_invitation(&ends, now)
                .map_err(crate::node_api::node_err)?;
            Ok(Value::Null)
        }))
        .await
        .expect("an invitation");
        there_is(3);
        assert!(decided(3).await, "after a step that told something");
        host.stop("test").await.expect("stopped");
    }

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
        let t = tempfile::tempdir().expect("tmp");
        let events = &crate::server::Daemon::for_tests(t.path(), None, false).events;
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
                events: events.clone(),
                told: AtomicBool::new(true),
            };
            shared.set(end, None);
            assert!(shared.status.lock().expect("status").ways.is_none());
        }
    }

    /// DS6 (Phase 5 patch P5.5), under a node that runs: whoever's call meets a
    /// damaged database is told that, and the node stops.
    #[tokio::test(flavor = "multi_thread")]
    async fn ds6_a_call_that_meets_it() {
        let t = tempfile::tempdir().expect("tmp");
        let d = crate::server::Daemon::for_tests(t.path(), None, true);
        let engine_db = {
            let mut core = d.core.lock().expect("core");
            core.generate_identity().expect("identity");
            core.paths().engine_db()
        };
        d.reconcile_node().await;
        let call = |r: Result<Value, RpcError>| {
            crate::server::node_call(&d, Box::new(move |_, _| r.clone()))
        };
        // an error of a database that is whole: the node goes on
        let r = call(Err(RpcError::app("storage", "a full disk"))).await;
        let e = r.expect_err("as the job says");
        assert_eq!(
            (e.app_code(), &*e.message),
            (Some("storage"), "a full disk")
        );
        assert_eq!(call(Ok(json!(1))).await.expect("it runs"), json!(1));
        let host = d.node.as_ref().expect("node");
        host.stop("test").await;
        d.reconcile_node().await;
        call(Ok(json!(1))).await.expect("it runs");
        let len = std::fs::metadata(&engine_db).expect("file").len();
        std::fs::write(&engine_db, vec![0x55; len as usize]).expect("write");
        for _ in 0..2 {
            // the call that meets it, and one after it
            let r = call(Err(RpcError::app("engine", "x"))).await;
            let e = r.expect_err("damaged");
            assert_eq!(e.app_code(), Some("node_failed"));
            assert!(e.message.contains("engine database is damaged"), "{e:?}");
        }
        host.ended().await;
        assert_eq!(host.state(), NodeState::Failed);
    }
}

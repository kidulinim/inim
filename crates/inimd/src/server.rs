//! IPC server: accept loop, per-connection authentication, dispatch to the
//! core on blocking threads (spec §4: OpenMLS/MDK storage is synchronous, so
//! database work never runs on the async workers).

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use inim_core::{
    Core, CoreError, InitRequest, InitUnlock, Key32, LockReason, SecretString, StateName,
    UnlockSecret,
};
use inim_ipc::{
    API_VERSION, DescribeParams, ExportIdentityParams, HelloParams, ImportIdentityParams,
    InitializeParams, MAX_LINE, NoCall, NoParams, Request, RpcError, UnlockParams, parse_params,
    response_line, schema, token_eq,
};
use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Interest};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use zeroize::Zeroizing;

use crate::agent_gate::{self, Gate};
use crate::agents::{self, AgentConn, Agents};
use crate::events::{self, EventLog, Stop};
use crate::lists;
use crate::node_host::NodeHost;

/// Concurrent connections of the owner's clients; agents have their own
/// ([`agents::MAX_CONNECTIONS`]).
const MAX_CONNECTIONS: usize = 32;
/// How long a connection may say nothing before its `hello`.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest a single request holds the idle lock off: one that hangs must
/// not keep the profile unlocked for good.
const SERVING_MAX: Duration = Duration::from_secs(600);

#[derive(Debug)]
pub struct Daemon {
    pub core: Arc<Mutex<Core>>,
    pub token: Zeroizing<String>,
    pub profile_dir: PathBuf,
    pub shutdown_tx: watch::Sender<bool>,
    /// The router, when inimd runs one (`--router`).
    pub router: Option<Arc<crate::router::Router>>,
    /// What the user says of transit, for that router.
    pub transit: Arc<crate::transit::Keeper>,
    /// Turned true when the profile is initialized: the router may start.
    pub router_go: watch::Sender<bool>,
    /// The node, when inimd has a router (its own or an attached one).
    pub node: Option<Arc<NodeHost>>,
    /// The log of events (`wait_events`).
    pub events: Arc<EventLog>,
    /// Held while the node starts or stops together with a core change, so
    /// the node never runs while the profile is locked.
    pub life: tokio::sync::Mutex<()>,
    /// Node requests of the owner being served ([`Serving`]): the idle lock
    /// waits.
    pub serving: AtomicUsize,
    /// Agents: their rights, connections and limits (ADR-015).
    pub agents: Arc<Agents>,
}

/// A node request being served: until it is answered the profile is in use.
struct Serving(Arc<Daemon>);

impl Serving {
    fn new(d: &Arc<Daemon>) -> Serving {
        d.serving.fetch_add(1, Ordering::SeqCst);
        Serving(d.clone())
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.0.serving.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Daemon {
    pub fn request_shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    /// Starts the node when the profile is unlocked and has an identity (and
    /// inimd has a router). Errors (locked, no identity) leave it stopped.
    pub async fn reconcile_node(self: &Arc<Self>) {
        let Some(node) = self.node.clone() else {
            return;
        };
        let _life = self.life.lock().await;
        node.ended().await;
        if node.is_up() {
            return;
        }
        match with_core_t(self, |c| c.node_keys()).await {
            Ok(keys) => node.start(keys, tokio::runtime::Handle::current()),
            Err(e) => tracing::debug!(code = ?e.app_code(), "node not started"),
        }
    }

    /// Stops the node, if there is one and it runs; to be told with the core
    /// in hand. Under `life`.
    pub async fn stop_node(&self, reason: &'static str) -> Option<Stop> {
        match &self.node {
            Some(node) => node.stop(reason).await,
            None => None,
        }
    }

    /// Stops the node, then locks the core (`reason`), both under `life`.
    pub async fn lock_with_node(self: &Arc<Self>, reason: LockReason) -> Result<Value, RpcError> {
        let _life = self.life.lock().await;
        let stop = self
            .stop_node(match reason {
                LockReason::Explicit => "lock",
                LockReason::Idle => "idle_lock",
                LockReason::Shutdown => "shutdown",
            })
            .await;
        let (agents, events) = (self.agents.clone(), self.events.clone());
        let r = with_core(self, move |c| {
            if let Some(stop) = stop {
                events.stopped(c, &stop);
            }
            agents.clear();
            c.lock(reason)
        })
        .await;
        // agents that wait for events hear of it
        self.events.notify.notify_waiters();
        r
    }
}

pub fn core_err(e: CoreError) -> RpcError {
    if let CoreError::Refused(reason) = e {
        return RpcError::refused(reason);
    }
    let mut r = RpcError::app(e.code(), e.to_string());
    if let (CoreError::RateLimited { retry_after_s }, Some(d)) = (&e, r.data.as_mut()) {
        d.retry_after_s = Some(*retry_after_s);
    }
    r
}

/// Runs `f` on a blocking thread with the core locked. A poisoned core
/// mutex (a panic inside a core operation) stops the daemon: fail closed.
pub async fn with_core<T, F>(d: &Arc<Daemon>, f: F) -> Result<Value, RpcError>
where
    F: FnOnce(&mut Core) -> Result<T, CoreError> + Send + 'static,
    T: Serialize + Send + 'static,
{
    let v = with_core_t(d, f).await?;
    serde_json::to_value(v).map_err(|e| RpcError::app("internal", e.to_string()))
}

/// [`with_core`] returning the value itself.
pub async fn with_core_t<T, F>(d: &Arc<Daemon>, f: F) -> Result<T, RpcError>
where
    F: FnOnce(&mut Core) -> Result<T, CoreError> + Send + 'static,
    T: Send + 'static,
{
    let core = d.core.clone();
    let joined = tokio::task::spawn_blocking(move || {
        let mut g = match core.lock() {
            Ok(g) => g,
            Err(_) => return Err(Err(RpcError::app("internal", "core state poisoned"))),
        };
        // whoever hears that it is locked hears why, if there is a reason
        Ok(f(&mut g).map_err(|e| match (e, g.not_opened()) {
            (e @ CoreError::Locked, Some(why)) => RpcError::app(
                e.code(),
                format!("{e}, and it does not open: {}", why.detail),
            ),
            (e, _) => core_err(e),
        }))
    })
    .await;
    match joined {
        Ok(Ok(Ok(v))) => Ok(v),
        Ok(Ok(Err(e))) => Err(e),
        Ok(Err(poisoned)) => {
            tracing::error!("core mutex poisoned; stopping");
            d.request_shutdown();
            poisoned
        }
        // inimd is ending and has not begun with this. The connection ends with
        // it; an answer would say that something had failed.
        Err(join) if join.is_cancelled() => std::future::pending().await,
        Err(join) => {
            tracing::error!(error = %join, "core task failed; stopping");
            d.request_shutdown();
            Err(RpcError::app("internal", "core task failed"))
        }
    }
}

/// The `transport` and `transit` sections of `info` are the daemon's: the core
/// has no router. `transit.applied` is true when the router has it as shown.
fn transport_info(d: &Daemon, v: &mut Value) {
    v["transit"] = d.transit.json(d.router.as_deref());
    let Some(r) = &d.router else {
        v["transport"] = json!({
            "status": "not_configured",
            "detail": "inimd was started without --router: no I2P router, no network",
        });
        return;
    };
    v["transport"] = r.info_json();
}

/// The `node` section of `info`; `events`: where the log ends.
fn node_info(d: &Daemon, events: Value, v: &mut Value) {
    v["node"] = match &d.node {
        Some(n) => n.info_json(),
        None => json!({
            "state": "not_configured",
            "detail": "no router: start inimd with --router (or --router-i2cp/--router-control)",
        }),
    };
    v["node"]["events"] = events;
}

pub fn no_router() -> RpcError {
    RpcError::app(
        "no_router",
        "inimd has no router (start it with --router): no node, no network",
    )
}

/// Starts the node if it is not up; an error when the profile is locked or
/// has no identity.
pub async fn ensure_node(d: &Arc<Daemon>, node: &Arc<NodeHost>) -> Result<(), RpcError> {
    node.ended().await;
    if !node.is_up() {
        let _life = d.life.lock().await;
        if !node.is_up() {
            let keys = with_core_t(d, |c| c.node_keys()).await?;
            node.start(keys, tokio::runtime::Handle::current());
        }
    }
    Ok(())
}

/// A node method of the owner: the node must be there (it starts if the
/// profile is unlocked with an identity). The call is owner activity from its
/// start to its answer: the first one waits while the node opens, and a lock
/// timeout shorter than that must not cut it off. An agent's call is none of
/// this ([`agents::call`]).
pub async fn node_call(d: &Arc<Daemon>, job: crate::node_host::Job) -> Result<Value, RpcError> {
    let Some(node) = d.node.clone() else {
        return Err(no_router());
    };
    let serving = Serving::new(d);
    touch(d).await?;
    let answer = async {
        ensure_node(d, &node).await?;
        node.call(job).await
    };
    tokio::pin!(answer);
    let Ok(r) = tokio::time::timeout(SERVING_MAX, &mut answer).await else {
        drop(serving);
        return answer.await;
    };
    // the idle time runs from the answer
    touch(d).await?;
    drop(serving);
    r
}

/// Owner activity for the idle lock.
async fn touch(d: &Arc<Daemon>) -> Result<(), RpcError> {
    with_core_t(d, |c| {
        c.touch();
        Ok(())
    })
    .await
}

fn hello_result(d: &Daemon, core: &Core) -> Value {
    let info = core.info();
    json!({
        "api_version": API_VERSION,
        "daemon_version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
        "profile": { "path": d.profile_dir, "id": info.profile.id },
        "state": info.state,
    })
}

/// `describe`: the same for the owner and for agents.
pub fn describe(raw: Option<&RawValue>) -> Result<Value, RpcError> {
    let p: DescribeParams = parse_params(raw)?;
    match p.methods {
        None => Ok(schema::document().clone()),
        Some(names) => schema::of_methods(&names)
            .map_err(|n| RpcError::invalid_params(format!("there is no method {n:?}"))),
    }
}

/// Writes a call of the owner to the node down, if it is one of those that
/// are.
async fn audit_owner(
    d: &Arc<Daemon>,
    method: &str,
    raw: Option<&RawValue>,
    r: &Result<Value, RpcError>,
) {
    let Some((outcome, detail)) = agent_gate::owner_row(method, raw, r) else {
        return;
    };
    let action = method.to_owned();
    let done = with_core_t(d, move |c| {
        inim_core::audit::record(
            c.for_owner()?,
            inim_core::core::now_unix(),
            &action,
            outcome,
            Some(detail),
        )
    })
    .await;
    if let Err(e) = done {
        tracing::error!(method, error = %e, "not in the audit log");
    }
}

/// A call of the owner.
async fn dispatch(
    d: &Arc<Daemon>,
    method: &str,
    params: Option<Box<RawValue>>,
) -> Result<Value, RpcError> {
    let raw = params.as_deref();
    if let Some(job) = Gate::new(d).owner_job(method, raw) {
        let r = node_call(d, job?).await;
        audit_owner(d, method, raw, &r).await;
        return r;
    }
    if let Some(r) = agents::owner_method(d, method, raw).await {
        return r;
    }
    if let Some(r) = crate::transit::method(d, method, raw).await {
        return r;
    }
    match method {
        "describe" => describe(raw),
        "info" => {
            let _: NoParams = parse_params(raw)?;
            let (reg, log) = (d.agents.clone(), d.events.clone());
            let (info, events) = with_core_t(d, move |c| {
                if !reg.is_loaded()
                    && c.state() == StateName::Unlocked
                    && let Err(e) = reg.load(c)
                {
                    tracing::error!(error = %e, "the agents cannot be read");
                }
                Ok((c.info(), log.place(c)))
            })
            .await?;
            let mut v =
                serde_json::to_value(info).map_err(|e| RpcError::app("internal", e.to_string()))?;
            transport_info(d, &mut v);
            node_info(d, events, &mut v);
            v["agents"] = d.agents.info_json();
            Ok(v)
        }
        "initialize" => {
            let mut p: InitializeParams = parse_params(raw)?;
            let unlock = match p.mode.as_str() {
                "passphrase" => InitUnlock::Passphrase(SecretString::new(
                    p.passphrase
                        .take()
                        .ok_or_else(|| RpcError::invalid_params("passphrase required"))?,
                )),
                "keyfile" | "fd" => {
                    let path = PathBuf::from(
                        p.keyfile
                            .take()
                            .ok_or_else(|| RpcError::invalid_params("keyfile path required"))?,
                    );
                    if p.mode == "keyfile" {
                        InitUnlock::KeyFile(path)
                    } else {
                        InitUnlock::Fd(path)
                    }
                }
                other => {
                    return Err(RpcError::invalid_params(format!(
                        "mode {other:?}: expected passphrase, keyfile or fd"
                    )));
                }
            };
            let req = InitRequest {
                unlock,
                lock_timeout_s: p.lock_timeout_s,
            };
            drop(p);
            let v = with_core(d, move |c| c.initialize(req)).await?;
            d.router_go.send_replace(true);
            Ok(v)
        }
        "unlock" => {
            let mut p: UnlockParams = parse_params(raw)?;
            let secret = match (p.passphrase.take(), p.key_material.take()) {
                (Some(pw), None) => UnlockSecret::Passphrase(SecretString::new(pw)),
                (None, Some(km)) => {
                    let km = Zeroizing::new(km);
                    let kek: Key32 =
                        inim_core::keystore::parse_kek(km.as_bytes()).map_err(core_err)?;
                    UnlockSecret::Kek(kek)
                }
                (None, None) => UnlockSecret::KeyFileFromHeader,
                (Some(a), Some(b)) => {
                    drop((Zeroizing::new(a), Zeroizing::new(b)));
                    return Err(RpcError::invalid_params(
                        "give either passphrase or key_material, not both",
                    ));
                }
            };
            drop(p);
            let v = with_core(d, move |c| c.unlock(secret)).await?;
            d.reconcile_node().await;
            Ok(v)
        }
        "lock" => {
            let _: NoParams = parse_params(raw)?;
            d.lock_with_node(LockReason::Explicit).await
        }
        "generate_identity" => {
            let _: NoParams = parse_params(raw)?;
            let v = with_core(d, |c| c.generate_identity()).await?;
            d.reconcile_node().await;
            Ok(v)
        }
        "import_identity" => {
            let mut p: ImportIdentityParams = parse_params(raw)?;
            let nsec = SecretString::new(std::mem::take(&mut p.nsec));
            drop(p);
            let v = with_core(d, move |c| c.import_identity(nsec)).await?;
            d.reconcile_node().await;
            Ok(v)
        }
        "wait_events" => events::wait(d, None, parse_params(raw)?).await,
        "export_identity" => {
            let p: ExportIdentityParams = parse_params(raw)?;
            with_core(d, move |c| {
                let nsec = c.export_identity(p.confirm)?;
                Ok(json!({ "nsec": nsec.expose() }))
            })
            .await
        }
        "get_own_profile" => {
            let _: NoParams = parse_params(raw)?;
            with_core(d, |c| Ok(json!({ "identity": c.own_identity()? }))).await
        }
        "list_audit_log" => audit_log(d, params).await,
        "shutdown" => {
            let _: NoParams = parse_params(raw)?;
            Ok(json!({ "state": "stopping" }))
        }
        "hello" => Err(RpcError::invalid_request("already authenticated")),
        other => Err(RpcError::method_not_found(other)),
    }
}

/// `list_audit_log`, for the owner or an agent.
pub async fn audit_log(d: &Arc<Daemon>, params: Option<Box<RawValue>>) -> Result<Value, RpcError> {
    with_core_t(d, move |c| {
        Ok(lists::audit_log(c.for_agents()?, params.as_deref()))
    })
    .await?
}

async fn write_line(
    w: &mut tokio::net::unix::OwnedWriteHalf,
    id: &RawValue,
    r: Result<Value, RpcError>,
) -> std::io::Result<()> {
    let mut line = Zeroizing::new(response_line(id, r));
    if line.len() > MAX_LINE {
        // whoever reads it would give the connection up
        tracing::error!(bytes = line.len(), "an answer longer than a line");
        let e = RpcError::app("internal", "the answer is longer than a line");
        line = Zeroizing::new(response_line(id, Err(e)));
    }
    w.write_all(&line).await
}

/// Which socket a connection came in at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Door {
    /// `<profile>/inimd.sock`: programs of the daemon's own user; the owner
    /// token or an agent's.
    Owner,
    /// `--agent-socket`: whoever the file system lets in; agents' tokens only.
    Agents,
}

/// Who a connection is, once its `hello` was good.
enum Who {
    Owner,
    Agent(AgentConn),
}

/// Checks the first request of a connection. `slot` is what the connection
/// holds; an agent at the owner's socket gives it back and takes one of the
/// agents'.
async fn hello(
    d: &Arc<Daemon>,
    door: Door,
    req: &Request,
    slot: &mut Option<OwnedSemaphorePermit>,
) -> Result<(Value, Who), RpcError> {
    let mut p: HelloParams = match (req.method.as_str(), parse_params(req.params.as_deref())) {
        ("hello", Ok(p)) => p,
        _ => return Err(RpcError::unauthorized()),
    };
    if p.api_version.is_some_and(|v| v != API_VERSION) {
        return Err(RpcError::app(
            "unsupported",
            format!("this inimd speaks version {API_VERSION} of the API"),
        ));
    }
    if p.token.starts_with(inim_core::agents::TOKEN_PREFIX) {
        let token = std::mem::take(&mut p.token);
        let theirs = match door {
            Door::Agents => slot.take(),
            Door::Owner => None,
        };
        let (v, conn) = agents::hello(d, token, theirs).await?;
        *slot = None;
        return Ok((v, Who::Agent(conn)));
    }
    if !token_eq(&p.token, &d.token) {
        return Err(RpcError::unauthorized());
    }
    if door == Door::Agents {
        // A right one, in the wrong place: somebody carries a copy around.
        tracing::warn!("the owner token at the agent socket; refused");
        return Err(RpcError::unauthorized());
    }
    let (core, dd) = (d.core.clone(), d.clone());
    let joined =
        tokio::task::spawn_blocking(move || core.lock().map(|g| hello_result(&dd, &g)).ok()).await;
    if joined.as_ref().is_err_and(|e| e.is_cancelled()) {
        // as in `with_core_t`
        std::future::pending::<()>().await;
    }
    joined
        .ok()
        .flatten()
        .map(|v| (v, Who::Owner))
        .ok_or_else(|| RpcError::app("internal", "core unavailable"))
}

/// Waits for the end of an agent's token; never ends for anybody else.
async fn token_ended(who: &mut Option<Who>) {
    match who {
        Some(Who::Agent(c)) => {
            let _ = c.end.changed().await;
        }
        _ => std::future::pending().await,
    }
}

/// Writes an answer. A peer that does not read keeps its connection, but not
/// for more than a second after its token was revoked.
async fn answer(
    w: &mut tokio::net::unix::OwnedWriteHalf,
    id: &RawValue,
    r: Result<Value, RpcError>,
    who: &mut Option<Who>,
) -> bool {
    tokio::select! {
        r = write_line(w, id, r) => r.is_ok(),
        () = async {
            token_ended(who).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
        } => false,
    }
}

/// A method as the log names it: what is none stays out of it.
fn known(method: &str) -> &'static str {
    inim_ipc::method_spec(method).map_or("?", |m| m.name)
}

/// The agent's id for the log; nothing for the owner and before `hello`.
fn agent_of(who: &Option<Who>) -> String {
    match who {
        Some(Who::Agent(c)) => hex::encode(c.id),
        Some(Who::Owner) | None => String::new(),
    }
}

/// Returns when the program at the other end has gone, for a call that only
/// waits: what it brought would be nobody's, and until its time is over it
/// would hold a connection. Never, if the next call is there already.
async fn has_left(r: &mut BufReader<OwnedReadHalf>, w: &OwnedWriteHalf) {
    if matches!(r.fill_buf().await, Ok(more) if !more.is_empty()) {
        std::future::pending::<()>().await;
    }
    // It may only have said that it has nothing more to ask.
    while !matches!(w.ready(Interest::WRITABLE).await, Ok(r) if r.is_write_closed()) {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

async fn handle_conn(
    stream: UnixStream,
    d: Arc<Daemon>,
    mut shutdown: watch::Receiver<bool>,
    door: Door,
    slot: OwnedSemaphorePermit,
) {
    // At the owner's socket same-uid peers only; anything else is closed
    // without a byte (F-8 rule). At the agents' the file system has decided
    // (ADR-015 §2): the uid is only noted.
    let my_uid = rustix::process::geteuid().as_raw();
    let peer_uid = match stream.peer_cred() {
        Ok(c) => c.uid(),
        Err(e) => {
            tracing::warn!(error = %e, "IPC peer credentials unavailable; closed");
            return;
        }
    };
    if door == Door::Owner && peer_uid != my_uid {
        tracing::warn!(peer_uid, "IPC connection from another uid closed");
        return;
    }
    let mut slot = Some(slot);
    let (r, mut w) = stream.into_split();
    let mut r = BufReader::new(r);
    let mut who: Option<Who> = None;
    let hello_by = tokio::time::Instant::now() + HELLO_TIMEOUT;
    loop {
        let mut buf = Zeroizing::new(Vec::with_capacity(512));
        let mut limited = (&mut r).take(MAX_LINE as u64 + 1);
        let nobody = who.is_none();
        let n = tokio::select! {
            _ = shutdown.changed() => break,
            () = token_ended(&mut who) => break,
            () = tokio::time::sleep_until(hello_by), if nobody => {
                tracing::debug!(?door, "no hello in time; connection closed");
                break;
            }
            n = limited.read_until(b'\n', &mut buf) => n,
        };
        let n = match n {
            Ok(n) => n,
            Err(_) => break,
        };
        if n == 0 {
            break;
        }
        if buf.len() > MAX_LINE || buf.last() != Some(&b'\n') {
            let _ = write_line(
                &mut w,
                RawValue::NULL,
                Err(RpcError::invalid_request("line too long or not terminated")),
            )
            .await;
            break;
        }
        let req = match Request::read(&buf) {
            Ok(r) => r,
            Err(NoCall::Notification(method)) => {
                // Whoever has forgotten the `id` waits for ever: here is why.
                if door == Door::Owner || d.agents.may_be_logged() {
                    tracing::warn!(
                        method = known(&method),
                        agent = %agent_of(&who),
                        ?door,
                        "a call without an id: it is not carried out, and there is no answer"
                    );
                }
                continue;
            }
            Err(NoCall::Wrong(id, e)) => {
                if write_line(&mut w, &id, Err(e)).await.is_err() {
                    break;
                }
                continue;
            }
        };
        drop(buf);
        let id = req.id.clone();
        let started = Instant::now();
        let agent = match &who {
            None => {
                let (res, new) = match hello(&d, door, &req, &mut slot).await {
                    Ok((v, new)) => (schema::checked("hello", Ok(v)), Some(new)),
                    Err(e) => {
                        let code = e.app_code().unwrap_or("-");
                        match door {
                            Door::Owner => tracing::warn!(
                                code,
                                "IPC request without a valid hello; connection closed"
                            ),
                            // Who may connect there must not fill the disk.
                            Door::Agents => {
                                tracing::debug!(
                                    code,
                                    peer_uid,
                                    "no valid hello at the agent socket"
                                )
                            }
                        }
                        (Err(e), None)
                    }
                };
                if let Some(Who::Agent(c)) = &new {
                    tracing::debug!(agent = %hex::encode(c.id), ?door, peer_uid, "agent connected");
                }
                who = new;
                if write_line(&mut w, &id, res).await.is_err() || who.is_none() {
                    break;
                }
                continue;
            }
            Some(Who::Owner) => None,
            Some(Who::Agent(c)) => Some((c.id, c.end.clone())),
        };
        let method = req.method.clone();
        let answered = async {
            match agent {
                None => (dispatch(&d, &method, req.params).await, false),
                Some((agent, mut end)) => {
                    let a = tokio::select! {
                        biased;
                        // Revoked while it waited. A job the node has begun is
                        // finished all the same.
                        _ = end.changed() => agents::Answer {
                            result: Err(RpcError::unauthorized()),
                            end: true,
                        },
                        a = agents::call(&d, agent, &method, req.params) => a,
                    };
                    (a.result, a.end)
                }
            }
        };
        let (res, end) = tokio::select! {
            a = answered => a,
            () = has_left(&mut r, &w), if method == "wait_events" => break,
        };
        // Method name and outcome code only: never parameters or results.
        tracing::debug!(
            method = known(&method),
            agent = %agent_of(&who),
            ok = res.is_ok(),
            code = res.as_ref().err().and_then(|e| e.app_code()).unwrap_or("-"),
            ms = started.elapsed().as_millis() as u64,
            "ipc"
        );
        let res = schema::checked(&method, res);
        // the owner's alone: an agent's `shutdown` was refused
        let stop = method == "shutdown" && res.is_ok();
        if !answer(&mut w, &id, res, &mut who).await || end {
            break;
        }
        if stop {
            let _ = w.flush().await;
            d.request_shutdown();
            break;
        }
    }
}

/// Serves one socket. The owner's has slots of its own, so that agents
/// cannot shut the owner out.
pub async fn serve(
    listener: UnixListener,
    d: Arc<Daemon>,
    mut shutdown: watch::Receiver<bool>,
    door: Door,
) {
    let slots = match door {
        Door::Owner => Arc::new(Semaphore::new(MAX_CONNECTIONS)),
        Door::Agents => d.agents.slots.clone(),
    };
    loop {
        tokio::select! {
            _ = shutdown.changed() => break,
            acc = listener.accept() => {
                let (stream, _) = match acc {
                    Ok(x) => x,
                    Err(e) => {
                        tracing::warn!(error = %e, "accept failed");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                };
                let Ok(permit) = slots.clone().try_acquire_owned() else {
                    match door {
                        Door::Owner => tracing::warn!("too many IPC connections; refused"),
                        Door::Agents => tracing::debug!("too many connections of agents; refused"),
                    }
                    continue;
                };
                let dd = d.clone();
                let rx = shutdown.clone();
                tokio::spawn(handle_conn(stream, dd, rx, door, permit));
            }
        }
    }
}

/// Idle auto-lock (§9.3 lock timeout): the node stops first. Not while a node
/// request is being served.
pub async fn idle_lock_loop(d: Arc<Daemon>, mut shutdown: watch::Receiver<bool>) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            _ = shutdown.changed() => break,
            _ = tick.tick() => {
                if d.serving.load(Ordering::SeqCst) > 0 {
                    continue;
                }
                let due = with_core_t(&d, |c| Ok(c.idle_lock_in(Instant::now())))
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|left| left.is_zero());
                if !due {
                    continue;
                }
                let life = d.life.lock().await;
                let stop = d.stop_node("idle_lock").await;
                let (agents, events) = (d.agents.clone(), d.events.clone());
                let r = with_core_t(&d, move |c| {
                    if let Some(stop) = stop {
                        events.stopped(c, &stop);
                    }
                    let now = Instant::now();
                    if c.idle_lock_in(now).is_some_and(|left| left.is_zero()) {
                        agents.clear();
                    }
                    c.lock_if_idle(now)
                })
                .await;
                drop(life);
                d.events.notify.notify_waiters();
                match r {
                    Ok(Some(_)) => {}
                    // used again while the node stopped: unlocked, so the
                    // node runs
                    Ok(None) => d.reconcile_node().await,
                    Err(e) => tracing::error!(code = ?e.app_code(), "idle lock failed"),
                }
            }
        }
    }
}

#[cfg(test)]
impl Daemon {
    /// A daemon without sockets for the tests of this crate: a key-file
    /// profile under `tmp`, unlocked; `attached`: with a node whose router
    /// never answers.
    pub fn for_tests(
        tmp: &std::path::Path,
        lock_timeout_s: Option<u64>,
        attached: bool,
    ) -> Arc<Daemon> {
        let dir = tmp.join("p");
        inim_core::profile::ensure_private_dir(&dir).expect("dir");
        let paths = inim_core::ProfilePaths::new(&dir);
        let mut core = Core::open(paths, inim_core::CoreConfig::default()).expect("open");
        core.initialize(InitRequest {
            unlock: InitUnlock::KeyFile(tmp.join("p.kek")),
            lock_timeout_s,
        })
        .expect("initialize");
        Self::with_core(core, attached)
    }

    /// The same around the unlocked `core`.
    pub fn with_core(core: Core, attached: bool) -> Arc<Daemon> {
        let paths = core.paths().clone();
        let dir = paths.dir.clone();
        let core = Arc::new(Mutex::new(core));
        let events = Arc::new(EventLog::new(core.clone()));
        let agents = Arc::new(Agents::new(None));
        let headless = inim_core::PlatformKind::Headless;
        let transit = crate::transit::Keeper::open(paths.transit(), headless, false);
        let node = attached.then(|| {
            let net = crate::node_host::NetConfig {
                i2cp: dir.join("none-i2cp.sock"),
                control: dir.join("none-ctl.sock"),
                session_options: Default::default(),
                lane_keys: inim_node::LANE_KEYS,
                mode: "attached",
            };
            let gate = Gate::of(agents.clone(), core.clone(), events.clone(), None);
            Arc::new(NodeHost::new(net, paths, gate))
        });
        Arc::new(Daemon {
            core,
            token: Zeroizing::new(String::new()),
            profile_dir: dir,
            shutdown_tx: watch::channel(false).0,
            router: None,
            transit,
            router_go: watch::channel(false).0,
            node,
            events,
            life: tokio::sync::Mutex::new(()),
            serving: AtomicUsize::new(0),
            agents,
        })
    }

    /// A token with `capabilities`, all without a scope.
    pub fn agent_for_tests(&self, name: &str, capabilities: &[&str]) -> inim_core::agents::AgentId {
        use inim_core::agents::{NewAgent, NewRight, Scope, create};
        let right = |c: &&str| NewRight {
            capability: (*c).into(),
            scope: Scope::None,
            ask: false,
            npub: None,
            expires_at: None,
        };
        let new = NewAgent {
            name: name.into(),
            sends_per_min: 1,
            expires_at: u32::MAX.into(),
            rights: capabilities.iter().map(right).collect(),
        };
        let mut c = self.core.lock().expect("core");
        let (a, _) = create(c.for_owner().expect("db"), 1, &new).expect("agent");
        self.agents.load(&c).expect("load");
        a.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(d: &Daemon) -> StateName {
        d.core.lock().expect("core").state()
    }

    /// EL12: what inimd has not begun with when it ends has no answer: the
    /// connection ends with it. It said `internal` once, and `inim events
    /// --follow` took that for the end.
    #[test]
    fn el12_no_answer_from_one_that_ends() {
        let t = tempfile::tempdir().expect("tmp");
        let d = Daemon::for_tests(t.path(), None, false);
        let (tx, wrong) = std::sync::mpsc::channel();
        for _ in 0..300 {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .build()
                .expect("runtime");
            for _ in 0..4 {
                let (d, tx) = (d.clone(), tx.clone());
                rt.spawn(async move {
                    while with_core_t(&d, |_| Ok(())).await.is_ok() {}
                    let _ = tx.send(());
                });
            }
            std::thread::sleep(Duration::from_millis(2));
            drop(rt);
        }
        assert_eq!(wrong.try_iter().count(), 0);
        assert!(!*d.shutdown_tx.subscribe().borrow());
    }

    /// NU9: a node request being served holds the idle lock off however long
    /// it takes; the lock timeout runs from its answer.
    #[tokio::test]
    async fn nu9_idle_lock_waits_for_a_request() {
        let t = tempfile::tempdir().expect("tmp");
        let d = Daemon::for_tests(t.path(), Some(1), false);
        let request = Serving::new(&d);
        let idle = tokio::spawn(idle_lock_loop(d.clone(), d.shutdown_tx.subscribe()));
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert_eq!(state(&d), StateName::Unlocked, "locked under a request");

        // answered: activity, then idle
        let answer = Instant::now();
        touch(&d).await.expect("touch");
        drop(request);
        while state(&d) != StateName::Locked {
            assert!(
                answer.elapsed() < Duration::from_secs(60),
                "not locked after the answer"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(answer.elapsed() >= Duration::from_secs(1), "locked early");
        d.request_shutdown();
        idle.await.expect("idle loop");
    }

    /// AG16, the part inside inimd: the idle lock does not wait for the call
    /// of an agent, however long that takes.
    #[tokio::test(flavor = "multi_thread")]
    async fn ag16_the_lock_does_not_wait_for_an_agent() {
        let t = tempfile::tempdir().expect("tmp");
        let d = Daemon::for_tests(t.path(), Some(1), true);
        d.core
            .lock()
            .expect("core")
            .generate_identity()
            .expect("identity");
        let id = d.agent_for_tests("a", &["contacts.manage"]);
        d.reconcile_node().await;
        // The node's thread is busy for four seconds; the agent's call waits
        // behind that.
        let node = d.node.clone().expect("node");
        let busy = tokio::spawn(async move {
            node.call(Box::new(|_, _| {
                std::thread::sleep(Duration::from_secs(4));
                Ok(Value::Null)
            }))
            .await
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let dd = d.clone();
        let call =
            tokio::spawn(async move { agents::call(&dd, id, "contacts.list", None).await.result });
        let idle = tokio::spawn(idle_lock_loop(d.clone(), d.shutdown_tx.subscribe()));
        // whoever locks holds `life` from the stop of the node on
        while d.life.try_lock().is_ok() {
            assert!(!call.is_finished(), "the lock waited for the agent's call");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!busy.is_finished(), "the lock waited for the node");
        busy.await.expect("task").expect("four seconds");
        while state(&d) != StateName::Locked {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if let Err(e) = call.await.expect("task") {
            assert_eq!(e.app_code(), Some("locked"));
        }
        d.request_shutdown();
        idle.await.expect("idle loop");
    }

    /// SF18: no answer is longer than a line, whatever it would have been: who
    /// reads it could not go on after it.
    #[tokio::test]
    async fn sf18_a_line_has_an_end() {
        let (here, there) = UnixStream::pair().expect("pair");
        let (_, mut w) = here.into_split();
        let mut lines = BufReader::new(there).lines();
        let id = RawValue::from_string("7".into()).expect("id");
        for (bytes, fits) in [
            (MAX_LINE / 2, true),
            (MAX_LINE, false),
            (3 * MAX_LINE, false),
        ] {
            let text = "x".repeat(bytes);
            let read = tokio::spawn(async move {
                let line = lines.next_line().await.expect("read").expect("a line");
                (line, lines)
            });
            write_line(&mut w, &id, Ok(json!({ "text": text })))
                .await
                .expect("write");
            let (line, rest) = read.await.expect("task");
            lines = rest;
            assert!(line.len() < MAX_LINE);
            let v: Value = serde_json::from_str(&line).expect("json");
            assert_eq!(
                (&v["id"], v["error"].is_null()),
                (&json!(7), fits),
                "{bytes}"
            );
        }
    }
}

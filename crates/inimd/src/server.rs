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
    AuditParams, ERROR_CODES, ExportIdentityParams, HelloParams, ImportIdentityParams,
    IncomingRequest, InitializeParams, MAX_LINE, MAX_WAIT_MS, NoParams, RpcError, UnlockParams,
    WaitEventsParams, parse_params, response_line, token_eq,
};
use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use zeroize::Zeroizing;

use crate::agent_gate::{self, Gate};
use crate::agents::{self, AgentConn, Agents};
use crate::node_host::{EventLog, NodeHost};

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
    /// Turned true when the profile is initialized: the router may start.
    pub router_go: watch::Sender<bool>,
    /// The node, when inimd has a router (its own or an attached one).
    pub node: Option<Arc<NodeHost>>,
    /// The events of this run (`wait_events`).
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
        if node.is_up() {
            return;
        }
        match with_core_t(self, |c| c.node_keys()).await {
            Ok(keys) => node.start(keys, tokio::runtime::Handle::current()),
            Err(e) => tracing::debug!(code = ?e.app_code(), "node not started"),
        }
    }

    /// Stops the node, then locks the core (`reason`), both under `life`.
    pub async fn lock_with_node(self: &Arc<Self>, reason: LockReason) -> Result<Value, RpcError> {
        let _life = self.life.lock().await;
        if let Some(node) = &self.node {
            node.stop(match reason {
                LockReason::Explicit => "lock",
                LockReason::Idle => "idle_lock",
                LockReason::Shutdown => "shutdown",
            })
            .await;
        }
        let agents = self.agents.clone();
        let r = with_core(self, move |c| {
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
        Ok(f(&mut g))
    })
    .await;
    match joined {
        Ok(Ok(Ok(v))) => Ok(v),
        Ok(Ok(Err(e))) => Err(core_err(e)),
        Ok(Err(poisoned)) => {
            tracing::error!("core mutex poisoned; stopping");
            d.request_shutdown();
            poisoned
        }
        Err(join) => {
            tracing::error!(error = %join, "core task failed; stopping");
            d.request_shutdown();
            Err(RpcError::app("internal", "core task failed"))
        }
    }
}

/// The `transport` section of `info` is the daemon's: the core has no router.
/// `transit.applied` is true when the router reads back the policy shown.
fn transport_info(d: &Daemon, v: &mut Value) {
    let Some(r) = &d.router else {
        v["transport"] = json!({
            "status": "not_configured",
            "detail": "inimd was started without --router: no I2P router, no network",
        });
        return;
    };
    v["transport"] = r.info_json();
    if r.hidden() {
        // a hidden router relays nothing, whatever the platform's default is
        v["transit"]["enabled"] = json!(false);
        v["transit"]["source"] = json!("router-hidden");
    }
    if let Some(t) = r.transit() {
        let shown = &v["transit"];
        let same = shown["enabled"].as_bool() == Some(t.enabled)
            && shown["share_percent"].as_u64() == Some(t.share);
        v["transit"]["applied"] = json!(same);
    }
}

/// The `node` section of `info`.
fn node_info(d: &Daemon, v: &mut Value) {
    v["node"] = match &d.node {
        Some(n) => n.info_json(),
        None => json!({
            "state": "not_configured",
            "detail": "no router: start inimd with --router (or --router-i2cp/--router-control)",
            "events": { "run": d.events.run, "last": d.events.last() },
        }),
    };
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

/// `wait_events`: events after `since`, long-polling up to `timeout_ms`.
/// Not owner activity: an agent that only follows events does not keep the
/// profile unlocked.
async fn wait_events(d: &Arc<Daemon>, p: WaitEventsParams) -> Result<Value, RpcError> {
    let timeout = Duration::from_millis(p.timeout_ms.unwrap_or(0).min(MAX_WAIT_MS));
    let limit = p.limit.unwrap_or(500).clamp(1, 1000) as usize;
    let reset = p.run.as_deref().is_some_and(|r| r != d.events.run);
    let since = if reset { 0 } else { p.since };
    let deadline = Instant::now() + timeout;
    loop {
        let notified = d.events.notify.notified();
        let (events, gap) = d.events.since(since, limit);
        if !events.is_empty() || Instant::now() >= deadline {
            let next = events
                .last()
                .and_then(|e| e["id"].as_u64())
                .unwrap_or(since);
            return Ok(json!({
                "run": d.events.run,
                "reset": reset,
                "gap": gap,
                "events": events,
                "next": next,
            }));
        }
        let _ = tokio::time::timeout_at(deadline.into(), notified).await;
    }
}

fn hello_result(d: &Daemon, core: &Core) -> Value {
    let info = core.info();
    json!({
        "api_version": inim_ipc::API_VERSION,
        "daemon_version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
        "profile": { "path": d.profile_dir, "id": info.profile.id },
        "state": info.state,
    })
}

/// `describe`: the same for the owner and for agents.
pub fn describe(raw: Option<&RawValue>) -> Result<Value, RpcError> {
    let _: NoParams = parse_params(raw)?;
    Ok(json!({
        "api_version": inim_ipc::API_VERSION,
        "methods": inim_ipc::methods_json(),
        "error_codes": ERROR_CODES,
    }))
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
    match method {
        "describe" => describe(raw),
        "info" => {
            let _: NoParams = parse_params(raw)?;
            let reg = d.agents.clone();
            let mut v = with_core(d, move |c| {
                if !reg.is_loaded()
                    && c.state() == StateName::Unlocked
                    && let Err(e) = reg.load(c)
                {
                    tracing::error!(error = %e, "the agents cannot be read");
                }
                Ok(c.info())
            })
            .await?;
            transport_info(d, &mut v);
            node_info(d, &mut v);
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
        "wait_events" => {
            let p: WaitEventsParams = parse_params(raw)?;
            wait_events(d, p).await
        }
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
        "list_audit_log" => {
            let p: AuditParams = parse_params(raw)?;
            with_core(d, move |c| c.audit_recent(p.limit.unwrap_or(50))).await
        }
        "shutdown" => {
            let _: NoParams = parse_params(raw)?;
            Ok(json!({ "state": "stopping" }))
        }
        "hello" => Err(RpcError::invalid_request("already authenticated")),
        other => Err(RpcError::method_not_found(other)),
    }
}

async fn write_line(
    w: &mut tokio::net::unix::OwnedWriteHalf,
    id: &Value,
    r: Result<Value, RpcError>,
) -> std::io::Result<()> {
    let line = Zeroizing::new(response_line(id, r));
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
    req: &IncomingRequest,
    slot: &mut Option<OwnedSemaphorePermit>,
) -> Result<(Value, Who), RpcError> {
    let mut p: HelloParams = match (req.method.as_str(), parse_params(req.params.as_deref())) {
        ("hello", Ok(p)) => p,
        _ => return Err(RpcError::unauthorized()),
    };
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
    tokio::task::spawn_blocking(move || core.lock().map(|g| hello_result(&dd, &g)).ok())
        .await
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
    id: &Value,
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
                &Value::Null,
                Err(RpcError::invalid_request("line too long or not terminated")),
            )
            .await;
            break;
        }
        let req: IncomingRequest = match serde_json::from_slice(&buf) {
            Ok(r) => r,
            Err(_) => {
                if write_line(&mut w, &Value::Null, Err(RpcError::parse_error()))
                    .await
                    .is_err()
                {
                    break;
                }
                continue;
            }
        };
        drop(buf);
        let id = req.id.clone().unwrap_or(Value::Null);
        if req.jsonrpc != "2.0" || req.id.is_none() {
            let _ = write_line(
                &mut w,
                &id,
                Err(RpcError::invalid_request(
                    "jsonrpc 2.0 request with an id required",
                )),
            )
            .await;
            continue;
        }
        let started = Instant::now();
        let agent = match &who {
            None => {
                let (res, new) = match hello(&d, door, &req, &mut slot).await {
                    Ok((v, new)) => (Ok(v), Some(new)),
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
        let (res, end) = match agent {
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
        };
        // Method name and outcome code only: never parameters or results.
        tracing::debug!(
            method = inim_ipc::method_spec(&method).map_or("?", |m| m.name),
            agent = %who.as_ref().map_or_else(String::new, |w| match w {
                Who::Owner => String::new(),
                Who::Agent(c) => hex::encode(c.id),
            }),
            ok = res.is_ok(),
            code = res.as_ref().err().and_then(|e| e.app_code()).unwrap_or("-"),
            ms = started.elapsed().as_millis() as u64,
            "ipc"
        );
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
                if let Some(node) = &d.node {
                    node.stop("idle_lock").await;
                }
                let agents = d.agents.clone();
                let r = with_core_t(&d, move |c| {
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
        let mut core = Core::open(paths.clone(), inim_core::CoreConfig::default()).expect("open");
        core.initialize(InitRequest {
            unlock: InitUnlock::KeyFile(tmp.join("p.kek")),
            lock_timeout_s,
        })
        .expect("initialize");
        let events = Arc::new(EventLog::new());
        let node = attached.then(|| {
            let net = crate::node_host::NetConfig {
                i2cp: tmp.join("none-i2cp.sock"),
                control: tmp.join("none-ctl.sock"),
                session_options: Default::default(),
                lane_keys: inim_node::LANE_KEYS,
                mode: "attached",
            };
            Arc::new(NodeHost::new(net, paths, events.clone()))
        });
        Arc::new(Daemon {
            core: Arc::new(Mutex::new(core)),
            token: Zeroizing::new(String::new()),
            profile_dir: dir,
            shutdown_tx: watch::channel(false).0,
            router: None,
            router_go: watch::channel(false).0,
            node,
            events,
            life: tokio::sync::Mutex::new(()),
            serving: AtomicUsize::new(0),
            agents: Arc::new(Agents::new(None)),
        })
    }

    /// A token with `capabilities`, all without a scope.
    pub fn agent_for_tests(&self, name: &str, capabilities: &[&str]) -> inim_core::agents::AgentId {
        use inim_core::agents::{NewAgent, NewRight, Scope, create};
        let right = |c: &&str| NewRight {
            capability: (*c).into(),
            scope: Scope::None,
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
}

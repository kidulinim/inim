//! IPC server: accept loop, per-connection authentication, dispatch to the
//! core on blocking threads (spec §4: OpenMLS/MDK storage is synchronous, so
//! database work never runs on the async workers).

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use inim_core::{
    Core, CoreError, InitRequest, InitUnlock, Key32, LockReason, SecretString, UnlockSecret,
};
use inim_ipc::{
    AuditParams, ERROR_CODES, ExportIdentityParams, HelloParams, ImportIdentityParams,
    IncomingRequest, InitializeParams, MAX_LINE, MAX_WAIT_MS, METHODS, NoParams, RpcError,
    UnlockParams, WaitEventsParams, parse_params, response_line, token_eq,
};
use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Semaphore, watch};
use zeroize::Zeroizing;

use crate::node_host::{EventLog, NodeHost};

/// Concurrent client connections (CLI, later agents).
const MAX_CONNECTIONS: usize = 32;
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
    /// Node requests being served ([`Serving`]): the idle lock waits.
    pub serving: AtomicUsize,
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
        with_core(self, move |c| c.lock(reason)).await
    }
}

fn core_err(e: CoreError) -> RpcError {
    let mut r = RpcError::app(e.code(), e.to_string());
    if let (CoreError::RateLimited { retry_after_s }, Some(d)) = (&e, r.data.as_mut()) {
        d.retry_after_s = Some(*retry_after_s);
    }
    r
}

/// Runs `f` on a blocking thread with the core locked. A poisoned core
/// mutex (a panic inside a core operation) stops the daemon: fail closed.
async fn with_core<T, F>(d: &Arc<Daemon>, f: F) -> Result<Value, RpcError>
where
    F: FnOnce(&mut Core) -> Result<T, CoreError> + Send + 'static,
    T: Serialize + Send + 'static,
{
    let v = with_core_t(d, f).await?;
    serde_json::to_value(v).map_err(|e| RpcError::app("internal", e.to_string()))
}

/// [`with_core`] returning the value itself.
async fn with_core_t<T, F>(d: &Arc<Daemon>, f: F) -> Result<T, RpcError>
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

/// A node method: the node must be there (it starts if the profile is
/// unlocked with an identity). The call is owner activity from its start to
/// its answer: the first one waits while the node opens, and a lock timeout
/// shorter than that must not cut it off.
async fn node_call(d: &Arc<Daemon>, job: crate::node_host::Job) -> Result<Value, RpcError> {
    let Some(node) = d.node.clone() else {
        return Err(RpcError::app(
            "no_router",
            "inimd has no router (start it with --router): no node, no network",
        ));
    };
    let serving = Serving::new(d);
    touch(d).await?;
    let answer = async {
        if !node.is_up() {
            let _life = d.life.lock().await;
            if !node.is_up() {
                let keys = with_core_t(d, |c| c.node_keys()).await?;
                node.start(keys, tokio::runtime::Handle::current());
            }
        }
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

async fn dispatch(
    d: &Arc<Daemon>,
    method: &str,
    params: Option<Box<RawValue>>,
) -> Result<Value, RpcError> {
    let raw = params.as_deref();
    if let Some(job) = crate::node_api::node_job(method, raw) {
        return node_call(d, job?).await;
    }
    match method {
        "describe" => {
            let _: NoParams = parse_params(raw)?;
            Ok(json!({
                "api_version": inim_ipc::API_VERSION,
                "methods": METHODS,
                "error_codes": ERROR_CODES,
            }))
        }
        "info" => {
            let _: NoParams = parse_params(raw)?;
            let mut v = with_core(d, |c| Ok(c.info())).await?;
            transport_info(d, &mut v);
            node_info(d, &mut v);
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

async fn handle_conn(stream: UnixStream, d: Arc<Daemon>, mut shutdown: watch::Receiver<bool>) {
    // Same-uid peers only; anything else is closed without a byte (F-8 rule).
    let my_uid = rustix::process::geteuid().as_raw();
    match stream.peer_cred() {
        Ok(c) if c.uid() == my_uid => {}
        Ok(c) => {
            tracing::warn!(peer_uid = c.uid(), "IPC connection from another uid closed");
            return;
        }
        Err(e) => {
            tracing::warn!(error = %e, "IPC peer credentials unavailable; closed");
            return;
        }
    }
    let (r, mut w) = stream.into_split();
    let mut r = BufReader::new(r);
    let mut authed = false;
    loop {
        let mut buf = Zeroizing::new(Vec::with_capacity(512));
        let mut limited = (&mut r).take(MAX_LINE as u64 + 1);
        let n = tokio::select! {
            _ = shutdown.changed() => break,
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
        if !authed {
            let ok = if req.method == "hello" {
                match parse_params::<HelloParams>(req.params.as_deref()) {
                    Ok(p) => token_eq(&p.token, &d.token),
                    Err(_) => false,
                }
            } else {
                false
            };
            if !ok {
                tracing::warn!(method = %req.method, "IPC request without a valid hello; connection closed");
                let _ = write_line(&mut w, &id, Err(RpcError::unauthorized())).await;
                break;
            }
            authed = true;
            let core = d.core.clone();
            let dd = d.clone();
            let v = tokio::task::spawn_blocking(move || {
                core.lock().map(|g| hello_result(&dd, &g)).ok()
            })
            .await
            .ok()
            .flatten();
            let res = v.ok_or_else(|| RpcError::app("internal", "core unavailable"));
            if write_line(&mut w, &id, res).await.is_err() {
                break;
            }
            continue;
        }
        let method = req.method.clone();
        let res = dispatch(&d, &method, req.params).await;
        // Method name and outcome code only: never parameters or results.
        tracing::debug!(
            method = %method,
            ok = res.is_ok(),
            code = res.as_ref().err().and_then(|e| e.app_code()).unwrap_or("-"),
            ms = started.elapsed().as_millis() as u64,
            "ipc"
        );
        let stop = method == "shutdown" && res.is_ok();
        if write_line(&mut w, &id, res).await.is_err() {
            break;
        }
        if stop {
            let _ = w.flush().await;
            d.request_shutdown();
            break;
        }
    }
}

pub async fn serve(listener: UnixListener, d: Arc<Daemon>, mut shutdown: watch::Receiver<bool>) {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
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
                    tracing::warn!("too many IPC connections; refused");
                    continue;
                };
                let dd = d.clone();
                let rx = shutdown.clone();
                tokio::spawn(async move {
                    handle_conn(stream, dd, rx).await;
                    drop(permit);
                });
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
                let r = with_core_t(&d, |c| c.lock_if_idle(Instant::now())).await;
                drop(life);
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
mod tests {
    use super::*;
    use inim_core::{CoreConfig, ProfilePaths, StateName};

    fn state(d: &Daemon) -> StateName {
        d.core.lock().expect("core").state()
    }

    /// NU9: a node request being served holds the idle lock off however long
    /// it takes; the lock timeout runs from its answer.
    #[tokio::test]
    async fn nu9_idle_lock_waits_for_a_request() {
        let t = tempfile::tempdir().expect("tmp");
        let dir = t.path().join("p");
        inim_core::profile::ensure_private_dir(&dir).expect("dir");
        let mut core = Core::open(ProfilePaths::new(&dir), CoreConfig::default()).expect("open");
        core.initialize(InitRequest {
            unlock: InitUnlock::KeyFile(t.path().join("p.kek")),
            lock_timeout_s: Some(1),
        })
        .expect("initialize");
        let d = Arc::new(Daemon {
            core: Arc::new(Mutex::new(core)),
            token: Zeroizing::new(String::new()),
            profile_dir: dir,
            shutdown_tx: watch::channel(false).0,
            router: None,
            router_go: watch::channel(false).0,
            node: None,
            events: Arc::new(EventLog::new()),
            life: tokio::sync::Mutex::new(()),
            serving: AtomicUsize::new(0),
        });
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
}

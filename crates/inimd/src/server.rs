//! IPC server: accept loop, per-connection authentication, dispatch to the
//! core on blocking threads (spec §4: OpenMLS/MDK storage is synchronous, so
//! database work never runs on the async workers).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use inim_core::{
    Core, CoreError, InitRequest, InitUnlock, Key32, LockReason, SecretString, UnlockSecret,
};
use inim_ipc::{
    AuditParams, ERROR_CODES, ExportIdentityParams, HelloParams, ImportIdentityParams,
    IncomingRequest, InitializeParams, MAX_LINE, METHODS, NoParams, RpcError, UnlockParams,
    parse_params, response_line, token_eq,
};
use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Semaphore, watch};
use zeroize::Zeroizing;

/// Concurrent client connections (CLI, later agents).
const MAX_CONNECTIONS: usize = 32;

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
}

impl Daemon {
    pub fn request_shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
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
        Ok(Ok(Ok(v))) => {
            serde_json::to_value(v).map_err(|e| RpcError::app("internal", e.to_string()))
        }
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
            with_core(d, move |c| c.unlock(secret)).await
        }
        "lock" => {
            let _: NoParams = parse_params(raw)?;
            with_core(d, |c| c.lock(LockReason::Explicit)).await
        }
        "generate_identity" => {
            let _: NoParams = parse_params(raw)?;
            with_core(d, |c| c.generate_identity()).await
        }
        "import_identity" => {
            let mut p: ImportIdentityParams = parse_params(raw)?;
            let nsec = SecretString::new(std::mem::take(&mut p.nsec));
            drop(p);
            with_core(d, move |c| c.import_identity(nsec)).await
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

/// Idle auto-lock (§9.3 lock timeout).
pub async fn idle_lock_loop(d: Arc<Daemon>, mut shutdown: watch::Receiver<bool>) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            _ = shutdown.changed() => break,
            _ = tick.tick() => {
                let core = d.core.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    if let Ok(mut g) = core.lock()
                        && let Err(e) = g.lock_if_idle(Instant::now())
                    {
                        tracing::error!(code = e.code(), "idle lock failed");
                    }
                })
                .await;
            }
        }
    }
}

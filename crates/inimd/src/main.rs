//! `inimd` — the INIM owner daemon (spec §3, §9.4; AC-P2-D01).
//!
//! One `inimd` owns one profile. CLI, Agent API and MCP are clients over the
//! local socket; none of them opens the database. The daemon:
//!
//! 1. takes the profile lock (a second owner exits with status 3);
//! 2. opens the profile (Uninitialized or Locked; a bad header stops it);
//! 3. unlocks unattended if the profile says so (`keyfile` mode, or `fd`
//!    mode with `--unlock-fd N`); otherwise stays locked until `inim unlock`;
//! 4. writes a fresh owner token, binds `<profile>/inimd.sock` (0600);
//! 5. with `--router`, runs the I2P router as its child once the profile is
//!    initialized (Phase 4 WP5a, [`router`]);
//! 6. with a router (its own, or one given by `--router-i2cp` and
//!    `--router-control`), runs the node and the transport while the profile
//!    is unlocked and has an identity (Phase 4 WP5b, [`node_host`]);
//! 7. with `--agent-socket`, takes agents there too, by their own tokens
//!    (Phase 6 patch P6.1, [`agents`], [`agent_socket`]);
//! 8. serves until `shutdown`, SIGTERM or SIGINT, then stops the node and
//!    the router, locks the profile, removes sockets and token and exits 0.
//!
//! It forbids other programs of its user to read its memory (ADR-015 §2).
//!
//! Exit status: 0 normal stop · 1 start error · 2 usage · 3 profile owned
//! by another process.

mod agent_gate;
mod agent_socket;
mod agents;
mod approvals;
mod events;
#[cfg(test)]
mod lasting;
mod lists;
mod node_api;
mod node_host;
mod ownership;
mod reading;
mod router;
mod server;
mod texts;
mod transit;
#[cfg(test)]
mod whole_api;
#[cfg(test)]
mod world;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use clap::{Parser, ValueEnum};
use inim_core::keystore::{self, UnlockMode};
use inim_core::{Core, CoreConfig, LockReason, PlatformKind, ProfilePaths, UnlockSecret};
use tokio::net::UnixListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Platform {
    Headless,
    Desktop,
}

#[derive(Debug, Parser)]
#[command(
    name = "inimd",
    version,
    about = "INIM owner daemon (one process per profile)"
)]
struct Args {
    /// Profile directory (default: $XDG_DATA_HOME/inim/profiles/default).
    #[arg(long, env = "INIM_PROFILE")]
    profile: Option<PathBuf>,

    /// Read key material (INIM-KEK-V1 key-file content) from this inherited
    /// file descriptor and unlock at start (profiles in fd or keyfile mode).
    #[arg(long, value_name = "N")]
    unlock_fd: Option<u32>,

    /// Platform kind; decides defaults such as transit (spec §7.7).
    #[arg(long, value_enum, default_value_t = Platform::Headless)]
    platform: Platform,

    /// The INIM fork's i2pd binary: inimd runs it as its child once the
    /// profile is initialized (without it, no router and no network).
    #[arg(long, env = "INIM_ROUTER", value_name = "PATH")]
    router: Option<PathBuf>,

    /// The router's certificates directory (reseed/, family/); default:
    /// certificates/ next to the router binary.
    #[arg(long, env = "INIM_ROUTER_CERTS", value_name = "DIR")]
    router_certs: Option<PathBuf>,

    /// First peers from a local bundle (.su3 signed, or .zip) instead of the
    /// reseed servers (spec §7.8 b).
    #[arg(long, env = "INIM_RESEED_FILE", value_name = "FILE")]
    reseed_file: Option<PathBuf>,

    /// Reach the reseed servers through this proxy: http://host:port or
    /// socks://host:port (spec §7.8 c).
    #[arg(long, env = "INIM_RESEED_PROXY", value_name = "URL")]
    reseed_proxy: Option<String>,

    /// Run the router on a test network with this id on loopback (never 2,
    /// the I2P network); for test stands only.
    #[arg(long, value_name = "NETID")]
    test_net: Option<u8>,

    /// The router's log level (none, critical, error, warn, info, debug;
    /// default error). Its output stays in memory unless --router-log is given.
    #[arg(long, value_name = "LEVEL")]
    router_loglevel: Option<String>,

    /// Append the router's output to this file (mode 0600).
    #[arg(long, value_name = "FILE")]
    router_log: Option<PathBuf>,

    /// Hide the router: it publishes nothing about itself, takes a new
    /// identity at every start and relays nothing for others (for phones).
    #[arg(long, env = "INIM_ROUTER_HIDDEN")]
    router_hidden: bool,

    /// Use a router inimd does not run: the INIM fork's router listening on
    /// this I2CP socket (with --router-control; not with --router).
    #[arg(long, env = "INIM_ROUTER_I2CP", value_name = "PATH")]
    router_i2cp: Option<PathBuf>,

    /// The control socket of that router (with --router-i2cp).
    #[arg(long, env = "INIM_ROUTER_CONTROL", value_name = "PATH")]
    router_control: Option<PathBuf>,

    /// An I2CP option for every session (tunnel lengths, explicit peers),
    /// KEY=VALUE, repeatable; test networks only (with --test-net).
    #[arg(long, value_name = "KEY=VALUE")]
    session_option: Vec<String>,

    /// Contacts per Destination before the node opens another one (1 … 78,
    /// default 78); test networks only (with --test-net).
    #[arg(long, value_name = "N")]
    lane_keys: Option<usize>,

    /// A second socket, for agents (programs with a token of their own)
    /// under another user or in a container. An absolute path in a directory
    /// of yours that nobody else can write to; share or mount the directory.
    #[arg(long, value_name = "PATH")]
    agent_socket: Option<PathBuf>,

    /// Who may connect there besides you: a group, by name (/etc/group) or
    /// number.
    #[arg(long, value_name = "GROUP")]
    agent_socket_group: Option<String>,
}

/// Checks `--session-option` values (KEY=VALUE; never an `inim.` option,
/// those are INIM's own and set by the transport).
fn session_options(raw: &[String]) -> Result<BTreeMap<String, String>, (u8, String)> {
    let mut out = BTreeMap::new();
    for r in raw {
        let (k, v) = r
            .split_once('=')
            .ok_or((2, format!("--session-option {r}: KEY=VALUE")))?;
        let key_ok = !k.is_empty()
            && k.len() <= 64
            && k.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if !key_ok {
            return Err((
                2,
                format!("--session-option {r}: a key is letters, digits, . _ -"),
            ));
        }
        if k.starts_with("inim.") || k.starts_with("i2cp.") {
            return Err((
                2,
                format!("--session-option {r}: {k} is set by INIM itself"),
            ));
        }
        if v.is_empty() || v.len() > 4096 || v.chars().any(|c| c.is_control() || c == ' ') {
            return Err((
                2,
                format!("--session-option {r}: an empty or unusable value"),
            ));
        }
        if out.insert(k.to_owned(), v.to_owned()).is_some() {
            return Err((2, format!("--session-option {k} given twice")));
        }
    }
    Ok(out)
}

/// The node's router as the flags say (checked before anything else).
enum NetArgs {
    None,
    Supervised(NodeArgs),
    Attached(PathBuf, PathBuf, NodeArgs),
}

/// What a test network may set for the node itself.
struct NodeArgs {
    session_options: BTreeMap<String, String>,
    lane_keys: usize,
}

fn net_args(args: &Args) -> Result<NetArgs, (u8, String)> {
    let opts = session_options(&args.session_option)?;
    // what only a test network may set, by name
    let test_only = if !opts.is_empty() {
        Some("--session-option")
    } else {
        args.lane_keys.map(|_| "--lane-keys")
    };
    let attached = match (&args.router, &args.router_i2cp, &args.router_control) {
        (Some(_), None, None) => false,
        (None, Some(_), Some(_)) => true,
        (None, None, None) => {
            if let Some(f) = test_only {
                return Err((2, format!("{f} needs a router")));
            }
            return Ok(NetArgs::None);
        }
        (Some(_), _, _) => {
            return Err((
                2,
                "give --router or --router-i2cp/--router-control, not both".into(),
            ));
        }
        (None, _, _) => {
            return Err((2, "--router-i2cp and --router-control go together".into()));
        }
    };
    if let Some(n) = args.test_net
        && attached
        && (n == 0 || n == 2)
    {
        return Err((
            2,
            format!("--test-net {n}: a test network's id is 1 or 3 … 255 (2 is the I2P network)"),
        ));
    }
    if let Some(f) = test_only
        && args.test_net.is_none()
    {
        return Err((2, format!("{f} needs --test-net (test networks only)")));
    }
    let lane_keys = args.lane_keys.unwrap_or(inim_node::LANE_KEYS);
    if !(1..=inim_node::LANE_KEYS).contains(&lane_keys) {
        return Err((
            2,
            format!("--lane-keys {lane_keys}: 1 … {}", inim_node::LANE_KEYS),
        ));
    }
    let node = NodeArgs {
        session_options: opts,
        lane_keys,
    };
    if !attached {
        return Ok(NetArgs::Supervised(node));
    }
    let (Some(i), Some(c)) = (&args.router_i2cp, &args.router_control) else {
        return Err((2, "--router-i2cp and --router-control go together".into()));
    };
    for (p, flag) in [(i, "--router-i2cp"), (c, "--router-control")] {
        if !p.is_absolute() {
            return Err((2, format!("{flag} {}: an absolute path", p.display())));
        }
        if p.as_os_str().len() > SUN_PATH_MAX {
            return Err((
                1,
                format!("{flag} {}: longer than {SUN_PATH_MAX} bytes", p.display()),
            ));
        }
    }
    Ok(NetArgs::Attached(i.clone(), c.clone(), node))
}

/// Where the node's transport finds the router: inimd's own (`--router`) or
/// an attached one; `None` without a router (then no node).
fn net_config(net: NetArgs, router_paths: &router::RouterPaths) -> Option<node_host::NetConfig> {
    match net {
        NetArgs::None => None,
        NetArgs::Supervised(node) => Some(node_host::NetConfig {
            i2cp: router_paths.i2cp.clone(),
            control: router_paths.control.clone(),
            session_options: node.session_options,
            lane_keys: node.lane_keys,
            mode: "supervised",
        }),
        NetArgs::Attached(i2cp, control, node) => Some(node_host::NetConfig {
            i2cp,
            control,
            session_options: node.session_options,
            lane_keys: node.lane_keys,
            mode: "attached",
        }),
    }
}

use router::SUN_PATH_MAX;

fn bind_private(path: &Path) -> std::io::Result<UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    if path.as_os_str().len() > SUN_PATH_MAX {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "socket path {} is longer than {SUN_PATH_MAX} bytes; use a shorter --profile path",
                path.display()
            ),
        ));
    }
    match std::fs::remove_file(path) {
        Ok(()) => tracing::info!("stale socket replaced"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let old = rustix::process::umask(rustix::fs::Mode::from_bits_truncate(0o177));
    let l = UnixListener::bind(path);
    rustix::process::umask(old);
    let l = l?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(l)
}

/// Unattended unlock at start (§9.3). Failures are logged and the daemon
/// stays locked, so `inim info` / `inim unlock` can show and fix the cause.
fn unlock_at_start(core: &mut Core, unlock_fd: Option<u32>) -> Result<(), String> {
    let mode = core.unlock_mode();
    let secret = match (unlock_fd, mode) {
        (Some(_), None) => {
            return Err("--unlock-fd given but the profile is not initialized".into());
        }
        (Some(_), Some(UnlockMode::Passphrase | UnlockMode::Platform)) => {
            return Err(format!(
                "--unlock-fd given but the profile's unlock mode is {}",
                mode.map_or("-", UnlockMode::as_str)
            ));
        }
        (Some(n), Some(UnlockMode::Fd | UnlockMode::KeyFile)) => {
            // /dev/fd/N re-opens the inherited descriptor without unsafe code.
            let f = std::fs::File::open(format!("/dev/fd/{n}"))
                .map_err(|e| format!("--unlock-fd {n}: {e}"))?;
            let kek =
                keystore::read_kek_fd(f.into()).map_err(|e| format!("--unlock-fd {n}: {e}"))?;
            UnlockSecret::Kek(kek)
        }
        (None, Some(UnlockMode::KeyFile)) => UnlockSecret::KeyFileFromHeader,
        (None, Some(UnlockMode::Fd)) => {
            tracing::warn!("profile is in fd mode; start inimd with --unlock-fd N to unlock");
            return Ok(());
        }
        (None, _) => return Ok(()),
    };
    match core.unlock(secret) {
        Ok(_) => {
            tracing::info!("unlocked at start (unattended mode)");
            Ok(())
        }
        Err(e) => {
            tracing::error!(code = e.code(), error = %e, "unattended unlock failed; staying locked");
            Ok(())
        }
    }
}

fn main() -> std::process::ExitCode {
    let args = Args::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("INIM_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();
    match run(args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err((code, msg)) => {
            tracing::error!("{msg}");
            eprintln!("inimd: {msg}");
            std::process::ExitCode::from(code)
        }
    }
}

fn run(args: Args) -> Result<(), (u8, String)> {
    // Before anything secret is read: no program of the same user opens this
    // process's memory or files through /proc, and a crash dumps no keys.
    // Children are not affected (an exec resets it).
    #[cfg(target_os = "linux")]
    rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable)
        .map_err(|e| (1, format!("prctl: {e}")))?;
    let platform = match args.platform {
        Platform::Headless => PlatformKind::Headless,
        Platform::Desktop => PlatformKind::Desktop,
    };
    let net = net_args(&args)?;
    // With an attached router, --test-net only says the router is on a test
    // network (it allows --session-option); it configures no router.
    let attached = matches!(net, NetArgs::Attached(..));
    let router_opts = router::RouterOptions::from_args(&router::RouterArgs {
        router: args.router.clone(),
        certs: args.router_certs.clone(),
        reseed_file: args.reseed_file.clone(),
        reseed_proxy: args.reseed_proxy.clone(),
        test_net: if attached { None } else { args.test_net },
        loglevel: args.router_loglevel.clone(),
        log_file: args.router_log.clone(),
        hidden: args.router_hidden,
    })?;

    let dir = args
        .profile
        .clone()
        .or_else(inim_core::profile::default_profile_dir)
        .ok_or((2, "no --profile and no $HOME / $XDG_DATA_HOME".to_string()))?;
    let paths = ProfilePaths::new(&dir);
    let agent_socket = agent_socket::check(
        args.agent_socket.as_deref(),
        args.agent_socket_group.as_deref(),
        &dir,
    )
    .map_err(|e| match (e.0, paths.is_owned()) {
        // it is answered by the inimd that has this profile
        (1, Ok(true)) => (3, "profile is owned by another inimd".into()),
        _ => e,
    })?;
    inim_core::profile::ensure_private_dir(&dir).map_err(|e| (1, e.to_string()))?;
    let router_paths = router::RouterPaths::new(&dir);
    if let Some(o) = &router_opts {
        o.check_paths(&router_paths)?;
    }
    let net = net_config(net, &router_paths);

    let _owner = ownership::acquire(&paths.lock()).map_err(|e| match e {
        ownership::OwnershipError::Owned(_) => (3, e.to_string()),
        _ => (1, e.to_string()),
    })?;

    let transit = transit::Keeper::open(paths.transit(), platform, args.router_hidden);
    let config = CoreConfig {
        platform,
        ..CoreConfig::default()
    };
    let mut core = Core::open(paths.clone(), config).map_err(|e| (1, e.to_string()))?;
    unlock_at_start(&mut core, args.unlock_fd).map_err(|m| (1, m))?;
    // The router starts once the profile is initialized (no network before
    // `initialize`), and then runs whether the profile is locked or not.
    let (router_go, router_go_rx) = watch::channel(core.unlock_mode().is_some());

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .build()
        .map_err(|e| (1, format!("runtime: {e}")))?;
    rt.block_on(async move {
        let agent_listener = agent_socket
            .as_ref()
            .map(agent_socket::bind)
            .transpose()
            .map_err(|e| (1, format!("agent socket: {e}")))?;
        let token =
            inim_ipc::write_token(&paths.token()).map_err(|e| (1, format!("token: {e}")))?;
        let listener = bind_private(&paths.socket()).map_err(|e| (1, format!("socket: {e}")))?;
        let (tx, rx) = watch::channel(false);
        let router = router_opts.map(|o| router::Router::new(o, router_paths, transit.clone()));
        let core = Arc::new(Mutex::new(core));
        let events = Arc::new(events::EventLog::new(core.clone()));
        let agents = Arc::new(agents::Agents::new(agent_socket.clone()));
        let of_transit = router.is_some().then(|| transit.clone());
        let gate = agent_gate::Gate::of(agents.clone(), core.clone(), events.clone(), of_transit);
        let node = net.map(|n| Arc::new(node_host::NodeHost::new(n, paths.clone(), gate)));
        let daemon = Arc::new(server::Daemon {
            core,
            token,
            profile_dir: dir.clone(),
            shutdown_tx: tx,
            router: router.clone(),
            transit,
            router_go,
            node,
            events,
            life: tokio::sync::Mutex::new(()),
            serving: std::sync::atomic::AtomicUsize::new(0),
            agents,
        });
        // unlocked at start with an identity: the node starts now
        daemon.reconcile_node().await;
        let mut sigterm = signal(SignalKind::terminate()).map_err(|e| (1, e.to_string()))?;
        let mut sigint = signal(SignalKind::interrupt()).map_err(|e| (1, e.to_string()))?;
        tracing::info!(profile = %dir.display(), pid = std::process::id(), "inimd ready");

        let srv = tokio::spawn(server::serve(
            listener,
            daemon.clone(),
            rx.clone(),
            server::Door::Owner,
        ));
        let agent_srv = agent_listener.map(|l| {
            tokio::spawn(server::serve(
                l,
                daemon.clone(),
                rx.clone(),
                server::Door::Agents,
            ))
        });
        let idle = tokio::spawn(server::idle_lock_loop(daemon.clone(), rx.clone()));
        let sup = router.map(|r| tokio::spawn(router::supervise(r, router_go_rx, rx.clone())));
        let mut rx_main = rx;
        tokio::select! {
            _ = sigterm.recv() => tracing::info!("SIGTERM"),
            _ = sigint.recv() => tracing::info!("SIGINT"),
            _ = rx_main.changed() => tracing::info!("shutdown requested"),
        }
        daemon.request_shutdown();
        let _ = srv.await;
        if let Some(s) = agent_srv {
            let _ = s.await;
        }
        let _ = idle.await;
        // the node first: its Destinations close while the router still runs
        let life = daemon.life.lock().await;
        if let Some(stop) = daemon.stop_node("shutdown").await {
            // at once: the router may take a while, and inimd may be killed
            let (core, events) = (daemon.core.clone(), daemon.events.clone());
            let told = tokio::task::spawn_blocking(move || {
                if let Ok(c) = core.lock() {
                    events.stopped(&c, &stop);
                }
            });
            let _ = told.await;
        }
        if let Some(sup) = sup {
            // SIGTERM, SIGKILL after 10 s (router::STOP_GRACE)
            if tokio::time::timeout(std::time::Duration::from_secs(30), sup)
                .await
                .is_err()
            {
                tracing::error!("router supervisor did not stop");
            }
        }

        let core = daemon.core.clone();
        let locked = tokio::task::spawn_blocking(move || match core.lock() {
            Ok(mut g) => g
                .lock(LockReason::Shutdown)
                .map(|_| ())
                .or_else(|e| match e {
                    inim_core::CoreError::NotInitialized => Ok(()),
                    e => Err(e.to_string()),
                }),
            Err(_) => Err("core mutex poisoned".to_string()),
        })
        .await
        .map_err(|e| (1, e.to_string()))?;
        drop(life);
        let _ = std::fs::remove_file(paths.socket());
        let _ = std::fs::remove_file(paths.token());
        if let Some(s) = &agent_socket {
            agent_socket::remove(s);
        }
        locked.map_err(|e| (1, format!("lock at shutdown: {e}")))?;
        tracing::info!("inimd stopped");
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NU1: `--session-option` values.
    #[test]
    fn session_option_rules() {
        let ok = session_options(&["inbound.length=2".into(), "explicitPeers=a~b=,c-d".into()])
            .expect("ok");
        assert_eq!(ok.len(), 2);
        assert_eq!(ok["explicitPeers"], "a~b=,c-d");
        for bad in [
            "x",
            "=v",
            "a=",
            "a=b c",
            "a=b\tc",
            "inim.allowlist=false",
            "i2cp.leaseSetType=3",
            "a b=1",
            "k/=1",
        ] {
            assert_eq!(
                session_options(&[bad.to_owned()]).map_err(|e| e.0),
                Err(2),
                "{bad}"
            );
        }
        assert!(session_options(&["a=1".into(), "a=2".into()]).is_err());
        assert!(session_options(&[format!("a={}", "v".repeat(4097))]).is_err());
    }
}

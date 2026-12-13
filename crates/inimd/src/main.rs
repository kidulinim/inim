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
//! 5. serves until `shutdown`, SIGTERM or SIGINT, then locks the profile,
//!    removes socket and token and exits 0.
//!
//! Exit status: 0 normal stop · 1 start error · 2 usage · 3 profile owned
//! by another process.

mod ownership;
mod server;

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
}

/// sun_path holds 108 bytes including the terminating NUL.
const SUN_PATH_MAX: usize = 107;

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
    let dir = args
        .profile
        .clone()
        .or_else(inim_core::profile::default_profile_dir)
        .ok_or((2, "no --profile and no $HOME / $XDG_DATA_HOME".to_string()))?;
    inim_core::profile::ensure_private_dir(&dir).map_err(|e| (1, e.to_string()))?;
    let paths = ProfilePaths::new(&dir);

    let _owner = ownership::acquire(&paths.lock()).map_err(|e| match e {
        ownership::OwnershipError::Owned(_) => (3, e.to_string()),
        _ => (1, e.to_string()),
    })?;

    let config = CoreConfig {
        platform: match args.platform {
            Platform::Headless => PlatformKind::Headless,
            Platform::Desktop => PlatformKind::Desktop,
        },
        ..CoreConfig::default()
    };
    let mut core = Core::open(paths.clone(), config).map_err(|e| (1, e.to_string()))?;
    unlock_at_start(&mut core, args.unlock_fd).map_err(|m| (1, m))?;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .build()
        .map_err(|e| (1, format!("runtime: {e}")))?;
    rt.block_on(async move {
        let token =
            inim_ipc::write_token(&paths.token()).map_err(|e| (1, format!("token: {e}")))?;
        let listener = bind_private(&paths.socket()).map_err(|e| (1, format!("socket: {e}")))?;
        let (tx, rx) = watch::channel(false);
        let daemon = Arc::new(server::Daemon {
            core: Arc::new(Mutex::new(core)),
            token,
            profile_dir: dir.clone(),
            shutdown_tx: tx,
        });
        let mut sigterm = signal(SignalKind::terminate()).map_err(|e| (1, e.to_string()))?;
        let mut sigint = signal(SignalKind::interrupt()).map_err(|e| (1, e.to_string()))?;
        tracing::info!(profile = %dir.display(), pid = std::process::id(), "inimd ready");

        let srv = tokio::spawn(server::serve(listener, daemon.clone(), rx.clone()));
        let idle = tokio::spawn(server::idle_lock_loop(daemon.clone(), rx.clone()));
        let mut rx_main = rx;
        tokio::select! {
            _ = sigterm.recv() => tracing::info!("SIGTERM"),
            _ = sigint.recv() => tracing::info!("SIGINT"),
            _ = rx_main.changed() => tracing::info!("shutdown requested"),
        }
        daemon.request_shutdown();
        let _ = srv.await;
        let _ = idle.await;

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
        let _ = std::fs::remove_file(paths.socket());
        let _ = std::fs::remove_file(paths.token());
        locked.map_err(|e| (1, format!("lock at shutdown: {e}")))?;
        tracing::info!("inimd stopped");
        Ok(())
    })
}

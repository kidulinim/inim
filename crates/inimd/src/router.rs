//! The I2P router as a child process of `inimd` (spec §7.8, ADR-008; Phase 4
//! WP5a, design: docs/plans/p4-router.md).
//!
//! inimd writes a minimal configuration for the fork's router at every
//! start, runs the router in its own process group with an empty
//! environment, waits until its control channel answers, watches it,
//! restarts it after a crash or a hang (1 s, 2 s, 4 s … at most 60 s) and
//! stops it with the daemon (SIGTERM, SIGKILL after 10 s). A router is ready
//! once it relays as the user has said ([`crate::transit`]); it is told when
//! that changes, and again if it says otherwise later. The router runs
//! while the profile is initialized, locked or not; an uninitialized profile
//! starts no router, so nothing reaches the network before `initialize`.
//!
//! Files, in the profile directory (mode 0700):
//!
//! ```text
//! router/            0700
//!   i2pd.conf        0600, rewritten at every start; never edited by hand
//!   i2cp.sock        I2CP (F-8: mode 0600, peers of the same uid only)
//!   ctl.sock         INIM control channel (F-8, same rules)
//!   data/            the router's data directory (router.keys, netDb, i2pd.pid)
//! ```
//!
//! The router's output is read by inimd and kept in memory (the last lines,
//! for the reason of a failed start); it is written to disk only when
//! `--router-log` names a file. Nothing here logs a secret: the router holds
//! no profile key (Destination keys reach it over I2CP after unlock).

use std::collections::{BTreeSet, VecDeque};
use std::ffi::OsString;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use inim_cbor::{Key, Map, Value as Cbor};
use inim_core::transit::Policy;
use inim_i2cp::control::Control;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::net::UnixStream;
use tokio::process::{Child, Command};
use tokio::sync::watch;

use crate::transit::Keeper;

/// sun_path holds 108 bytes including the terminating NUL.
pub const SUN_PATH_MAX: usize = 107;
/// How often a starting router is probed.
const READY_POLL: Duration = Duration::from_millis(250);
/// A router whose control channel does not answer by then is killed. Long:
/// on a first start i2pd opens I2CP and the control channel only after its
/// reseed (NetDb::Start retries for 180 s, each server with its own TCP
/// timeouts); killing it earlier would start the reseed over.
pub const READY_TIMEOUT: Duration = Duration::from_secs(1800);
/// A ready router is asked `transit.get` this often, and told again what it is
/// to have if it says otherwise …
pub const HEALTH_EVERY: Duration = Duration::from_secs(30);
/// … with this limit for the whole check (connect, `hello`, request) …
const HEALTH_TIMEOUT: Duration = Duration::from_secs(20);
/// … and killed after this many failed checks in a row.
pub const HEALTH_FAILS: u32 = 3;
/// A ready router without any connection after this long says why (`info`).
const CONNECT_WITHIN: Duration = Duration::from_secs(60);
/// SIGTERM, then SIGKILL after this long.
pub const STOP_GRACE: Duration = Duration::from_secs(10);
const KILL_WAIT: Duration = Duration::from_secs(5);
/// A router that ran ready this long restarts after 1 s again.
pub const STABLE_AFTER: Duration = Duration::from_secs(300);
/// The longest wait before a restart.
pub const BACKOFF_MAX_S: u64 = 60;
/// Lines of the router's output kept in memory, and their length.
const RING_LINES: usize = 16;
const RING_LINE_MAX: usize = 512;

/// Where the router gets its first peers (spec §7.8: default, a local
/// bundle, or through a proxy).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reseed {
    /// The reseed servers the router knows (clearnet, HTTPS).
    Default,
    /// A local `.su3` bundle (signed, checked against the certificates).
    Su3File(PathBuf),
    /// A local `.zip` bundle (not signed: the user vouches for it).
    ZipFile(PathBuf),
    /// The reseed servers through an HTTP or SOCKS proxy (by host name: no
    /// DNS lookup of the servers on this host).
    Proxy(String),
}

impl Reseed {
    pub fn name(&self) -> &'static str {
        match self {
            Reseed::Default => "default",
            Reseed::Su3File(_) | Reseed::ZipFile(_) => "file",
            Reseed::Proxy(_) => "proxy",
        }
    }
}

/// The router options as given on inimd's command line.
#[derive(Debug, Clone, Default)]
pub struct RouterArgs {
    pub router: Option<PathBuf>,
    pub certs: Option<PathBuf>,
    pub reseed_file: Option<PathBuf>,
    pub reseed_proxy: Option<String>,
    pub test_net: Option<u8>,
    pub loglevel: Option<String>,
    pub log_file: Option<PathBuf>,
    pub hidden: bool,
}

/// Checked router options.
#[derive(Debug, Clone)]
pub struct RouterOptions {
    /// The router binary (absolute, canonical).
    pub binary: PathBuf,
    /// The router's certificates directory (`reseed/`, `family/`), when known.
    pub certs: Option<PathBuf>,
    pub reseed: Reseed,
    /// A test network (`netid`, never 2) on loopback; `None` = the I2P network.
    pub test_net: Option<u8>,
    pub loglevel: &'static str,
    pub log_file: Option<PathBuf>,
    /// F-14: the router tells the network database nothing about itself
    /// (docs/plans/f14-hidden-router.md). It relays nothing then.
    pub hidden: bool,
}

const LOGLEVELS: [&str; 6] = ["none", "critical", "error", "warn", "info", "debug"];

/// Paths of the router's files under a profile directory.
#[derive(Debug, Clone)]
pub struct RouterPaths {
    pub dir: PathBuf,
    pub conf: PathBuf,
    pub data: PathBuf,
    pub i2cp: PathBuf,
    pub control: PathBuf,
    pub pidfile: PathBuf,
}

impl RouterPaths {
    pub fn new(profile_dir: &Path) -> RouterPaths {
        let dir = profile_dir.join("router");
        RouterPaths {
            conf: dir.join("i2pd.conf"),
            data: dir.join("data"),
            i2cp: dir.join("i2cp.sock"),
            control: dir.join("ctl.sock"),
            pidfile: dir.join("data").join("i2pd.pid"),
            dir,
        }
    }

    /// The `--conf=` argument the router runs with (also how a router left
    /// over from an earlier inimd of this profile is recognized).
    pub fn conf_arg(&self) -> OsString {
        let mut a = OsString::from("--conf=");
        a.push(self.conf.as_os_str());
        a
    }

    fn datadir_arg(&self) -> OsString {
        let mut a = OsString::from("--datadir=");
        a.push(self.data.as_os_str());
        a
    }
}

/// A start error: exit status (1 start error, 2 usage) and message.
pub type ArgError = (u8, String);

fn usage(m: impl Into<String>) -> ArgError {
    (2, m.into())
}

fn start_err(m: impl Into<String>) -> ArgError {
    (1, m.into())
}

/// A value the router's configuration parser reads back unchanged: UTF-8,
/// one line, no `#` (a comment), no space at either end.
pub fn conf_value_ok(s: &str) -> bool {
    !s.is_empty()
        && !s.contains(['\n', '\r', '#'])
        && s.trim() == s
        && !s.chars().any(char::is_control)
}

fn conf_path(p: &Path, what: &str) -> Result<String, ArgError> {
    match p.to_str() {
        Some(s) if conf_value_ok(s) => Ok(s.to_owned()),
        _ => Err(start_err(format!(
            "{what} {}: the router's configuration cannot hold this path (it must be UTF-8 \
             without '#', line breaks or spaces at either end)",
            p.display()
        ))),
    }
}

/// `scheme://host:port` with scheme `http` or `socks` (the two kinds the
/// router supports), a host name, IPv4 address or `[IPv6]`, and a port; no
/// user name, password or path.
pub fn check_proxy(url: &str) -> Result<(), String> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("socks://"))
        .ok_or("the proxy must start with http:// or socks://")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains(['@', '/', '?', '#']) || !conf_value_ok(url) {
        return Err("the proxy is scheme://host:port, without user, password or path".into());
    }
    let (host, port) = rest
        .rsplit_once(':')
        .ok_or("the proxy needs a port (scheme://host:port)")?;
    let port: u16 = port.parse().map_err(|_| "the proxy port is not a number")?;
    if port == 0 {
        return Err("the proxy port is 0".into());
    }
    let host_ok = if let Some(h) = host.strip_prefix('[') {
        h.strip_suffix(']')
            .is_some_and(|a| a.parse::<std::net::Ipv6Addr>().is_ok())
    } else {
        !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    };
    if !host_ok {
        return Err("the proxy host is not a host name or an IP address".into());
    }
    Ok(())
}

fn has_reseed_certs(dir: &Path) -> bool {
    std::fs::read_dir(dir.join("reseed")).is_ok_and(|rd| {
        rd.flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "crt"))
    })
}

impl RouterOptions {
    /// Checks the options; `Ok(None)` when inimd runs without a router.
    pub fn from_args(a: &RouterArgs) -> Result<Option<RouterOptions>, ArgError> {
        let Some(router) = &a.router else {
            let given = [
                (a.certs.is_some(), "--router-certs"),
                (a.reseed_file.is_some(), "--reseed-file"),
                (a.reseed_proxy.is_some(), "--reseed-proxy"),
                (a.test_net.is_some(), "--test-net"),
                (a.loglevel.is_some(), "--router-loglevel"),
                (a.log_file.is_some(), "--router-log"),
                (a.hidden, "--router-hidden"),
            ];
            if let Some((_, flag)) = given.iter().find(|(g, _)| *g) {
                return Err(usage(format!("{flag} needs --router")));
            }
            return Ok(None);
        };
        let binary = std::fs::canonicalize(router)
            .map_err(|e| start_err(format!("--router {}: {e}", router.display())))?;
        let md = std::fs::metadata(&binary)
            .map_err(|e| start_err(format!("--router {}: {e}", binary.display())))?;
        if !md.is_file() || md.permissions().mode() & 0o111 == 0 {
            return Err(start_err(format!(
                "--router {}: not an executable file",
                binary.display()
            )));
        }
        if let Some(n) = a.test_net
            && (n == 0 || n == 2)
        {
            return Err(usage(format!(
                "--test-net {n}: a test network's id is 1 or 3 … 255 (2 is the I2P network)"
            )));
        }
        if a.reseed_file.is_some() && a.reseed_proxy.is_some() {
            return Err(usage("give --reseed-file or --reseed-proxy, not both"));
        }
        let reseed = match (&a.reseed_file, &a.reseed_proxy) {
            (Some(f), None) => {
                let p = std::fs::canonicalize(f)
                    .map_err(|e| start_err(format!("--reseed-file {}: {e}", f.display())))?;
                if !p.is_file() {
                    return Err(start_err(format!(
                        "--reseed-file {}: not a file",
                        p.display()
                    )));
                }
                match p.extension().and_then(|x| x.to_str()) {
                    Some("su3") => Reseed::Su3File(p),
                    Some("zip") => Reseed::ZipFile(p),
                    _ => {
                        return Err(usage(format!(
                            "--reseed-file {}: a reseed bundle ends in .su3 or .zip",
                            p.display()
                        )));
                    }
                }
            }
            (None, Some(u)) => {
                if a.test_net.is_some() {
                    return Err(usage(
                        "--reseed-proxy reaches the I2P network's reseed servers; a test network \
                         takes --reseed-file or nothing",
                    ));
                }
                check_proxy(u).map_err(|e| usage(format!("--reseed-proxy {u}: {e}")))?;
                Reseed::Proxy(u.clone())
            }
            _ => Reseed::Default,
        };
        // Certificates: needed to check a signed bundle (.su3) of the I2P
        // network; used for router families whenever they are there.
        let certs = match &a.certs {
            Some(c) => {
                let p = std::fs::canonicalize(c)
                    .map_err(|e| start_err(format!("--router-certs {}: {e}", c.display())))?;
                Some(p)
            }
            None => binary
                .parent()
                .map(|d| d.join("certificates"))
                .filter(|d| d.is_dir()),
        };
        let su3 = matches!(
            reseed,
            Reseed::Default | Reseed::Su3File(_) | Reseed::Proxy(_)
        );
        if a.test_net.is_none() && su3 && !certs.as_deref().is_some_and(has_reseed_certs) {
            return Err(start_err(match &certs {
                Some(c) => format!(
                    "{} has no reseed certificates (reseed/*.crt): the router could not check \
                     the reseed bundles; give --router-certs DIR (the router's certificates)",
                    c.display()
                ),
                None => "no reseed certificates: give --router-certs DIR (the router's \
                         certificates directory; default: certificates/ next to the router)"
                    .into(),
            }));
        }
        let loglevel = match a.loglevel.as_deref() {
            None => "error",
            Some(l) => LOGLEVELS.iter().copied().find(|x| *x == l).ok_or_else(|| {
                usage(format!(
                    "--router-loglevel {l}: one of {}",
                    LOGLEVELS.join(", ")
                ))
            })?,
        };
        let log_file = match &a.log_file {
            Some(f) => {
                let parent = f
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                let parent = std::fs::canonicalize(parent)
                    .map_err(|e| start_err(format!("--router-log {}: {e}", f.display())))?;
                Some(parent.join(f.file_name().ok_or_else(|| {
                    usage(format!("--router-log {}: not a file name", f.display()))
                })?))
            }
            None => None,
        };
        let o = RouterOptions {
            binary,
            certs,
            reseed,
            test_net: a.test_net,
            loglevel,
            log_file,
            hidden: a.hidden,
        };
        if let Some(c) = &o.certs {
            conf_path(c, "--router-certs")?;
        }
        match &o.reseed {
            Reseed::Su3File(p) | Reseed::ZipFile(p) => {
                conf_path(p, "--reseed-file")?;
            }
            _ => {}
        }
        Ok(Some(o))
    }

    /// Checks what depends on the profile directory: the paths must fit the
    /// configuration and the socket paths `sun_path`.
    pub fn check_paths(&self, p: &RouterPaths) -> Result<(), ArgError> {
        for (path, what) in [
            (&p.conf, "router configuration"),
            (&p.data, "router data directory"),
            (&p.i2cp, "router I2CP socket"),
            (&p.control, "router control socket"),
        ] {
            conf_path(path, what)?;
        }
        for s in [&p.i2cp, &p.control] {
            if s.as_os_str().len() > SUN_PATH_MAX {
                return Err(start_err(format!(
                    "socket path {} is longer than {SUN_PATH_MAX} bytes; use a shorter --profile path",
                    s.display()
                )));
            }
        }
        Ok(())
    }

    pub fn network(&self) -> &'static str {
        if self.test_net.is_some() {
            "test"
        } else {
            "main"
        }
    }
}

/// The ports i2pd chooses from.
const PORTS: Range<u16> = 9111..30777;

/// Where the router of a test network listens. Several of them run on one
/// machine, and i2pd alone takes one of fewer than a thousand ports (it seeds
/// `rand` with a number below 1000): now and then two have the same one, and the
/// second listens nowhere. This one follows from the profile's directory, so a
/// router that starts again is where it was; `taken` are those of others.
fn test_port(dir: &Path, taken: &BTreeSet<u16>) -> u16 {
    let port = |k: u32| {
        let mut h = DefaultHasher::new();
        (dir, k).hash(&mut h);
        PORTS.start + (h.finish() % PORTS.len() as u64) as u16
    };
    let mut free = (0..1_000).map(port).filter(|p| !taken.contains(p));
    free.next().unwrap_or(PORTS.start)
}

/// The TCP ports somebody listens at on this machine, as Linux tells it:
/// `inimd` opens none, not even to find out.
fn listened_at() -> BTreeSet<u16> {
    let port = |line: &str| {
        let mut f = line.split_whitespace().skip(1);
        let (at, _peer, state) = (f.next()?, f.next()?, f.next()?);
        let port = u16::from_str_radix(at.rsplit_once(':')?.1, 16).ok()?;
        (state == "0A").then_some(port)
    };
    ["/proc/net/tcp", "/proc/net/tcp6"]
        .iter()
        .filter_map(|table| std::fs::read_to_string(table).ok())
        .flat_map(|t| t.lines().filter_map(port).collect::<Vec<_>>())
        .collect()
}

/// The router's configuration (spec §7.8): only INIM's Destinations, I2CP
/// and the control channel on Unix sockets, every F-7 surface off, reseed
/// bundles checked, transit per §7.7. `port`: where it listens, else it chooses
/// for itself. Deterministic: same options, same text.
pub fn config_text(
    o: &RouterOptions,
    p: &RouterPaths,
    transit: &Policy,
    port: Option<u16>,
) -> String {
    let mut c = String::from(
        "# Generated by inimd at every router start (spec §7.8). Edits are overwritten.\n",
    );
    let mut kv = |k: &str, v: &str| {
        c.push_str(k);
        c.push_str(" = ");
        c.push_str(v);
        c.push('\n');
    };
    let path = |x: &Path| x.to_str().unwrap_or_default().to_owned();
    kv("log", "stdout");
    kv("loglevel", o.loglevel);
    if let Some(n) = o.test_net {
        // a test network on loopback (as i2pd-fork/scripts/e1-stand.sh)
        kv("netid", &n.to_string());
        kv("host", "127.0.0.1");
        kv("reservedrange", "false");
        kv("nat", "false");
        kv("bandwidth", "X");
        kv("exploratory.inbound.length", "1");
        kv("exploratory.outbound.length", "1");
        kv("persist.profiles", "false");
        kv("ssu2.enabled", "false");
    } else {
        kv("ssu2.enabled", "true");
    }
    if let Some(n) = port {
        kv("port", &n.to_string());
    }
    kv("ntcp2.enabled", "true");
    kv("ntcp2.published", "true");
    kv("notransit", if transit.enabled { "false" } else { "true" });
    kv("share", &transit.share.to_string());
    if let Some(n) = transit.max_tunnels {
        kv("limits.transittunnels", &n.to_string());
    }
    if o.hidden {
        kv("trust.hidden", "true");
    }
    for k in [
        "httpproxy.enabled",
        "socksproxy.enabled",
        "sam.enabled",
        "bob.enabled",
        "i2pcontrol.enabled",
        "http.enabled",
        "upnp.enabled",
        "addressbook.enabled",
    ] {
        kv(k, "false");
    }
    kv("i2cp.enabled", "true");
    kv("i2cp.unixsocket", &path(&p.i2cp));
    kv("inim.control.unixsocket", &path(&p.control));
    kv("reseed.verify", "true");
    if let Some(certs) = &o.certs {
        kv("certsdir", &path(certs));
    }
    if o.test_net.is_some() {
        kv("reseed.urls", "");
    }
    match &o.reseed {
        Reseed::Default => {}
        Reseed::Su3File(f) => kv("reseed.file", &path(f)),
        Reseed::ZipFile(f) => kv("reseed.zipfile", &path(f)),
        Reseed::Proxy(u) => kv("reseed.proxy", u),
    }
    c
}

/// The wait before restart `n` (n ≥ 1): 1, 2, 4 … 60 s.
pub fn backoff_s(n: u32) -> u64 {
    match n {
        0 | 1 => 1,
        n if n >= 7 => BACKOFF_MAX_S,
        n => (1u64 << (n - 1)).min(BACKOFF_MAX_S),
    }
}

/// Is this `/proc/<pid>/cmdline` a router run with our configuration?
pub fn is_our_router(cmdline: &[u8], conf_arg: &[u8]) -> bool {
    cmdline.split(|b| *b == 0).any(|a| a == conf_arg)
}

/// Without terminal colour sequences (`ESC [ … letter`): i2pd colours its
/// log levels on stdout.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' && it.peek() == Some(&'[') {
            it.next();
            for d in it.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The last lines of the router's output.
#[derive(Debug, Default)]
pub struct Ring {
    lines: VecDeque<String>,
}

impl Ring {
    pub fn push(&mut self, raw: &[u8]) {
        let mut s = strip_ansi(&String::from_utf8_lossy(raw))
            .trim_end()
            .to_owned();
        if s.is_empty() {
            return;
        }
        if s.len() > RING_LINE_MAX {
            let mut cut = RING_LINE_MAX;
            while !s.is_char_boundary(cut) {
                cut -= 1;
            }
            s.truncate(cut);
        }
        if self.lines.len() == RING_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(s);
    }

    /// The reason of a failed start: the router's last `INIM fork` line (the
    /// refusals of F-7 and F-8 say so), else its last line.
    pub fn reason(&self) -> Option<String> {
        self.lines
            .iter()
            .rev()
            .find_map(|l| l.find("INIM fork").map(|i| l[i..].to_owned()))
            .or_else(|| self.lines.back().cloned())
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.lines.len()
    }
}

/// The router's transit state as it reads it back (F-6 `transit.get`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transit {
    pub enabled: bool,
    pub share: u64,
    pub max_tunnels: u64,
    pub transit_tunnels: u64,
    /// The router in its network, in the same answer (F-14; `None`: a router
    /// before that).
    pub standing: Option<Standing>,
}

impl Transit {
    /// Whether that is what it is to have.
    pub fn is(&self, want: &Policy) -> bool {
        self.enabled == want.enabled
            && self.share == u64::from(want.share)
            && (want.max_tunnels).is_none_or(|n| self.max_tunnels == u64::from(n))
    }

    pub fn json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "share_percent": self.share,
            "max_tunnels": self.max_tunnels,
            "transit_tunnels": self.transit_tunnels,
        })
    }
}

/// How a router stands in its network: other routers it knows, those of them
/// it may open a session to, those it has one with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Standing {
    pub routers: u64,
    pub reachable: u64,
    pub sessions: u64,
}

impl Standing {
    /// Why nothing gets through: a code and a sentence. A router that has just
    /// started is given a minute to connect.
    pub fn problem(&self, hidden: bool, ready_for: Duration) -> Option<(&'static str, String)> {
        let n = self.routers;
        if self.sessions > 0 || ready_for < CONNECT_WITHIN {
            None
        } else if n == 0 {
            Some((
                "no_routers",
                "it knows no other router: the reseed gave none".into(),
            ))
        } else if self.reachable == 0 && hidden {
            Some((
                "no_neighbours",
                format!(
                    "of the {n} routers it knows none can be the neighbour of a hidden router \
                     (an address of its own, no floodfill)"
                ),
            ))
        } else {
            Some((
                "not_connected",
                format!("it knows {n} routers and has no connection to any"),
            ))
        }
    }
}

fn transit_from(m: &Map) -> Result<Transit, String> {
    let b = |k: &str| m.get(&Key::from(k)).and_then(Cbor::as_bool);
    let u = |k: &str| m.get(&Key::from(k)).and_then(Cbor::as_uint);
    match (
        b("enabled"),
        u("share"),
        u("max_tunnels"),
        u("transit_tunnels"),
    ) {
        (Some(enabled), Some(share), Some(max_tunnels), Some(transit_tunnels)) => Ok(Transit {
            enabled,
            share,
            max_tunnels,
            transit_tunnels,
            standing: match (u("routers"), u("reachable"), u("sessions")) {
                (Some(routers), Some(reachable), Some(sessions)) => Some(Standing {
                    routers,
                    reachable,
                    sessions,
                }),
                _ => None,
            },
        }),
        _ => Err("transit.get: unexpected answer".into()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    WaitingForInitialize,
    Starting,
    Ready,
    Restarting,
    Stopping,
    Stopped,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            State::WaitingForInitialize => "waiting_for_initialize",
            State::Starting => "starting",
            State::Ready => "ready",
            State::Restarting => "restarting",
            State::Stopping => "stopping",
            State::Stopped => "stopped",
        }
    }
}

#[derive(Debug)]
struct Snapshot {
    state: State,
    pid: Option<u32>,
    ready_at: Option<Instant>,
    next_start_at: Option<Instant>,
    restarts: u64,
    leftovers_stopped: u64,
    last_exit: Option<String>,
    last_error: Option<String>,
    hello: Option<(String, String)>,
    transit: Option<Transit>,
    /// Somebody has waited in vain for it to take a setting.
    mute: bool,
    /// The running router's output (its last line is shown while it starts).
    ring: Option<Arc<Mutex<Ring>>>,
    started_at: Option<Instant>,
}

/// The router of this daemon: its options, paths and state.
#[derive(Debug)]
pub struct Router {
    opts: RouterOptions,
    paths: RouterPaths,
    /// What the user says of transit.
    keeper: Arc<Keeper>,
    snap: Mutex<Snapshot>,
}

impl Router {
    pub fn new(opts: RouterOptions, paths: RouterPaths, keeper: Arc<Keeper>) -> Arc<Router> {
        Arc::new(Router {
            opts,
            paths,
            keeper,
            snap: Mutex::new(Snapshot {
                state: State::WaitingForInitialize,
                pid: None,
                ready_at: None,
                next_start_at: None,
                restarts: 0,
                leftovers_stopped: 0,
                last_exit: None,
                last_error: None,
                hello: None,
                transit: None,
                mute: false,
                ring: None,
                started_at: None,
            }),
        })
    }

    fn update(&self, f: impl FnOnce(&mut Snapshot)) {
        if let Ok(mut s) = self.snap.lock() {
            f(&mut s);
        }
    }

    /// Is it ready, and does it answer as far as is known?
    pub fn answers(&self) -> bool {
        (self.snap.lock()).is_ok_and(|s| s.state == State::Ready && !s.mute)
    }

    /// It has not answered in time; until it does, or another one starts.
    pub fn does_not_answer(&self) {
        self.update(|s| s.mute = true);
    }

    /// The router's transit state when it is ready.
    pub fn transit(&self) -> Option<Transit> {
        self.snap
            .lock()
            .ok()
            .filter(|s| s.state == State::Ready)
            .and_then(|s| s.transit)
    }

    /// The `transport` section of `info`.
    pub fn info_json(&self) -> Value {
        let Ok(s) = self.snap.lock() else {
            return json!({ "status": "error", "detail": "router state unavailable" });
        };
        let now = Instant::now();
        let net = match self.opts.test_net {
            Some(n) => format!("test network {n}"),
            None => "I2P network".to_owned(),
        };
        let pid = s.pid.map(|p| p.to_string()).unwrap_or_else(|| "-".into());
        let next_in = s
            .next_start_at
            .map(|t| t.saturating_duration_since(now).as_secs());
        // while it starts (a first start waits for its reseed): its last line
        let last_line = s
            .ring
            .as_ref()
            .filter(|_| s.state == State::Starting)
            .and_then(|r| r.lock().ok().and_then(|g| g.lines.back().cloned()));
        let starting_for = s
            .started_at
            .filter(|_| s.state == State::Starting)
            .map(|t| now.saturating_duration_since(t).as_secs());
        let ready_for = s
            .ready_at
            .filter(|_| s.state == State::Ready)
            .map(|t| now.saturating_duration_since(t));
        let standing = ready_for.and(s.transit).and_then(|t| t.standing);
        let problem = standing
            .zip(ready_for)
            .and_then(|(st, f)| st.problem(self.opts.hidden, f));
        let detail = match s.state {
            State::WaitingForInitialize => {
                "the router starts when the profile is initialized".to_owned()
            }
            State::Starting => format!(
                "router starting for {} s (pid {pid}, {net}; a first start waits for its reseed)",
                starting_for.unwrap_or(0)
            ),
            State::Ready => {
                let (i, v) = s.hello.clone().unwrap_or_default();
                let mut d = format!("router ready (pid {pid}, {i} {v}, {net})");
                if let Some((_, why)) = &problem {
                    d.push_str(", not connected: ");
                    d.push_str(why);
                }
                d
            }
            State::Restarting => format!(
                "router {}; restart in {} s",
                s.last_exit.as_deref().unwrap_or("stopped"),
                next_in.unwrap_or(0)
            ),
            State::Stopping => "router stopping".to_owned(),
            State::Stopped => "router stopped".to_owned(),
        };
        json!({
            "status": s.state.as_str(),
            "detail": detail,
            "router": {
                "pid": s.pid,
                "network": self.opts.network(),
                "netid": self.opts.test_net.unwrap_or(2),
                "reseed": self.opts.reseed.name(),
                "hidden": self.opts.hidden,
                "implementation": s.hello.as_ref().map(|h| h.0.clone()),
                "version": s.hello.as_ref().map(|h| h.1.clone()),
                "ready_for_s": ready_for.map(|d| d.as_secs()),
                "routers": standing.map(|n| json!({
                    "known": n.routers,
                    "reachable": n.reachable,
                    "connected": n.sessions,
                })),
                "problem": problem.as_ref().map(|(code, _)| *code),
                "starting_for_s": starting_for,
                "last_line": last_line,
                "restarts": s.restarts,
                "next_start_in_s": next_in.filter(|_| s.state == State::Restarting),
                "last_exit": s.last_exit,
                "last_error": s.last_error,
                "leftovers_stopped": s.leftovers_stopped,
                "i2cp_socket": self.paths.i2cp,
                "control_socket": self.paths.control,
                "transit": s.transit.filter(|_| s.state == State::Ready).map(|t| t.json()),
            },
        })
    }
}

enum Outcome {
    /// The daemon stops; the router is stopped.
    Stopped,
    /// The router exited or was killed; it had been ready this long.
    Exited(Duration),
}

/// Runs the router until `stop` turns true: waits for `go` (the profile is
/// initialized), then starts, watches and restarts it.
pub async fn supervise(
    r: Arc<Router>,
    mut go: watch::Receiver<bool>,
    mut stop: watch::Receiver<bool>,
) {
    let started = tokio::select! {
        g = go.wait_for(|g| *g) => g.is_ok(),
        _ = stop.wait_for(|s| *s) => false,
    };
    if !started {
        r.update(|s| s.state = State::Stopped);
        return;
    }
    let mut failures: u32 = 0;
    loop {
        match run_once(&r, &mut stop).await {
            Outcome::Stopped => {
                r.update(|s| {
                    s.state = State::Stopped;
                    s.pid = None;
                });
                tracing::info!("router stopped");
                return;
            }
            Outcome::Exited(ready_for) => {
                failures = if ready_for >= STABLE_AFTER {
                    1
                } else {
                    failures.saturating_add(1)
                };
                let wait = Duration::from_secs(backoff_s(failures));
                r.update(|s| {
                    s.state = State::Restarting;
                    s.pid = None;
                    s.next_start_at = Some(Instant::now() + wait);
                });
                tracing::warn!(wait_s = wait.as_secs(), "router restarts");
                let stopped = tokio::select! {
                    _ = tokio::time::sleep(wait) => false,
                    _ = stop.wait_for(|s| *s) => true,
                };
                if stopped {
                    r.update(|s| {
                        s.state = State::Stopped;
                        s.next_start_at = None;
                    });
                    return;
                }
                r.update(|s| {
                    s.restarts += 1;
                    s.next_start_at = None;
                });
            }
        }
    }
}

fn describe_exit(st: &std::io::Result<ExitStatus>) -> String {
    match st {
        Ok(st) => match (st.code(), st.signal()) {
            (Some(c), _) => format!("exited with status {c}"),
            (None, Some(sig)) => format!("ended by signal {sig}"),
            _ => "exited".to_owned(),
        },
        Err(e) => format!("could not be waited for: {e}"),
    }
}

/// Creates the router's directories and writes its configuration.
fn prepare(r: &Router) -> std::io::Result<()> {
    for d in [&r.paths.dir, &r.paths.data] {
        if !d.exists() {
            std::fs::DirBuilder::new().mode(0o700).create(d)?;
        }
        let md = std::fs::symlink_metadata(d)?;
        if !md.is_dir() || md.uid() != rustix::process::geteuid().as_raw() {
            return Err(std::io::Error::other(format!(
                "{} is not a directory of this user",
                d.display()
            )));
        }
        if md.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    let (_, transit) = r.keeper.wanted();
    // (a hidden router listens nowhere)
    let port = (r.opts.test_net.is_some() && !r.opts.hidden)
        .then(|| test_port(&r.paths.dir, &listened_at()));
    let text = config_text(&r.opts, &r.paths, &transit, port);
    inim_core::profile::write_atomic(&r.paths.conf, text.as_bytes())
        .map_err(|e| std::io::Error::other(e.to_string()))
}

fn proc_alive_ours(pid: u32, conf_arg: &[u8]) -> bool {
    std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| is_our_router(&c, conf_arg))
}

/// Stops a router that an earlier inimd of this profile left running (that
/// inimd was killed): the profile lock says no other inimd owns it, the pid
/// file names the process, its command line names our configuration.
async fn reap_leftover(r: &Router) {
    let Ok(text) = std::fs::read_to_string(&r.paths.pidfile) else {
        return;
    };
    let Ok(pid) = text.trim().parse::<u32>() else {
        return;
    };
    let conf = r.paths.conf_arg();
    let conf = conf.as_encoded_bytes();
    if pid == std::process::id() || !proc_alive_ours(pid, conf) {
        return;
    }
    let owned = std::fs::metadata(format!("/proc/{pid}"))
        .is_ok_and(|m| m.uid() == rustix::process::geteuid().as_raw());
    let Some(p) = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    else {
        return;
    };
    if !owned {
        return;
    }
    tracing::warn!(
        pid,
        "stopping a router left over from an earlier inimd of this profile"
    );
    let _ = rustix::process::kill_process(p, rustix::process::Signal::TERM);
    for (limit, kill) in [(STOP_GRACE, true), (KILL_WAIT, false)] {
        let until = Instant::now() + limit;
        while Instant::now() < until && proc_alive_ours(pid, conf) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if !proc_alive_ours(pid, conf) {
            break;
        }
        if kill {
            let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
        }
    }
    r.update(|s| s.leftovers_stopped += 1);
}

fn spawn(r: &Router) -> std::io::Result<Child> {
    Command::new(&r.opts.binary)
        .arg(r.paths.conf_arg())
        .arg(r.paths.datadir_arg())
        .current_dir(&r.paths.dir)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // its own process group: a terminal's Ctrl-C reaches inimd only,
        // which stops the router itself (SIGINT would start i2pd's
        // ten-minute graceful shutdown)
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
}

type LogFile = Arc<Mutex<Option<std::fs::File>>>;

fn drain<R: AsyncRead + Unpin + Send + 'static>(
    out: R,
    ring: Arc<Mutex<Ring>>,
    log: LogFile,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        use std::io::Write;
        let mut rd = BufReader::new(out);
        let mut line = Vec::new();
        loop {
            line.clear();
            match rd.read_until(b'\n', &mut line).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if let Ok(mut f) = log.lock()
                        && let Some(f) = f.as_mut()
                    {
                        let _ = f.write_all(&line);
                        if !line.ends_with(b"\n") {
                            let _ = f.write_all(b"\n");
                        }
                    }
                    if let Ok(mut g) = ring.lock() {
                        g.push(&line);
                    }
                }
            }
        }
    })
}

fn open_log(r: &Router) -> LogFile {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let f = r.opts.log_file.as_ref().and_then(|p| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(p)
            .map_err(|e| tracing::warn!(error = %e, "router log file"))
            .ok()
    });
    let f = f.map(|mut f| {
        let _ = writeln!(f, "--- inimd: router start ---");
        f
    });
    Arc::new(Mutex::new(f))
}

fn is_socket(p: &Path) -> bool {
    use std::os::unix::fs::FileTypeExt;
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_socket())
}

/// The router's transit state, and the number of the setting it is of.
#[derive(Debug, Clone, Copy)]
struct Look {
    transit: Transit,
    setting: u64,
}

/// Asks the router how it has transit, and tells it what it is to have if that
/// is something else. An error too when it still has something else then.
async fn look(c: &mut Control<UnixStream>, keeper: &Keeper) -> Result<Look, String> {
    let (setting, want) = keeper.wanted();
    let mut transit = transit_from(&c.transit_get().await.map_err(|e| e.to_string())?)?;
    if !transit.is(&want) {
        let max = want.max_tunnels.map_or(transit.max_tunnels, u64::from);
        let m = c
            .transit_set(want.enabled, want.share.into(), max)
            .await
            .map_err(|e| format!("transit.set: {e}"))?;
        let now = transit_from(&m)?;
        if !now.is(&want) {
            return Err(format!("transit.set: it has {now:?} now"));
        }
        tracing::info!(
            enabled = now.enabled,
            share = now.share,
            "router told of transit"
        );
        transit = Transit {
            standing: now.standing.or(transit.standing),
            ..now
        };
    }
    Ok(Look { transit, setting })
}

/// Ready = both sockets exist, the control channel answers `hello`, and the
/// router relays as it is to.
async fn probe(r: &Router) -> Result<(Control<UnixStream>, Look), String> {
    let p = &r.paths;
    if !is_socket(&p.i2cp) || !is_socket(&p.control) {
        return Err("sockets not there yet".into());
    }
    let s = UnixStream::connect(&p.control)
        .await
        .map_err(|e| e.to_string())?;
    let mut c = Control::connect(s).await.map_err(|e| e.to_string())?;
    let l = look(&mut c, &r.keeper).await?;
    Ok((c, l))
}

async fn health(ctl: &mut Option<Control<UnixStream>>, r: &Router) -> Result<Look, String> {
    let done = tokio::time::timeout(HEALTH_TIMEOUT, async {
        if ctl.is_none() {
            let s = UnixStream::connect(&r.paths.control)
                .await
                .map_err(|e| e.to_string())?;
            *ctl = Some(Control::connect(s).await.map_err(|e| e.to_string())?);
        }
        match ctl.as_mut() {
            Some(c) => look(c, &r.keeper).await,
            None => Err("no control connection".to_owned()),
        }
    })
    .await
    .unwrap_or_else(|_| Err("no answer".into()));
    if done.is_err() {
        *ctl = None;
    }
    done
}

async fn stop_child(child: &mut Child) {
    if let Some(p) = child
        .id()
        .and_then(|id| i32::try_from(id).ok())
        .and_then(rustix::process::Pid::from_raw)
    {
        let _ = rustix::process::kill_process(p, rustix::process::Signal::TERM);
        if tokio::time::timeout(STOP_GRACE, child.wait()).await.is_ok() {
            return;
        }
        tracing::warn!(
            "router did not stop within {} s; killed",
            STOP_GRACE.as_secs()
        );
    }
    kill_now(child).await;
}

async fn kill_now(child: &mut Child) {
    let _ = child.start_kill();
    let _ = tokio::time::timeout(KILL_WAIT, child.wait()).await;
}

async fn finish_drains(hs: Vec<tokio::task::JoinHandle<()>>) {
    let _ = tokio::time::timeout(Duration::from_secs(1), async {
        for h in hs {
            let _ = h.await;
        }
    })
    .await;
}

enum Tick {
    Exit(std::io::Result<ExitStatus>),
    Stop,
    Probe(Result<(Control<UnixStream>, Look), String>),
    Health(Result<Look, String>),
}

async fn run_once(r: &Router, stop: &mut watch::Receiver<bool>) -> Outcome {
    reap_leftover(r).await;
    if let Err(e) = prepare(r) {
        tracing::error!(error = %e, "router not started");
        r.update(|s| {
            s.last_exit = Some(format!("not started: {e}"));
            s.last_error = None;
        });
        return Outcome::Exited(Duration::ZERO);
    }
    let mut child = match spawn(r) {
        Ok(c) => c,
        Err(e) => {
            tracing::error!(error = %e, "router not started");
            r.update(|s| {
                s.last_exit = Some(format!("not started: {e}"));
                s.last_error = None;
            });
            return Outcome::Exited(Duration::ZERO);
        }
    };
    let pid = child.id();
    let ring = Arc::new(Mutex::new(Ring::default()));
    let log = open_log(r);
    let mut drains = Vec::new();
    if let Some(o) = child.stdout.take() {
        drains.push(drain(o, ring.clone(), log.clone()));
    }
    if let Some(e) = child.stderr.take() {
        drains.push(drain(e, ring.clone(), log.clone()));
    }
    r.update(|s| {
        s.state = State::Starting;
        s.pid = pid;
        s.ready_at = None;
        s.hello = None;
        s.transit = None;
        s.mute = false;
        s.ring = Some(ring.clone());
        s.started_at = Some(Instant::now());
    });
    tracing::info!(
        pid,
        network = r.opts.network(),
        reseed = r.opts.reseed.name(),
        "router started"
    );
    let t0 = Instant::now();

    // Until ready.
    let (ctl, first) = loop {
        let tick = tokio::select! {
            st = child.wait() => Tick::Exit(st),
            _ = stop.wait_for(|s| *s) => Tick::Stop,
            p = async { tokio::time::sleep(READY_POLL).await; probe(r).await } => Tick::Probe(p),
        };
        match tick {
            Tick::Exit(st) => {
                finish_drains(drains).await;
                let why = describe_exit(&st);
                let reason = ring.lock().ok().and_then(|g| g.reason());
                tracing::error!(pid, error = ?reason, "router {why} before it was ready");
                r.update(|s| {
                    s.last_exit = Some(format!("{why} before it was ready"));
                    s.last_error = reason;
                });
                return Outcome::Exited(Duration::ZERO);
            }
            Tick::Stop => {
                r.update(|s| s.state = State::Stopping);
                stop_child(&mut child).await;
                finish_drains(drains).await;
                return Outcome::Stopped;
            }
            Tick::Probe(Ok(x)) => break x,
            Tick::Probe(Err(_)) | Tick::Health(_) => {
                if t0.elapsed() >= READY_TIMEOUT {
                    kill_now(&mut child).await;
                    finish_drains(drains).await;
                    tracing::error!(
                        pid,
                        "router not ready in {} s; killed",
                        READY_TIMEOUT.as_secs()
                    );
                    r.update(|s| {
                        s.last_exit = Some(format!(
                            "not ready in {} s (killed)",
                            READY_TIMEOUT.as_secs()
                        ));
                        s.last_error = None;
                    });
                    return Outcome::Exited(Duration::ZERO);
                }
            }
        }
    };
    let hello = (ctl.router().0.to_owned(), ctl.router().1.to_owned());
    let ready_at = Instant::now();
    tracing::info!(
        pid,
        seconds = t0.elapsed().as_secs(),
        router = %format!("{} {}", hello.0, hello.1),
        "router ready"
    );
    r.update(|s| {
        s.state = State::Ready;
        s.ready_at = Some(ready_at);
        s.hello = Some(hello);
        s.transit = Some(first.transit);
    });
    r.keeper.told(first.setting);

    // Ready: watch it, every so often and when there is a new setting.
    let mut ctl = Some(ctl);
    let mut fails = 0u32;
    let mut settings = r.keeper.settings();
    let mut has = first.setting;
    let mut next = Instant::now() + HEALTH_EVERY;
    loop {
        let mut due = false;
        let tick = tokio::select! {
            st = child.wait() => Tick::Exit(st),
            _ = stop.wait_for(|s| *s) => Tick::Stop,
            h = async {
                tokio::select! {
                    () = tokio::time::sleep_until(next.into()) => due = true,
                    _ = settings.wait_for(|n| *n > has) => {}
                }
                health(&mut ctl, r).await
            } => Tick::Health(h),
        };
        match tick {
            Tick::Exit(st) => {
                finish_drains(drains).await;
                let why = describe_exit(&st);
                tracing::error!(pid, "router {why}");
                r.update(|s| {
                    s.last_exit = Some(why);
                    s.last_error = None;
                });
                return Outcome::Exited(ready_at.elapsed());
            }
            Tick::Stop => {
                drop(ctl);
                r.update(|s| s.state = State::Stopping);
                stop_child(&mut child).await;
                finish_drains(drains).await;
                return Outcome::Stopped;
            }
            Tick::Health(Ok(l)) => {
                fails = 0;
                r.update(|s| {
                    s.transit = Some(l.transit);
                    s.mute = false;
                });
                has = l.setting;
                r.keeper.told(has);
                next = Instant::now() + HEALTH_EVERY;
            }
            // A setting that it did not take is left to the next look: only
            // the looks that are due count against it.
            Tick::Health(Err(e)) if !due => {
                tracing::warn!(pid, error = %e, "router not told of transit");
                has = r.keeper.wanted().0;
            }
            Tick::Health(Err(e)) | Tick::Probe(Err(e)) => {
                fails += 1;
                next = Instant::now() + HEALTH_EVERY;
                tracing::warn!(pid, fails, error = %e, "router does not answer");
                if fails >= HEALTH_FAILS {
                    kill_now(&mut child).await;
                    finish_drains(drains).await;
                    tracing::error!(pid, "router unresponsive; killed");
                    r.update(|s| {
                        s.last_exit = Some(format!(
                            "unresponsive ({HEALTH_FAILS} checks failed; killed)"
                        ));
                        s.last_error = None;
                    });
                    return Outcome::Exited(ready_at.elapsed());
                }
            }
            Tick::Probe(Ok(_)) => {}
        }
    }
}

#[cfg(test)]
mod tests;

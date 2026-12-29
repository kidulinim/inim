//! inimd runs the fork's router (Phase 4 WP5a): rows RD1 … RD9 of
//! docs/plans/p4-test-matrix.md. Ignored: they need the router binary, run
//! by crates/ci/p4-stand.sh in job p4-stand:
//!
//!   INIM_TEST_ROUTER        the fork's i2pd (CI: the test-hook build)
//!   INIM_TEST_ROUTER_CERTS  its certificates directory (contrib/certificates)
//!   INIM_STAND_OUT          report directory: p4-wp5.txt (one line per row),
//!                           wp5/<row>/inimd.log and router.log
//!
//! No router here reaches another host: the test network has no peers and
//! no reseed server; RD9's reseed proxy refuses.

use std::io::Write;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use inim_ipc::{Client, InitializeParams, NoParams};
use rustix::process::{Pid, Signal, kill_process};
use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_inimd");
const TEST_NET: &str = "77";
/// Ports of the stock surfaces F-7 strips (HTTP and SOCKS proxy, SAM, web
/// console, I2CP, BOB, I2PControl).
const STOCK_PORTS: [u16; 7] = [4444, 4447, 7656, 7070, 7654, 2827, 7650];

fn router_bin() -> PathBuf {
    PathBuf::from(std::env::var_os("INIM_TEST_ROUTER").expect("INIM_TEST_ROUTER (fork i2pd)"))
}

fn router_certs() -> PathBuf {
    PathBuf::from(
        std::env::var_os("INIM_TEST_ROUTER_CERTS").expect("INIM_TEST_ROUTER_CERTS (certificates)"),
    )
}

/// Logs of one row: under INIM_STAND_OUT/wp5/<row>/ when set, else the temp dir.
fn log_dir(row: &str, tmp: &Path) -> PathBuf {
    let d = match std::env::var_os("INIM_STAND_OUT") {
        Some(o) => PathBuf::from(o).join("wp5").join(row),
        None => tmp.join("logs"),
    };
    std::fs::create_dir_all(&d).expect("log dir");
    d
}

fn report(row: &str, facts: &str) {
    let line = format!("WP5 {row} PASS {facts}");
    println!("{line}");
    if let Some(o) = std::env::var_os("INIM_STAND_OUT") {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(PathBuf::from(o).join("p4-wp5.txt"))
            .expect("p4-wp5.txt");
        writeln!(f, "{line}").expect("write");
    }
}

struct Daemon {
    child: Child,
    dir: PathBuf,
    log: PathBuf,
}

impl Daemon {
    fn start(dir: &Path, logs: &Path, extra: &[&str]) -> Daemon {
        let log = logs.join("inimd.log");
        let f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
            .expect("log");
        let child = Command::new(BIN)
            .arg("--profile")
            .arg(dir)
            .arg("--router")
            .arg(router_bin())
            .arg("--router-log")
            .arg(logs.join("router.log"))
            .arg("--router-loglevel")
            .arg("info")
            .args(extra)
            .stdin(Stdio::null())
            .stdout(f.try_clone().expect("dup"))
            .stderr(f)
            .spawn()
            .expect("spawn inimd");
        let d = Daemon {
            child,
            dir: dir.to_owned(),
            log,
        };
        // ready = it answers (a killed inimd leaves its socket and token)
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let up = inim_ipc::read_token(&dir.join("ipc.token"))
                .ok()
                .and_then(|tok| {
                    let mut c =
                        Client::connect(&dir.join("inimd.sock"), Duration::from_secs(5)).ok()?;
                    c.hello(&tok, "rd").ok()
                })
                .is_some();
            if up {
                break;
            }
            assert!(Instant::now() < deadline, "inimd not ready:\n{}", d.log());
            std::thread::sleep(Duration::from_millis(50));
        }
        d
    }

    fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    fn client(&self) -> Client {
        let token = inim_ipc::read_token(&self.dir.join("ipc.token")).expect("token");
        let mut c = Client::connect(&self.dir.join("inimd.sock"), Duration::from_secs(60))
            .expect("connect");
        c.hello(&token, "rd").expect("hello");
        c
    }

    fn info(&self) -> Value {
        self.client().call("info", &NoParams {}).expect("info")
    }

    fn transport(&self) -> Value {
        self.info()["transport"].clone()
    }

    fn initialize(&self, key: &Path) {
        self.client()
            .call(
                "initialize",
                &InitializeParams {
                    mode: "keyfile".into(),
                    passphrase: None,
                    keyfile: Some(key.to_string_lossy().into_owned()),
                    lock_timeout_s: None,
                },
            )
            .expect("initialize");
    }

    /// Waits until `transport` satisfies `f`; returns it.
    fn wait(&self, what: &str, limit: Duration, f: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + limit;
        loop {
            let t = self.transport();
            if f(&t) {
                return t;
            }
            assert!(
                Instant::now() < deadline,
                "{what}: not within {} s; transport {t:#}\ninimd log:\n{}",
                limit.as_secs(),
                self.log()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn wait_ready(&self, limit: Duration) -> Value {
        self.wait("router ready", limit, |t| t["status"] == "ready")
    }

    fn stop(mut self) -> std::process::ExitStatus {
        let _ = self.client().call("shutdown", &NoParams {});
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(s) = self.child.try_wait().expect("wait") {
                return s;
            }
            assert!(
                Instant::now() < deadline,
                "inimd did not stop:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // a failed row must not leave a router: SIGTERM to inimd stops it
        if let Ok(None) = self.child.try_wait() {
            if let Some(p) = Pid::from_raw(self.child.id() as i32) {
                let _ = kill_process(p, Signal::TERM);
            }
            let deadline = Instant::now() + Duration::from_secs(20);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = self.child.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// A profile directory with a short path (the router's sockets must fit
/// sun_path).
fn profile() -> (tempfile::TempDir, PathBuf) {
    let t = tempfile::Builder::new()
        .prefix("rd")
        .tempdir_in("/tmp")
        .expect("tmp");
    let dir = t.path().join("p");
    (t, dir)
}

fn pid_of(t: &Value) -> u32 {
    t["router"]["pid"].as_u64().expect("router pid") as u32
}

fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
        && std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .map(|s| {
                !s.rsplit(')')
                    .next()
                    .unwrap_or("")
                    .trim_start()
                    .starts_with('Z')
            })
            .unwrap_or(false)
}

fn signal(pid: u32, s: Signal) {
    kill_process(Pid::from_raw(pid as i32).expect("pid"), s).expect("kill");
}

fn wait_gone(pid: u32, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if !alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    !alive(pid)
}

fn cmdline(pid: u32) -> Vec<String> {
    std::fs::read(format!("/proc/{pid}/cmdline"))
        .unwrap_or_default()
        .split(|b| *b == 0)
        .filter(|a| !a.is_empty())
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect()
}

/// Processes whose command line carries this `--conf=` argument.
fn routers_with(conf_arg: &str) -> Vec<u32> {
    std::fs::read_dir("/proc")
        .expect("proc")
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|p| alive(*p) && cmdline(*p).iter().any(|a| a == conf_arg))
        .collect()
}

fn conf_arg(dir: &Path) -> String {
    format!("--conf={}", dir.join("router").join("i2pd.conf").display())
}

/// The sockets of a process: TCP listening ports, TCP connections (remote
/// IPv4 address, hex as in /proc), UDP sockets, Unix listening paths.
#[derive(Debug, Default)]
struct Sockets {
    tcp_listen: Vec<u16>,
    tcp_remote: Vec<String>,
    udp: Vec<u16>,
    unix_listen: Vec<String>,
}

fn sockets(pid: u32) -> Sockets {
    let inodes: Vec<String> = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .expect("fd dir")
        .flatten()
        .filter_map(|e| std::fs::read_link(e.path()).ok())
        .filter_map(|l| {
            let l = l.to_string_lossy().into_owned();
            l.strip_prefix("socket:[")
                .and_then(|r| r.strip_suffix(']'))
                .map(str::to_owned)
        })
        .collect();
    let rows = |f: &str| -> Vec<Vec<String>> {
        std::fs::read_to_string(f)
            .unwrap_or_default()
            .lines()
            .skip(1)
            .map(|l| l.split_whitespace().map(str::to_owned).collect())
            .collect()
    };
    let port = |a: &str| u16::from_str_radix(a.rsplit(':').next().unwrap_or("0"), 16).unwrap_or(0);
    let mut s = Sockets::default();
    for f in ["/proc/net/tcp", "/proc/net/tcp6"] {
        for r in rows(f) {
            if r.len() > 9 && inodes.contains(&r[9]) {
                if r[3] == "0A" {
                    s.tcp_listen.push(port(&r[1]));
                } else {
                    s.tcp_remote.push(r[2].clone());
                }
            }
        }
    }
    for f in ["/proc/net/udp", "/proc/net/udp6"] {
        for r in rows(f) {
            if r.len() > 9 && inodes.contains(&r[9]) {
                s.udp.push(port(&r[1]));
            }
        }
    }
    for r in rows("/proc/net/unix") {
        // flags 00010000 = __SO_ACCEPTCON (listening)
        if r.len() > 7 && inodes.contains(&r[6]) && r[3] == "00010000" {
            s.unix_listen.push(r[7].clone());
        }
    }
    s.unix_listen.sort();
    s
}

/// An IPv4 remote address of /proc/net/tcp ("0100007F:1F90") on loopback or
/// unspecified.
fn loopback(rem: &str) -> bool {
    let ip = rem.split(':').next().unwrap_or("");
    ip == "00000000" || ip.ends_with("7F") || ip == "00000000000000000000000001000000"
}

fn check_unix_listeners(s: &Sockets, dir: &Path) {
    let mut want = vec![
        dir.join("router/ctl.sock").display().to_string(),
        dir.join("router/i2cp.sock").display().to_string(),
    ];
    want.sort();
    assert_eq!(s.unix_listen, want, "the router's Unix listeners");
}

fn mode(p: &Path) -> u32 {
    std::fs::symlink_metadata(p)
        .expect("stat")
        .permissions()
        .mode()
        & 0o777
}

/// RD1: start on an initialized profile; the process, its files and sockets.
#[test]
#[ignore = "needs the fork router (job p4-stand)"]
fn rd1_start_files_process() {
    let (t, dir) = profile();
    let logs = log_dir("RD1", t.path());
    let d = Daemon::start(&dir, &logs, &["--test-net", TEST_NET]);
    d.initialize(&t.path().join("k.kek"));
    let t0 = Instant::now();
    let tr = d.wait_ready(Duration::from_secs(60));
    let secs = t0.elapsed().as_secs_f64();
    let pid = pid_of(&tr);
    let r = &tr["router"];
    assert_eq!(r["implementation"], "i2pd-inim", "{tr:#}");
    assert_eq!(r["network"], "test");
    assert_eq!(r["netid"], 77);
    assert_eq!(r["reseed"], "default");
    assert_eq!(r["restarts"], 0);
    // the process: argv, its own process group, empty environment
    let bin = std::fs::canonicalize(router_bin()).expect("canon");
    assert_eq!(
        cmdline(pid),
        vec![
            bin.display().to_string(),
            conf_arg(&dir),
            format!("--datadir={}", dir.join("router/data").display()),
        ]
    );
    let pgid = rustix::process::getpgid(Pid::from_raw(pid as i32)).expect("pgid");
    let own = rustix::process::getpgid(Pid::from_raw(d.child.id() as i32)).expect("pgid");
    assert_eq!(Pid::as_raw(Some(pgid)) as u32, pid, "own process group");
    assert_ne!(pgid, own);
    let env = std::fs::read(format!("/proc/{pid}/environ")).expect("environ");
    assert!(env.is_empty(), "empty environment, got {} bytes", env.len());
    // files
    let rdir = dir.join("router");
    assert_eq!(mode(&rdir), 0o700);
    assert_eq!(mode(&rdir.join("data")), 0o700);
    assert_eq!(mode(&rdir.join("i2pd.conf")), 0o600);
    let conf = std::fs::read_to_string(rdir.join("i2pd.conf")).expect("conf");
    for l in [
        "log = stdout",
        "netid = 77",
        "ssu2.enabled = false",
        "httpproxy.enabled = false",
        "socksproxy.enabled = false",
        "sam.enabled = false",
        "bob.enabled = false",
        "i2pcontrol.enabled = false",
        "http.enabled = false",
        "upnp.enabled = false",
        "addressbook.enabled = false",
        "reseed.verify = true",
        "reseed.urls = ",
    ] {
        assert!(conf.lines().any(|x| x == l), "{l:?} in i2pd.conf:\n{conf}");
    }
    assert!(conf.contains(&format!(
        "i2cp.unixsocket = {}\n",
        rdir.join("i2cp.sock").display()
    )));
    assert!(conf.contains(&format!(
        "inim.control.unixsocket = {}\n",
        rdir.join("ctl.sock").display()
    )));
    let uid = rustix::process::geteuid().as_raw();
    for s in ["i2cp.sock", "ctl.sock"] {
        let m = std::fs::symlink_metadata(rdir.join(s)).expect("sock");
        assert!(m.file_type().is_socket(), "{s} is a socket");
        assert_eq!(m.permissions().mode() & 0o777, 0o600, "{s} mode");
        assert_eq!(m.uid(), uid);
    }
    // transit read back = the policy shown (§7.7 headless: on, 50 %)
    let info = d.info();
    assert_eq!(r["transit"]["enabled"], true);
    assert_eq!(r["transit"]["share_percent"], 50);
    assert_eq!(info["transit"]["applied"], true, "{:#}", info["transit"]);
    assert!(d.stop().success());
    report(
        "RD1",
        &format!(
            "ready {secs:.1} s pid {pid} pgid=pid env=0 conf 0600 dir 0700 sockets 0600 transit on/50 applied"
        ),
    );
}

/// RD2: no router before `initialize`.
#[test]
#[ignore = "needs the fork router (job p4-stand)"]
fn rd2_waits_for_initialize() {
    let (t, dir) = profile();
    let logs = log_dir("RD2", t.path());
    let d = Daemon::start(&dir, &logs, &["--test-net", TEST_NET]);
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        assert_eq!(d.transport()["status"], "waiting_for_initialize");
        assert!(!dir.join("router").exists(), "no router directory");
        assert!(
            routers_with(&conf_arg(&dir)).is_empty(),
            "no router process"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    assert_eq!(d.info()["state"], "uninitialized");
    d.initialize(&t.path().join("k.kek"));
    let t0 = Instant::now();
    let tr = d.wait_ready(Duration::from_secs(60));
    let secs = t0.elapsed().as_secs_f64();
    assert!(d.stop().success());
    report(
        "RD2",
        &format!(
            "5 s uninitialized: no router; ready {secs:.1} s after initialize (pid {})",
            pid_of(&tr)
        ),
    );
}

/// RD3: what the router listens on (test network).
#[test]
#[ignore = "needs the fork router (job p4-stand)"]
fn rd3_listeners() {
    let (t, dir) = profile();
    let logs = log_dir("RD3", t.path());
    let d = Daemon::start(&dir, &logs, &["--test-net", TEST_NET]);
    d.initialize(&t.path().join("k.kek"));
    let pid = pid_of(&d.wait_ready(Duration::from_secs(60)));
    // NTCP2's listener may open a moment after the control channel answers
    let until = Instant::now() + Duration::from_secs(10);
    let mut s = sockets(pid);
    while s.tcp_listen.is_empty() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
        s = sockets(pid);
    }
    assert_eq!(s.tcp_listen.len(), 1, "one TCP listener (NTCP2): {s:?}");
    assert!(
        s.tcp_listen.iter().all(|p| !STOCK_PORTS.contains(p)),
        "no stock surface port: {s:?}"
    );
    // the one that inimd has given it
    let conf = std::fs::read_to_string(dir.join("router/i2pd.conf")).expect("conf");
    let port = format!("\nport = {}\n", s.tcp_listen.first().expect("one"));
    assert!(conf.contains(&port), "{port:?} in:\n{conf}");
    assert!(s.udp.is_empty(), "no UDP socket (SSU2 off): {s:?}");
    check_unix_listeners(&s, &dir);
    assert!(d.stop().success());
    report(
        "RD3",
        &format!(
            "tcp listen {:?} (NTCP2), udp none, unix listen i2cp.sock ctl.sock",
            s.tcp_listen
        ),
    );
}

/// RD4: a crashed router is started again.
#[test]
#[ignore = "needs the fork router (job p4-stand)"]
fn rd4_crash_restart() {
    let (t, dir) = profile();
    let logs = log_dir("RD4", t.path());
    let d = Daemon::start(&dir, &logs, &["--test-net", TEST_NET]);
    d.initialize(&t.path().join("k.kek"));
    let old = pid_of(&d.wait_ready(Duration::from_secs(60)));
    signal(old, Signal::KILL);
    let t0 = Instant::now();
    let tr = d.wait("restarted router ready", Duration::from_secs(30), |t| {
        t["status"] == "ready" && t["router"]["pid"].as_u64() != Some(u64::from(old))
    });
    let secs = t0.elapsed().as_secs_f64();
    assert!(!alive(old));
    assert_eq!(tr["router"]["restarts"], 1, "{tr:#}");
    assert_eq!(tr["router"]["last_exit"], "ended by signal 9");
    assert!(d.stop().success());
    report(
        "RD4",
        &format!(
            "SIGKILL: new router {} ready {secs:.1} s later, restarts 1, last_exit \"ended by signal 9\"",
            pid_of(&tr)
        ),
    );
}

/// RD5: a router that stops answering is killed and started again.
#[test]
#[ignore = "needs the fork router (job p4-stand)"]
fn rd5_hang_restart() {
    let (t, dir) = profile();
    let logs = log_dir("RD5", t.path());
    let d = Daemon::start(&dir, &logs, &["--test-net", TEST_NET]);
    d.initialize(&t.path().join("k.kek"));
    let old = pid_of(&d.wait_ready(Duration::from_secs(60)));
    signal(old, Signal::STOP);
    let t0 = Instant::now();
    let tr = d.wait("router after a hang", Duration::from_secs(180), |t| {
        t["status"] == "ready" && t["router"]["pid"].as_u64() != Some(u64::from(old))
    });
    let secs = t0.elapsed().as_secs_f64();
    assert!(
        wait_gone(old, Duration::from_secs(5)),
        "the stopped router was killed"
    );
    let last = tr["router"]["last_exit"].as_str().unwrap_or("");
    assert!(last.starts_with("unresponsive"), "{tr:#}");
    assert_eq!(tr["router"]["restarts"], 1);
    assert!(d.stop().success());
    report(
        "RD5",
        &format!(
            "SIGSTOP: killed and new router {} ready {secs:.0} s later, last_exit \"{last}\"",
            pid_of(&tr)
        ),
    );
}

/// RD6: inimd stops its router.
#[test]
#[ignore = "needs the fork router (job p4-stand)"]
fn rd6_clean_stop() {
    let (t, dir) = profile();
    let logs = log_dir("RD6", t.path());
    let d = Daemon::start(&dir, &logs, &["--test-net", TEST_NET]);
    d.initialize(&t.path().join("k.kek"));
    let pid = pid_of(&d.wait_ready(Duration::from_secs(60)));
    let t0 = Instant::now();
    let st = d.stop();
    let secs = t0.elapsed().as_secs_f64();
    assert!(st.success(), "{st}");
    assert!(
        wait_gone(pid, Duration::from_secs(1)),
        "router gone with inimd"
    );
    assert!(routers_with(&conf_arg(&dir)).is_empty());
    report(
        "RD6",
        &format!(
            "shutdown: inimd exit 0 in {secs:.1} s, router {pid} gone, no process with the profile's --conf"
        ),
    );
}

/// RD7: a router left by a killed inimd is stopped by the next one.
#[test]
#[ignore = "needs the fork router (job p4-stand)"]
fn rd7_leftover_router() {
    let (t, dir) = profile();
    let logs = log_dir("RD7", t.path());
    let mut d = Daemon::start(&dir, &logs, &["--test-net", TEST_NET]);
    d.initialize(&t.path().join("k.kek"));
    let old = pid_of(&d.wait_ready(Duration::from_secs(60)));
    d.child.kill().expect("SIGKILL inimd");
    d.child.wait().expect("reap");
    drop(d);
    std::thread::sleep(Duration::from_secs(1));
    assert!(
        alive(old),
        "the router outlives a killed inimd (own process group)"
    );
    let d = Daemon::start(&dir, &logs, &["--test-net", TEST_NET]);
    let t0 = Instant::now();
    let tr = d.wait("new router ready", Duration::from_secs(60), |t| {
        t["status"] == "ready" && t["router"]["pid"].as_u64() != Some(u64::from(old))
    });
    let secs = t0.elapsed().as_secs_f64();
    assert!(!alive(old), "the leftover is stopped");
    assert_eq!(tr["router"]["leftovers_stopped"], 1, "{tr:#}");
    assert!(d.log().contains("left over from an earlier inimd"));
    assert_eq!(routers_with(&conf_arg(&dir)), vec![pid_of(&tr)]);
    assert!(d.stop().success());
    report(
        "RD7",
        &format!(
            "leftover {old} stopped, new router {} ready {secs:.1} s after the start, leftovers_stopped 1",
            pid_of(&tr)
        ),
    );
}

/// RD8: a refused start is reported and retried with growing waits.
#[test]
#[ignore = "needs the fork router (job p4-stand)"]
fn rd8_refused_start_backoff() {
    let (t, dir) = profile();
    let logs = log_dir("RD8", t.path());
    // initialize first (no router flag would still start one: use the daemon)
    let d = Daemon::start(&dir, &logs, &["--test-net", TEST_NET]);
    d.initialize(&t.path().join("k.kek"));
    d.wait_ready(Duration::from_secs(60));
    assert!(d.stop().success());
    // a process answers on the control socket's path
    let ctl = dir.join("router/ctl.sock");
    let _ = std::fs::remove_file(&ctl);
    let squatter = std::os::unix::net::UnixListener::bind(&ctl).expect("bind");
    squatter.set_nonblocking(true).expect("nonblocking");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let st2 = stop.clone();
    let acceptor = std::thread::spawn(move || {
        while !st2.load(std::sync::atomic::Ordering::Relaxed) {
            match squatter.accept() {
                Ok((s, _)) => drop(s),
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    });
    let d = Daemon::start(&dir, &logs, &["--test-net", TEST_NET]);
    let mut at = Vec::new(); // when `restarts` reached 1, 2, 3
    let t0 = Instant::now();
    let mut last = Value::Null;
    while at.len() < 3 {
        let tr = d.transport();
        let n = tr["router"]["restarts"].as_u64().unwrap_or(0) as usize;
        if n > at.len() {
            assert_eq!(n, at.len() + 1, "{tr:#}");
            at.push(t0.elapsed().as_secs_f64());
        }
        assert_ne!(
            tr["status"], "ready",
            "a refused router is never ready: {tr:#}"
        );
        last = tr;
        assert!(
            t0.elapsed() < Duration::from_secs(30),
            "{last:#}\n{}",
            d.log()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let r = &last["router"];
    assert_eq!(
        r["last_exit"], "exited with status 1 before it was ready",
        "{last:#}"
    );
    let err = r["last_error"].as_str().unwrap_or("");
    assert!(
        err.starts_with("INIM fork F-8:") && err.contains("another process listens"),
        "{err}"
    );
    // waits 1, 2, 4 s between failures (each start fails within a second)
    let gaps = [at[1] - at[0], at[2] - at[1]];
    assert!(
        (1.8..3.5).contains(&gaps[0]) && (3.8..5.5).contains(&gaps[1]),
        "{at:?}"
    );
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    acceptor.join().expect("acceptor");
    let _ = std::fs::remove_file(&ctl);
    let t1 = Instant::now();
    let tr = d.wait_ready(Duration::from_secs(30));
    let secs = t1.elapsed().as_secs_f64();
    assert!(d.stop().success());
    report(
        "RD8",
        &format!(
            "squatted ctl.sock: \"{err}\"; restarts at {:.1} {:.1} {:.1} s (gaps {:.1} {:.1}); ready {secs:.1} s after the socket was freed (restarts {})",
            at[0], at[1], at[2], gaps[0], gaps[1], tr["router"]["restarts"]
        ),
    );
}

/// RD9: the I2P network's configuration, with a reseed proxy that refuses:
/// the router waits for its reseed (i2pd gives up after 180 s), then comes up.
#[test]
#[ignore = "needs the fork router (job p4-stand)"]
fn rd9_main_network_config() {
    let (t, dir) = profile();
    let logs = log_dir("RD9", t.path());
    // a closed port on loopback: bind, read the port, close
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        l.local_addr().expect("addr").port()
    };
    let proxy = format!("socks://127.0.0.1:{port}");
    let certs = router_certs().display().to_string();
    let d = Daemon::start(
        &dir,
        &logs,
        &["--router-certs", &certs, "--reseed-proxy", &proxy],
    );
    d.initialize(&t.path().join("k.kek"));
    // until ready, and 20 s after: no TCP connection off this host
    let t0 = Instant::now();
    let mut ready_at: Option<Instant> = None;
    let mut seen = Sockets::default();
    let mut reseed_line = String::new();
    let mut pid = 0;
    loop {
        let tr = d.transport();
        if let Some(p) = tr["router"]["pid"].as_u64() {
            pid = p as u32;
        }
        match tr["status"].as_str() {
            Some("ready") if ready_at.is_none() => ready_at = Some(Instant::now()),
            Some("starting") => {
                if let Some(l) = tr["router"]["last_line"].as_str()
                    && l.contains("Reseed")
                {
                    reseed_line = l.to_owned();
                }
            }
            Some("ready") => {}
            // the supervisor takes the start a moment after `initialize`
            Some("waiting_for_initialize") if t0.elapsed() < Duration::from_secs(5) => {}
            other => panic!("RD9: status {other:?}: {tr:#}\n{}", d.log()),
        }
        if pid != 0 && alive(pid) {
            let s = sockets(pid);
            let off: Vec<&String> = s.tcp_remote.iter().filter(|a| !loopback(a)).collect();
            assert!(off.is_empty(), "TCP to another host: {off:?}");
            if ready_at.is_some() {
                seen = s;
            }
        }
        if ready_at.is_some_and(|r| r.elapsed() >= Duration::from_secs(20)) {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(300),
            "RD9: not ready in 300 s: {tr:#}\n{}",
            d.log()
        );
        std::thread::sleep(Duration::from_millis(250));
    }
    let up_s = ready_at.map(|r| (r - t0).as_secs()).unwrap_or(0);
    let tr = d.transport();
    assert_eq!(tr["status"], "ready");
    assert_eq!(pid_of(&tr), pid, "one router, never restarted: {tr:#}");
    let r = &tr["router"];
    assert_eq!(r["restarts"], 0);
    assert_eq!(r["network"], "main");
    assert_eq!(r["netid"], 2);
    assert_eq!(r["reseed"], "proxy");
    assert_eq!(r["transit"]["enabled"], true);
    assert_eq!(r["transit"]["share_percent"], 50);
    assert!(
        !reseed_line.is_empty(),
        "info shows the reseed while the router starts"
    );
    let conf = std::fs::read_to_string(dir.join("router/i2pd.conf")).expect("conf");
    let canon = std::fs::canonicalize(router_certs()).expect("canon");
    for l in [
        "ssu2.enabled = true".to_owned(),
        "reseed.verify = true".to_owned(),
        format!("certsdir = {}", canon.display()),
        format!("reseed.proxy = {proxy}"),
    ] {
        assert!(conf.lines().any(|x| x == l), "{l:?} in:\n{conf}");
    }
    // (its port is its own affair)
    for k in ["netid", "reseed.urls", "\nport"] {
        assert!(!conf.contains(k), "{k:?} in:\n{conf}");
    }
    assert_eq!(seen.tcp_listen.len(), 1, "{seen:?}");
    assert!(seen.tcp_listen.iter().all(|p| !STOCK_PORTS.contains(p)));
    assert_eq!(seen.udp.len(), 1, "one UDP socket (SSU2): {seen:?}");
    check_unix_listeners(&seen, &dir);
    // every reseed download went to the proxy, which refused it
    let rlog = std::fs::read_to_string(logs.join("router.log")).expect("router.log");
    let tries = rlog
        .matches("Reseed: Downloading SU3 from https://")
        .count();
    let refused = rlog
        .lines()
        .filter(|l| l.contains("Reseed: Couldn't connect to") && l.ends_with("Connection refused"))
        .count();
    assert!(
        tries >= 10 && refused == tries,
        "downloads {tries}, refused by the proxy {refused}"
    );
    assert!(d.stop().success());
    report(
        "RD9",
        &format!(
            "I2P network config (ssu2 on, reseed.verify, certsdir, proxy {proxy}): {tries} reseed downloads, each refused by the proxy; info while starting: \"{reseed_line}\"; ready {up_s} s after initialize, transit on/50; tcp listen {:?}, udp {:?}; no TCP off the host until 20 s after ready",
            seen.tcp_listen, seen.udp
        ),
    );
}

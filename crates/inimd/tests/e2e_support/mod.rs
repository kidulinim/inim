//! inimd as a program under test on a network of real routers (Phase 4 WP6):
//! start it (with its own router or attached to one, under strace or not),
//! talk to it over its socket, kill it, start it again.

// each test file is a crate of its own and uses a part of this
#![allow(dead_code)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use inim_i2cp::control::Control;
use inim_ipc::{Client, ClientError};
use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// What must not be in a log: every text sent through [`Daemon::send`], and
/// the token of every start.
pub static SENT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
pub static TOKENS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub const BIN: &str = env!("CARGO_BIN_EXE_inimd");

pub fn env(k: &str) -> String {
    std::env::var(k)
        .unwrap_or_else(|_| panic!("{k} is not set (run through crates/ci/p4-stand.sh)"))
}

pub fn out_dir() -> Option<PathBuf> {
    std::env::var_os("INIM_STAND_OUT").map(PathBuf::from)
}

/// Appends a row's line to `file` in the report directory.
pub fn report(part: &str, file: &str, row: &str, ok: bool, facts: &str) {
    let line = format!("{part} {row} {} {facts}", if ok { "PASS" } else { "FAIL" });
    println!("{line}");
    if let Some(o) = out_dir() {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(o.join(file))
            .expect("report file");
        writeln!(f, "{line}").expect("write");
    }
}

/// A router's identity hash from its `router.info` (387 bytes plus the
/// certificate payload).
pub fn router_hash(path: &Path) -> [u8; 32] {
    let d = std::fs::read(path).expect("router.info");
    let n = 387 + usize::from(u16::from_be_bytes([d[385], d[386]]));
    Sha256::digest(&d[..n]).into()
}

pub fn wait(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        if f() {
            return true;
        }
        if Instant::now() > deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

pub fn signal(pid: u32, s: Signal) {
    let p = Pid::from_raw(pid as i32).expect("pid");
    kill_process(p, s).expect("signal");
}

pub fn kill(pid: u32) {
    signal(pid, Signal::KILL);
}

/// Something said to a router over a control connection of its own, within
/// ten seconds.
pub fn ask_router<T>(
    socket: &Path,
    f: impl AsyncFnOnce(&mut Control<tokio::net::UnixStream>) -> Result<T, inim_i2cp::Error>,
) -> Result<T, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let all = async {
        let s = tokio::net::UnixStream::connect(socket)
            .await
            .map_err(|e| e.to_string())?;
        let mut c = Control::connect(s).await.map_err(|e| e.to_string())?;
        f(&mut c).await.map_err(|e| e.to_string())
    };
    rt.block_on(async { tokio::time::timeout(Duration::from_secs(10), all).await })
        .unwrap_or_else(|_| Err("no answer".into()))
}

/// How a router has transit, by its own word: on, share, tunnels at most.
pub fn transit_of(socket: &Path) -> Result<(bool, u64, u64), String> {
    let m = ask_router(socket, async |c| c.transit_get().await)?;
    let u = |k: &str| m.get(&k.into()).and_then(inim_cbor::Value::as_uint);
    let on = m.get(&"enabled".into()).and_then(inim_cbor::Value::as_bool);
    on.zip(u("share"))
        .zip(u("max_tunnels"))
        .map(|((on, share), max)| (on, share, max))
        .ok_or_else(|| format!("{m:?}"))
}

/// The Destinations a router has had since its log begins, as its lines about
/// their sender check name them (loglevel `info`).
pub fn dests_in(log: &Path) -> Vec<[u8; 32]> {
    let text = std::fs::read(log).unwrap_or_default();
    let mut all: Vec<[u8; 32]> = Vec::new();
    for l in String::from_utf8_lossy(&text).lines() {
        let Some((_, b32)) = l.split_once("datagram sender check on for ") else {
            continue;
        };
        let d = inim_i2cp::base::b32_decode(&b32[..52]).expect("base32");
        let d = d.try_into().expect("32 bytes");
        if !all.contains(&d) {
            all.push(d);
        }
    }
    all
}

/// Which of these Destinations (identity hashes) a router has.
pub fn known_at(socket: &Path, dests: &[[u8; 32]]) -> Result<Vec<bool>, String> {
    ask_router(socket, async |c| {
        let mut known = Vec::new();
        for d in dests {
            known.push(match c.status(d).await {
                Ok(_) => true,
                Err(inim_i2cp::Error::Refused(why)) if why == "unknown_dest" => false,
                Err(e) => return Err(e),
            });
        }
        Ok(known)
    })
}

/// Whether a process is there and not a zombie.
pub fn alive(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|s| {
            s.rsplit_once(") ")
                .map(|(_, r)| !r.starts_with('Z') && !r.starts_with('X'))
        })
        .unwrap_or(false)
}

/// Runs inimd under a tracer: `cmd` is the tracer's command line without the
/// output file (`INIM_STAND_STRACE`), each start writes `<dir>/<name>.<n>.strace`.
/// It may run as root (strace needs that: inimd keeps other processes of its
/// user out of its memory); inimd itself runs as the user.
#[derive(Clone)]
pub struct Tracer {
    pub cmd: Vec<String>,
    pub dir: PathBuf,
}

pub struct Daemon {
    pub name: &'static str,
    child: Child,
    dir: PathBuf,
    log: PathBuf,
    args: Vec<String>,
    tracer: Option<Tracer>,
    starts: u32,
    /// inimd's own pid (the child may be its tracer).
    pid: u32,
    /// Children of earlier starts: a tracer ends with the last process it
    /// follows, a router its inimd left behind included.
    old: Vec<Child>,
}

impl Daemon {
    pub fn start(
        name: &'static str,
        dir: &Path,
        log: &Path,
        args: Vec<String>,
        tracer: Option<Tracer>,
    ) -> Daemon {
        let child = Self::spawn(name, dir, log, &args, tracer.as_ref(), 1);
        let mut d = Daemon {
            name,
            child,
            dir: dir.to_owned(),
            log: log.to_owned(),
            args,
            tracer,
            starts: 1,
            pid: 0,
            old: vec![],
        };
        d.wait_up();
        d
    }

    fn spawn(
        name: &str,
        dir: &Path,
        log: &Path,
        args: &[String],
        tracer: Option<&Tracer>,
        n: u32,
    ) -> Child {
        let f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .expect("log");
        let mut c = match tracer {
            Some(t) => {
                let mut c = Command::new(&t.cmd[0]);
                c.args(&t.cmd[1..])
                    // the tracer may have dropped the environment
                    .args(["-E", "INIM_LOG=info", "-o"])
                    .arg(t.dir.join(format!("{name}.{n}.strace")))
                    .arg("--")
                    .arg(BIN);
                c
            }
            None => Command::new(BIN),
        };
        c.arg("--profile")
            .arg(dir)
            .args(args)
            .env("INIM_LOG", "info")
            .stdin(Stdio::null())
            .stdout(f.try_clone().expect("dup"))
            .stderr(f)
            .spawn()
            .expect("spawn inimd")
    }

    fn wait_up(&mut self) {
        let mut pid = None;
        wait(30, || {
            pid = inim_ipc::read_token(&self.dir.join("ipc.token"))
                .ok()
                .and_then(|tok| {
                    let mut c =
                        Client::connect(&self.dir.join("inimd.sock"), Duration::from_secs(5))
                            .ok()?;
                    c.hello(&tok, "e2e").ok()?["pid"].as_u64()
                });
            pid.is_some()
        });
        let pid = pid.unwrap_or_else(|| panic!("{}: inimd not up", self.name));
        self.pid = pid as u32;
        let token = inim_ipc::read_token(&self.dir.join("ipc.token")).expect("token");
        TOKENS.lock().expect("TOKENS").push(token.to_string());
    }

    /// Creates the profile (key file) and its identity.
    pub fn init(&self, keyfile: &Path) {
        self.ok(
            "initialize",
            json!({ "mode": "keyfile", "keyfile": keyfile }),
        );
        self.ok("generate_identity", json!({}));
    }

    /// The answer, or the error's code ("refused: <reason>" with a reason).
    pub fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let token = inim_ipc::read_token(&self.dir.join("ipc.token")).expect("token");
        let mut c = Client::connect(&self.dir.join("inimd.sock"), Duration::from_secs(90))
            .expect("connect");
        c.hello(&token, "e2e").expect("hello");
        match c.call(method, &params) {
            Ok(v) => Ok(v),
            Err(ClientError::Rpc(r)) => {
                let code = r.app_code().unwrap_or("-").to_owned();
                Err(match r.data.and_then(|d| d.reason) {
                    Some(why) => format!("{code}: {why}"),
                    None => code,
                })
            }
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("{}: {method}: {e}", self.name))
    }

    pub fn list(&self, method: &str) -> Vec<Value> {
        inim_ipc::list_of(&self.ok(method, json!({}))).to_vec()
    }

    pub fn info(&self) -> Value {
        self.ok("info", json!({}))
    }

    pub fn node(&self) -> Value {
        self.info()["node"].clone()
    }

    pub fn npub(&self) -> String {
        self.node()["npub"].as_str().expect("npub").to_owned()
    }

    /// One of the node's counters (0 when it never counted).
    pub fn counter(&self, name: &str) -> u64 {
        self.node()["counters"][name].as_u64().unwrap_or(0)
    }

    /// One of the transport's counters.
    pub fn stat(&self, name: &str) -> u64 {
        self.node()["transport"][name].as_u64().unwrap_or(0)
    }

    pub fn router_ready(&self) -> bool {
        self.info()["transport"]["status"] == "ready"
    }

    pub fn router(&self) -> Value {
        self.info()["transport"]["router"].clone()
    }

    pub fn wait_running(&self, secs: u64) -> bool {
        wait(secs, || self.node()["state"] == "running")
    }

    /// All events of this run so far.
    pub fn events(&self) -> Vec<Value> {
        let mut all = Vec::new();
        let mut since = 0;
        loop {
            let v = self.ok("wait_events", json!({ "since": since, "limit": 1000 }));
            let evs = v["events"].as_array().cloned().unwrap_or_default();
            if evs.is_empty() {
                return all;
            }
            since = v["next"].as_u64().unwrap_or(since);
            all.extend(evs);
        }
    }

    pub fn has_event(&self, ty: &str, key: &str, val: &str) -> bool {
        self.events()
            .iter()
            .any(|e| e["type"] == ty && e[key] == val)
    }

    /// The types of the last `n` events (diagnostics of a failed row).
    pub fn last_events(&self, n: usize) -> Vec<String> {
        let all = self.events();
        all.iter()
            .skip(all.len().saturating_sub(n))
            .map(|e| e["type"].as_str().unwrap_or("-").to_owned())
            .collect()
    }

    /// The contact row of `npub` (`Null`: no contact).
    pub fn contact(&self, npub: &str) -> Value {
        self.list("contacts.list")
            .into_iter()
            .find(|c| c["npub"] == npub)
            .unwrap_or(Value::Null)
    }

    pub fn conversations(&self, npub: &str) -> Vec<String> {
        self.contact(npub)["conversations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|g| g.as_str().map(str::to_owned))
            .collect()
    }

    /// How often `text` of `from` is in `conv` (an npub or a group id).
    pub fn count_text(&self, conv: &str, from: &str, text: &str) -> usize {
        let (mut n, mut before) = (0, Value::Null);
        loop {
            let p = json!({ "conv": conv, "limit": 200, "before": before });
            let v = match self.call("messages.list", p) {
                Ok(v) => v,
                Err(e) => {
                    println!("{}: messages.list: {e}", self.name);
                    return n;
                }
            };
            let its = |m: &&Value| {
                m["direction"] == "in"
                    && m["author"] == from
                    && m["text"] == text
                    && m["untrusted"] == true
            };
            n += inim_ipc::list_of(&v).iter().filter(its).count();
            before = v["next"].clone();
            if before.is_null() {
                return n;
            }
        }
    }

    pub fn send(&self, to: &str, text: &str) -> bool {
        SENT.lock().expect("SENT").push(text.to_owned());
        self.call("send_message", json!({ "to": to, "text": text }))
            .is_ok_and(|v| v["state"] == "queued")
    }

    /// inimd's own pid (never the tracer's).
    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn log(&self) -> &Path {
        &self.log
    }

    pub fn log_text(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// `shutdown`, and the exit code (a tracer passes on inimd's).
    pub fn stop(&mut self) -> Option<i32> {
        let _ = self.call("shutdown", json!({}));
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            if let Some(s) = self.child.try_wait().expect("wait") {
                return s.code();
            }
            if Instant::now() > deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Starts inimd of this profile again (the old one is gone).
    pub fn start_again(&mut self) {
        self.starts += 1;
        let new = Self::spawn(
            self.name,
            &self.dir,
            &self.log,
            &self.args,
            self.tracer.as_ref(),
            self.starts,
        );
        self.old.push(std::mem::replace(&mut self.child, new));
        self.wait_up();
    }

    /// Waits for the children of earlier starts; whether all are gone.
    pub fn reap(&mut self, secs: u64) -> bool {
        let old = &mut self.old;
        wait(secs, || {
            old.retain_mut(|c| !matches!(c.try_wait(), Ok(Some(_))));
            old.is_empty()
        })
    }
}

impl Drop for Daemon {
    /// After a failed row: inimd stops its router itself when it is asked to,
    /// else it is killed. The child is never waited for without end: a tracer
    /// that runs as root cannot be killed from here.
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(None)) {
            return;
        }
        let asked = inim_ipc::read_token(&self.dir.join("ipc.token"))
            .ok()
            .and_then(|tok| {
                let mut c =
                    Client::connect(&self.dir.join("inimd.sock"), Duration::from_secs(10)).ok()?;
                c.hello(&tok, "e2e").ok()?;
                c.call("shutdown", &json!({})).ok()
            })
            .is_some();
        let child = &mut self.child;
        let mut ended = |secs| wait(secs, || !matches!(child.try_wait(), Ok(None)));
        if !(asked && ended(40)) {
            if let Some(p) = Pid::from_raw(self.pid as i32) {
                let _ = kill_process(p, Signal::KILL);
            }
            ended(5);
        }
    }
}

/// Sends one text each way; seconds until both arrived once (within `secs`),
/// or the failure.
pub fn both_ways(a: &Daemon, b: &Daemon, tag: &str, secs: u64) -> Result<u64, String> {
    let (na, nb) = (a.npub(), b.npub());
    let ta = format!("{tag}: {} to {}", a.name, b.name);
    let tb = format!("{tag}: {} to {}", b.name, a.name);
    let t0 = Instant::now();
    if !a.send(&nb, &ta) || !b.send(&na, &tb) {
        return Err("a text not queued".into());
    }
    let got = || (b.count_text(&na, &na, &ta), a.count_text(&nb, &nb, &tb));
    if !wait(secs, || {
        let (x, y) = got();
        x >= 1 && y >= 1
    }) {
        return Err(format!(
            "not delivered in {secs} s: {:?}; {} {:?}, {} {:?}",
            got(),
            a.name,
            a.last_events(6),
            b.name,
            b.last_events(6)
        ));
    }
    let s = t0.elapsed().as_secs();
    match got() {
        (1, 1) => Ok(s),
        n => Err(format!("delivered {n:?} times")),
    }
}

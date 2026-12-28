//! Two inimd with their nodes on the fork stand (Phase 4 WP5b): rows
//! NE1 … NE5 of docs/plans/p4-test-matrix.md. Ignored: run by
//! crates/ci/p4-stand.sh in job p4-stand on a stand of their own:
//!
//!   INIM_STAND_SOCKDIR  the stand's socket directory (srv-i2cp.sock,
//!                       srv-ctl.sock, cli-i2cp.sock, cli-ctl.sock)
//!   INIM_STAND_WDIR     the stand's directory (ff1/, ff2/: explicit peers)
//!   INIM_STAND_OUT      report directory: p4-wp5b.txt (one line per row),
//!                       wp5b/alice.log and wp5b/bob.log (inimd's logs)
//!
//! Alice's inimd is attached to router `srv`, Bob's to `cli`; both on test
//! network 77 with the stand's session options (tunnel length 2, the two
//! floodfills as explicit peers), as the WP3 stand tests run their nodes.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use inim_ipc::{Client, ClientError};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const BIN: &str = env!("CARGO_BIN_EXE_inimd");
/// Limits of the rows (seconds).
const ENROLL_S: u64 = 600;
const CONVERSATION_S: u64 = 300;
const MESSAGE_S: u64 = 300;
/// A text to a node that has just started again (NE3, NE4). The other
/// router keeps its ECIES session with the reopened Destination: it takes a
/// new one only when that session is 120 s old (i2pd
/// ECIESX25519_RESTART_TIMEOUT) or restarts it itself when it sends after
/// 90 s without receiving on it (ECIESX25519_INACTIVITY_TIMEOUT); until then
/// what it sends cannot be decrypted. The node's retries come 3 s × 2^(n−1)
/// ± 20 % apart: the 8th attempt 305 … 457 s after the first.
const RESTART_MESSAGE_S: u64 = 600;

fn env(k: &str) -> String {
    std::env::var(k)
        .unwrap_or_else(|_| panic!("{k} is not set (run through crates/ci/p4-stand.sh)"))
}

fn out_dir() -> Option<PathBuf> {
    std::env::var_os("INIM_STAND_OUT").map(PathBuf::from)
}

fn report(row: &str, ok: bool, facts: &str) {
    let line = format!("WP5b {row} {} {facts}", if ok { "PASS" } else { "FAIL" });
    println!("{line}");
    if let Some(o) = out_dir() {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(o.join("p4-wp5b.txt"))
            .expect("p4-wp5b.txt");
        writeln!(f, "{line}").expect("write");
    }
}

/// A router's identity hash from its `router.info` (387 bytes plus the
/// certificate payload), as `stand_support::router_hash`.
fn router_hash(path: &Path) -> [u8; 32] {
    let d = std::fs::read(path).expect("router.info");
    let n = 387 + usize::from(u16::from_be_bytes([d[385], d[386]]));
    Sha256::digest(&d[..n]).into()
}

fn stand_args(router: &str) -> Vec<String> {
    let sock = PathBuf::from(env("INIM_STAND_SOCKDIR"));
    let wdir = PathBuf::from(env("INIM_STAND_WDIR"));
    let peers: Vec<String> = ["ff1", "ff2"]
        .iter()
        .map(|f| inim_i2cp::base::b64_encode(&router_hash(&wdir.join(f).join("data/router.info"))))
        .collect();
    vec![
        "--router-i2cp".into(),
        sock.join(format!("{router}-i2cp.sock"))
            .display()
            .to_string(),
        "--router-control".into(),
        sock.join(format!("{router}-ctl.sock"))
            .display()
            .to_string(),
        "--test-net".into(),
        "77".into(),
        "--session-option".into(),
        "inbound.length=2".into(),
        "--session-option".into(),
        "outbound.length=2".into(),
        "--session-option".into(),
        format!("explicitPeers={}", peers.join(",")),
    ]
}

struct Daemon {
    name: &'static str,
    child: Child,
    dir: PathBuf,
    log: PathBuf,
    args: Vec<String>,
}

impl Daemon {
    fn start(name: &'static str, dir: &Path, log: &Path, args: Vec<String>) -> Daemon {
        let f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .expect("log");
        let child = Command::new(BIN)
            .arg("--profile")
            .arg(dir)
            .args(&args)
            .env("INIM_LOG", "info")
            .stdin(Stdio::null())
            .stdout(f.try_clone().expect("dup"))
            .stderr(f)
            .spawn()
            .expect("spawn inimd");
        let d = Daemon {
            name,
            child,
            dir: dir.to_owned(),
            log: log.to_owned(),
            args,
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let up = inim_ipc::read_token(&dir.join("ipc.token"))
                .ok()
                .and_then(|tok| {
                    let mut c =
                        Client::connect(&dir.join("inimd.sock"), Duration::from_secs(5)).ok()?;
                    c.hello(&tok, "ne").ok()
                })
                .is_some();
            if up {
                break;
            }
            assert!(Instant::now() < deadline, "{name}: inimd not ready");
            std::thread::sleep(Duration::from_millis(50));
        }
        d
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let token = inim_ipc::read_token(&self.dir.join("ipc.token")).expect("token");
        let mut c = Client::connect(&self.dir.join("inimd.sock"), Duration::from_secs(90))
            .expect("connect");
        c.hello(&token, "ne").expect("hello");
        match c.call(method, &params) {
            Ok(v) => Ok(v),
            Err(ClientError::Rpc(r)) => Err(r.app_code().unwrap_or("-").to_owned()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("{}: {method}: {e}", self.name))
    }

    /// The rows of a list.
    fn list(&self, method: &str) -> Value {
        json!(inim_ipc::list_of(&self.ok(method, json!({}))))
    }

    fn node(&self) -> Value {
        self.ok("info", json!({}))["node"].clone()
    }

    fn npub(&self) -> String {
        self.node()["npub"].as_str().expect("npub").to_owned()
    }

    fn wait_node_running(&self, secs: u64) -> bool {
        wait(secs, || self.node()["state"] == "running")
    }

    /// All events of the profile, the oldest first.
    fn events(&self) -> Vec<Value> {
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

    /// A program that had `place` as its last answer goes on until the node
    /// has started again: whether it is in the same log, without `reset` or
    /// `gap`, and hears exactly what came after its place, each event once;
    /// and what it heard.
    fn goes_on(&self, place: &Value) -> (bool, Vec<String>) {
        let mut at = place.clone();
        let (mut ok, mut heard) = (true, Vec::new());
        let until = Instant::now() + Duration::from_secs(60);
        while heard
            .last()
            .is_none_or(|e: &Value| e["type"] != "node.started")
            && Instant::now() < until
        {
            at = self.ok(
                "wait_events",
                json!({ "since": at["next"], "run": at["run"], "limit": 1, "timeout_ms": 5000 }),
            );
            ok &= at["run"] == place["run"] && at["reset"] == false && at["gap"] == false;
            heard.extend(at["events"].as_array().cloned().unwrap_or_default());
        }
        // the same, read from the beginning
        let number = |v: &Value| v.as_u64().expect("a number");
        let between = number(&place["next"]) + 1..=number(&at["next"]);
        let mut all = self.events();
        all.retain(|e| between.contains(&number(&e["id"])));
        let kinds: Vec<String> = heard
            .iter()
            .map(|e| e["type"].as_str().unwrap_or("-").to_owned())
            .collect();
        let of = |k: &str| kinds.iter().position(|x| x == k);
        let stopped = of("node.stopped");
        ok &= heard == all && stopped.is_some() && stopped < of("node.started");
        (ok, kinds)
    }

    fn has_event(&self, ty: &str, key: &str, val: &str) -> bool {
        self.events()
            .iter()
            .any(|e| e["type"] == ty && e[key] == val)
    }

    /// Incoming texts from `from` in the 1:1 conversation with them.
    fn texts_from(&self, from: &str) -> Vec<Value> {
        match self.call("messages.list", json!({ "conv": from, "limit": 200 })) {
            Ok(v) => v["messages"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|m| m["direction"] == "in" && m["author"] == from)
                .collect(),
            Err(e) => {
                println!("{}: messages.list: {e}", self.name);
                vec![]
            }
        }
    }

    /// The types of the last `n` events (diagnostics of a failed row).
    fn last_events(&self, n: usize) -> Vec<String> {
        let all = self.events();
        all.iter()
            .skip(all.len().saturating_sub(n))
            .map(|e| e["type"].as_str().unwrap_or("-").to_owned())
            .collect()
    }

    fn count_text(&self, from: &str, text: &str) -> usize {
        self.texts_from(from)
            .iter()
            .filter(|m| m["text"] == text)
            .count()
    }

    fn stop(&mut self) -> Option<i32> {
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

    /// A new inimd of the same profile (the old one has exited).
    fn restart(&mut self) {
        let (name, dir, log, args) = (
            self.name,
            self.dir.clone(),
            self.log.clone(),
            self.args.clone(),
        );
        *self = Daemon::start(name, &dir, &log, args);
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn wait(secs: u64, mut f: impl FnMut() -> bool) -> bool {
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

fn conversations(d: &Daemon, other: &str) -> usize {
    d.list("contacts.list")
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["npub"] == other)
        .and_then(|c| c["conversations"].as_array().map(Vec::len))
        .unwrap_or(0)
}

/// Sends one text each way; seconds until both arrived once (within `secs`),
/// or the failure.
fn both_ways(a: &Daemon, b: &Daemon, tag: &str, secs: u64) -> Result<f64, String> {
    let (na, nb) = (a.npub(), b.npub());
    let ta = format!("{tag}: {} to {}", a.name, b.name);
    let tb = format!("{tag}: {} to {}", b.name, a.name);
    let t0 = Instant::now();
    let sa = a.ok("send_message", json!({ "to": nb, "text": ta }));
    let sb = b.ok("send_message", json!({ "to": na, "text": tb }));
    if sa["state"] != "queued" || sb["state"] != "queued" {
        return Err(format!("send answers {sa} {sb}"));
    }
    if !wait(secs, || {
        b.count_text(&na, &ta) >= 1 && a.count_text(&nb, &tb) >= 1
    }) {
        return Err(format!(
            "not delivered in {secs} s: {} got {} (events {:?}), {} got {} (events {:?})",
            b.name,
            b.count_text(&na, &ta),
            b.last_events(6),
            a.name,
            a.count_text(&nb, &tb),
            a.last_events(6)
        ));
    }
    let secs = t0.elapsed().as_secs_f64();
    let (cb, ca) = (b.count_text(&na, &ta), a.count_text(&nb, &tb));
    if cb != 1 || ca != 1 {
        return Err(format!("delivered {cb} and {ca} times"));
    }
    let untrusted = b
        .texts_from(&na)
        .iter()
        .chain(a.texts_from(&nb).iter())
        .all(|m| m["untrusted"] == true);
    if !untrusted {
        return Err("an incoming text not marked untrusted".into());
    }
    Ok(secs)
}

#[test]
#[ignore = "needs the fork stand (crates/ci/p4-stand.sh)"]
fn stand_wp5b() {
    let t = tempfile::tempdir().expect("tmp");
    let logs = match out_dir() {
        Some(o) => o.join("wp5b"),
        None => t.path().join("logs"),
    };
    std::fs::create_dir_all(&logs).expect("logs");
    let mut alice = Daemon::start(
        "alice",
        &t.path().join("alice"),
        &logs.join("alice.log"),
        stand_args("srv"),
    );
    let mut bob = Daemon::start(
        "bob",
        &t.path().join("bob"),
        &logs.join("bob.log"),
        stand_args("cli"),
    );
    for d in [&alice, &bob] {
        d.ok(
            "initialize",
            json!({ "mode": "keyfile", "keyfile": t.path().join(format!("{}.key", d.name)) }),
        );
        d.ok("generate_identity", json!({}));
    }
    let mut failed = Vec::new();

    // NE1: enrollment through a one-time invitation (auto_accept)
    let t0 = Instant::now();
    let running = alice.wait_node_running(60) && bob.wait_node_running(60);
    let (na, nb) = (alice.npub(), bob.npub());
    let inv = alice.ok(
        "invite.create",
        json!({ "ttl_s": 3600, "auto_accept": true, "name": "Alice" }),
    );
    let acc = bob.ok("invite.accept", json!({ "uri": inv["uri"], "name": "Bob" }));
    let established = wait(ENROLL_S, || {
        alice.has_event("enrollment.established", "npub", &nb)
            && bob.has_event("enrollment.established", "npub", &na)
    });
    let enroll_s = t0.elapsed().as_secs_f64();
    let lane_of = |d: &Daemon, other: &str| {
        d.list("contacts.list")
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["npub"] == other)
            .map(|c| c["lane"].clone())
            .unwrap_or(Value::Null)
    };
    let (la, lb) = (lane_of(&alice, &nb), lane_of(&bob, &na));
    let sas_a = alice
        .call("enrollment.sas", json!({ "npub": nb }))
        .map(|v| v["sas"].clone())
        .unwrap_or(Value::Null);
    let sas_b = bob
        .call("enrollment.sas", json!({ "npub": na }))
        .map(|v| v["sas"].clone())
        .unwrap_or(Value::Null);
    let six = sas_a
        .as_str()
        .is_some_and(|s| s.chars().filter(char::is_ascii_digit).count() == 6);
    let ok = running
        && established
        && acc["inviter"] == na
        && la == 1
        && lb == 1
        && six
        && sas_a == sas_b
        && alice.ok("invite.state", json!({ "id": inv["id"] }))["state"] != "outstanding";
    report(
        "NE1",
        ok,
        &format!(
            "established={established} in {enroll_s:.0} s; lanes {la} {lb}; sas equal={}",
            sas_a == sas_b
        ),
    );
    if !ok {
        failed.push("NE1");
    }

    // NE2: the 1:1 conversation, a message each way
    let t1 = Instant::now();
    let conv = wait(CONVERSATION_S, || {
        conversations(&alice, &nb) == 1 && conversations(&bob, &na) == 1
    });
    let conv_s = t1.elapsed().as_secs_f64();
    let r = if conv {
        both_ways(&alice, &bob, "ne2", MESSAGE_S)
    } else {
        Err(format!("no conversation in {CONVERSATION_S} s"))
    };
    let msg_events =
        alice.has_event("message", "author", &nb) && bob.has_event("message", "author", &na);
    let ok = r.is_ok() && msg_events;
    report(
        "NE2",
        ok,
        &format!("conversation in {conv_s:.0} s; {r:?}; message events={msg_events}"),
    );
    if !ok {
        failed.push("NE2");
    }

    // NE3: Bob locks; Alice's text waits for him; he unlocks and gets it
    let locked = bob.call("lock", json!({})).is_ok() && bob.node()["state"] == "stopped";
    let text3 = "ne3: alice to bob while bob is locked";
    let sent = alice
        .call("send_message", json!({ "to": nb, "text": text3 }))
        .is_ok();
    std::thread::sleep(Duration::from_secs(15));
    let t3 = Instant::now();
    let unlocked = bob.call("unlock", json!({})).is_ok() && bob.wait_node_running(60);
    let got = unlocked && wait(RESTART_MESSAGE_S, || bob.count_text(&na, text3) >= 1);
    let got_s = t3.elapsed().as_secs_f64();
    let once = bob.count_text(&na, text3) == 1;
    let ok = locked && sent && unlocked && got && once;
    report(
        "NE3",
        ok,
        &format!(
            "locked={locked} sent={sent} unlocked={unlocked}; arrived {got} in {got_s:.0} s after unlock, once={once}"
        ),
    );
    if !ok {
        failed.push("NE3");
    }

    // NE4: Bob's inimd restarts (key file: unlocked at start), the node
    // starts by itself; a program that follows his events goes on from its
    // place; a message each way
    let place = bob.ok("wait_events", json!({ "last": 0 }));
    let code = bob.stop();
    bob.restart();
    let started = bob.wait_node_running(60);
    let (goes_on, heard) = bob.goes_on(&place);
    let r = both_ways(&alice, &bob, "ne4", RESTART_MESSAGE_S);
    let errors = (
        alice.node()["step_errors"].as_u64(),
        bob.node()["step_errors"].as_u64(),
    );
    let ok = code == Some(0) && started && goes_on && r.is_ok();
    report(
        "NE4",
        ok,
        &format!(
            "stopped with {code:?}; node running at start={started}; events go on from {}={goes_on} {heard:?}; {r:?}; step_errors {errors:?}",
            place["next"]
        ),
    );
    if !ok {
        failed.push("NE4");
    }

    // NE5: both stop cleanly; the attached routers keep running
    let ca = alice.stop();
    let cb = bob.stop();
    let sock = PathBuf::from(env("INIM_STAND_SOCKDIR"));
    let routers_up = ["srv", "cli"].iter().all(|r| {
        std::os::unix::net::UnixStream::connect(sock.join(format!("{r}-ctl.sock"))).is_ok()
    });
    let panics = [&alice, &bob].iter().any(|d| {
        std::fs::read_to_string(&d.log)
            .unwrap_or_default()
            .contains("panicked")
    });
    let ok = ca == Some(0) && cb == Some(0) && routers_up && !panics;
    report(
        "NE5",
        ok,
        &format!("exit {ca:?} {cb:?}; routers up={routers_up}; panics={panics}"),
    );
    if !ok {
        failed.push("NE5");
    }
    assert!(failed.is_empty(), "rows failed: {failed:?}");
}

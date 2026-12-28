//! A text to a node that has just started again, with WP4 patch D3's
//! `HELLO` (Phase 4 WP5 patch 5c): rows NE6 and NE7 of
//! docs/plans/p4-test-matrix.md. Ignored: run by crates/ci/p4-stand.sh in
//! job p4-stand, on WP5b's stand after `stand_wp5b`, with the same
//! variables:
//!
//!   INIM_STAND_SOCKDIR  the stand's socket directory
//!   INIM_STAND_WDIR     the stand's directory (ff1/, ff2/: explicit peers)
//!   INIM_STAND_OUT      report directory: p4-wp5c.txt (one line per row),
//!                       wp5c/alice.log and wp5c/bob.log (inimd's logs)
//!
//! Alice's inimd is attached to router `srv`, Bob's to `cli`, as in
//! `stand_wp5b` (fresh profiles). NE6: Bob locks, Alice writes, Bob unlocks.
//! NE7: Bob's inimd stops, Alice writes, it starts again, Bob writes. The
//! texts arrive within 60 s of the first E3 of Bob's lane (its LeaseSet
//! verified: `HELLO` leaves then), and that E3 comes within 180 s of the
//! unlock or the start (the router's own publication, 10 … 47 s on the two
//! experts' stands). Without a `HELLO` that arrives a text took 114 … 293 s
//! from the unlock or the start (NE3, NE4: i2pd keeps the stale ECIES
//! session, the node's retries back off).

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

fn env(k: &str) -> String {
    std::env::var(k)
        .unwrap_or_else(|_| panic!("{k} is not set (run through crates/ci/p4-stand.sh)"))
}

fn out_dir() -> Option<PathBuf> {
    std::env::var_os("INIM_STAND_OUT").map(PathBuf::from)
}

fn report(row: &str, ok: bool, facts: &str) {
    let line = format!("WP5c {row} {} {facts}", if ok { "PASS" } else { "FAIL" });
    println!("{line}");
    if let Some(o) = out_dir() {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(o.join("p4-wp5c.txt"))
            .expect("p4-wp5c.txt");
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

    /// All events of this run so far.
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

/// Limit of NE6 and NE7: the texts after the first E3 of Bob's lane
/// (seconds).
const AFTER_E3_S: u64 = 60;
/// Limit of that E3 after the unlock or the start (seconds): the router
/// builds its tunnels, publishes the LeaseSet (again at least 20 s later when
/// it changed, `PUBLISH_MIN_INTERVAL`) and reads it back.
const E3_S: u64 = 180;
/// The node `running` after `inimd` starts (seconds).
const NODE_S: u64 = 60;
/// Bob's `inimd` stops this long after NE6: more than the 5 s between two
/// resets of a contact (`HELLO_RESET_MIN_MS`), and soon enough that Alice's
/// router still holds a session with Bob's lane younger than the 120 s after
/// which i2pd replaces it by itself.
const BETWEEN_S: u64 = 10;

/// Waits for the first E3 of Bob's lane since his node started. The lane is
/// his only Destination (he made no invitation and no link), and a node's
/// counters start with it.
fn wait_e3(d: &Daemon, secs: u64) -> bool {
    wait(secs, || {
        d.node()["counters"]["leaseset_verified"]
            .as_u64()
            .unwrap_or(0)
            >= 1
    })
}

/// Both nodes' counters and their transports' stats, for the test log (counts
/// only; not a criterion).
fn dump(row: &str, alice: &Daemon, bob: &Daemon) {
    for (who, d) in [("alice", alice), ("bob", bob)] {
        let n = d.node();
        println!(
            "{row} {who} counters {} transport {}",
            n["counters"], n["transport"]
        );
    }
}

/// The counters the rows report: Bob's lane opened, Alice took his `HELLO`.
const BOB: &[&str] = &[
    "hello_sent",
    "hello_retry",
    "hello_answered",
    "hello_heard",
    "hello_given_up",
    "hello_not_needed",
];
const ALICE: &[&str] = &[
    "hello",
    "hello_reset",
    "hello_reset_cleared",
    "hello_repeat",
    "hello_limited",
];

fn counters(d: &Daemon, keys: &[&str]) -> String {
    let c = &d.node()["counters"];
    keys.iter()
        .map(|k| format!("{k}={}", c[*k].as_u64().unwrap_or(0)))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
#[ignore = "needs the fork stand (crates/ci/p4-stand.sh)"]
fn stand_wp5c() {
    let t = tempfile::tempdir().expect("tmp");
    let logs = match out_dir() {
        Some(o) => o.join("wp5c"),
        None => t.path().join("logs"),
    };
    std::fs::create_dir_all(&logs).expect("logs");
    let alice = Daemon::start(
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

    // setup: enrolled, the 1:1 conversation, a text each way (as NE1, NE2)
    let running = alice.wait_node_running(60) && bob.wait_node_running(60);
    let (na, nb) = (alice.npub(), bob.npub());
    let inv = alice.ok(
        "invite.create",
        json!({ "ttl_s": 3600, "auto_accept": true }),
    );
    bob.ok("invite.accept", json!({ "uri": inv["uri"] }));
    let setup = running
        && wait(ENROLL_S, || {
            alice.has_event("enrollment.established", "npub", &nb)
                && bob.has_event("enrollment.established", "npub", &na)
        })
        && wait(CONVERSATION_S, || {
            conversations(&alice, &nb) == 1 && conversations(&bob, &na) == 1
        });
    let talk = if setup {
        both_ways(&alice, &bob, "setup", MESSAGE_S)
    } else {
        Err("not enrolled".into())
    };
    println!("setup: running={running} enrolled and conversation={setup}; {talk:?}");
    let ready = setup && talk.is_ok();

    // NE6: lock, a text, unlock
    let text6 = "ne6: alice to bob while bob is locked";
    let (mut ok6, mut facts6) = (false, format!("setup failed: {talk:?}"));
    if ready {
        let locked = bob.call("lock", json!({})).is_ok() && bob.node()["state"] == "stopped";
        let sent = alice
            .call("send_message", json!({ "to": nb, "text": text6 }))
            .is_ok();
        std::thread::sleep(Duration::from_secs(15));
        let unlocked = bob.call("unlock", json!({})).is_ok();
        let t_unlock = Instant::now();
        let e3 = unlocked && wait_e3(&bob, E3_S);
        let e3_s = t_unlock.elapsed().as_secs_f64();
        let got = e3 && wait(AFTER_E3_S, || bob.count_text(&na, text6) >= 1);
        let secs = t_unlock.elapsed().as_secs_f64();
        let once = bob.count_text(&na, text6) == 1;
        ok6 = locked && sent && unlocked && e3 && got && once;
        facts6 = format!(
            "locked={locked} sent={sent} unlocked={unlocked}; E3={e3} {e3_s:.1} s after the unlock; arrived {got} {:.1} s after the E3 ({secs:.1} s after the unlock), once={once}; bob {}; alice {}",
            secs - e3_s,
            counters(&bob, BOB),
            counters(&alice, ALICE),
        );
    }
    if ready {
        dump("NE6", &alice, &bob);
    }
    report("NE6", ok6, &facts6);
    if !ok6 {
        failed.push("NE6");
    }

    // NE7: Bob's inimd stops, a text, it starts again; a text each way
    let (mut ok7, mut facts7) = (false, "setup failed".to_owned());
    if ready {
        std::thread::sleep(Duration::from_secs(BETWEEN_S));
        let code = bob.stop();
        let text7 = "ne7: alice to bob while bob's inimd is down";
        let sent = alice
            .call("send_message", json!({ "to": nb, "text": text7 }))
            .is_ok();
        std::thread::sleep(Duration::from_secs(10));
        bob.restart();
        let t_start = Instant::now();
        let started = bob.wait_node_running(NODE_S);
        let back = "ne7: bob to alice after his start";
        let sent_back = started
            && bob
                .call("send_message", json!({ "to": na, "text": back }))
                .is_ok();
        let e3 = started && wait_e3(&bob, E3_S.saturating_sub(t_start.elapsed().as_secs()));
        let e3_s = t_start.elapsed().as_secs_f64();
        let got = e3
            && wait(AFTER_E3_S, || {
                bob.count_text(&na, text7) >= 1 && alice.count_text(&nb, back) >= 1
            });
        let secs = t_start.elapsed().as_secs_f64();
        let once = bob.count_text(&na, text7) == 1 && alice.count_text(&nb, back) == 1;
        let facts = format!(
            "stopped with {code:?}; running={started}; sent={sent} back={sent_back}; E3={e3} {e3_s:.1} s after the start; both arrived {got} {:.1} s after the E3 ({secs:.1} s after the start), once={once}; bob {}; alice {}",
            secs - e3_s,
            counters(&bob, BOB),
            counters(&alice, ALICE),
        );
        dump("NE7", &alice, &bob);
        ok7 = code == Some(0) && started && sent && sent_back && e3 && got && once;
        facts7 = facts;
    }
    // both stop cleanly; the attached routers keep running
    let mut alice = alice;
    let (ca, cb) = (alice.stop(), bob.stop());
    let sock = PathBuf::from(env("INIM_STAND_SOCKDIR"));
    let routers_up = ["srv", "cli"].iter().all(|r| {
        std::os::unix::net::UnixStream::connect(sock.join(format!("{r}-ctl.sock"))).is_ok()
    });
    let clean = ca == Some(0) && cb == Some(0) && routers_up;
    report(
        "NE7",
        ok7 && clean,
        &format!("{facts7}; exit {ca:?} {cb:?}; routers up={routers_up}"),
    );
    if !(ok7 && clean) {
        failed.push("NE7");
    }
    assert!(failed.is_empty(), "rows failed: {failed:?}");
}

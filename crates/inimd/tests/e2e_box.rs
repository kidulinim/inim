//! A person found by npub, over real routers and through `inimd`'s API
//! (Phase 4 WP3 patch 7, ADR-024): rows NE8 and NE9 of
//! docs/plans/p4-test-matrix.md. Ignored: run by crates/ci/p4-stand.sh in
//! job p4-stand, on WP5b's stand after `stand_wp5c`, with the same
//! variables:
//!
//!   INIM_STAND_SOCKDIR  the stand's socket directory
//!   INIM_STAND_WDIR     the stand's directory (ff1/, ff2/: explicit peers)
//!   INIM_STAND_OUT      report directory: p4-wp5d.txt (one line per row),
//!                       wp5d/alice.log and wp5d/bob.log (inimd's logs)
//!
//! Alice's inimd is attached to router `srv`, Bob's to `cli`, as in
//! `stand_wp5b` (fresh profiles). NE8: Bob has Alice's npub and nothing
//! else; she has her box on and her requests on the screen. He looks for
//! her, she says yes, they write to each other. NE9: afterwards nothing of
//! the request is left in the box. The rest of ADR-024 on the stand (days
//! apart, attackers, two who look for each other) is WP4 patch D10.2's.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use inim_els::record::SlotDay;
use inim_i2cp::control::{Control, NetdbEnd};
use inim_ipc::{Client, ClientError};
use inim_wire::request_box::{BoxRecord, slot_seeds};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const BIN: &str = env!("CARGO_BIN_EXE_inimd");
/// Limits of the rows (seconds). The request at its owner: ADR-024's five
/// minutes for two who sit at their screens.
const FOUND_S: u64 = 300;
const ENROLL_S: u64 = 600;
const CONVERSATION_S: u64 = 300;
const MESSAGE_S: u64 = 300;
/// The request on all of its eight days, from its start: three at a time.
const PLACED_S: u64 = 300;
/// The box empty again, after the search ended: eight days are wiped three
/// at a time, about half a minute each.
const WIPED_S: u64 = 420;

fn env(k: &str) -> String {
    std::env::var(k)
        .unwrap_or_else(|_| panic!("{k} is not set (run through crates/ci/p4-stand.sh)"))
}

fn out_dir() -> Option<PathBuf> {
    std::env::var_os("INIM_STAND_OUT").map(PathBuf::from)
}

fn report(row: &str, ok: bool, facts: &str) {
    let line = format!("WP5d {row} {} {facts}", if ok { "PASS" } else { "FAIL" });
    println!("{line}");
    if let Some(o) = out_dir() {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(o.join("p4-wp5d.txt"))
            .expect("p4-wp5d.txt");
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
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let up = inim_ipc::read_token(&dir.join("ipc.token"))
                .ok()
                .and_then(|tok| {
                    let mut c =
                        Client::connect(&dir.join("inimd.sock"), Duration::from_secs(5)).ok()?;
                    c.hello(&tok, "nb").ok()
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
        c.hello(&token, "nb").expect("hello");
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

/// The occupied cells in the newest record of every slot of `npub`'s box, on
/// the eight days a request is put for, as anybody can read them through
/// `router`; and how many records there are.
fn cells_left(router: &str, npub: &str) -> Result<(usize, usize), String> {
    let npub = inim_core::identity::parse_npub(npub).map_err(|e| e.to_string())?;
    let today = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs()
        / 86_400) as u32;
    let sock = PathBuf::from(env("INIM_STAND_SOCKDIR")).join(format!("{router}-ctl.sock"));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let s = tokio::net::UnixStream::connect(sock)
            .await
            .map_err(|e| e.to_string())?;
        let mut c = Control::connect(s).await.map_err(|e| e.to_string())?;
        let (mut cells, mut records) = (0, 0);
        for day in today..=today + 7 {
            let slots: Vec<SlotDay> = slot_seeds(&npub)
                .iter()
                .map(|s| SlotDay::new(s, day))
                .collect::<Result<_, _>>()
                .map_err(|e| e.to_string())?;
            let keys: Vec<[u8; 32]> = slots.iter().map(SlotDay::store_hash).collect();
            let mut parts = Vec::new();
            let end = c
                .netdb_get(&keys, day, "i2pd", 4, |p| parts.push(p))
                .await
                .map_err(|e| e.to_string())?;
            if end != NetdbEnd::Done || parts.len() != 8 {
                return Err(format!("day {day}: {end:?}, {} answers", parts.len()));
            }
            for (k, p) in slots
                .iter()
                .zip(&keys)
                .filter_map(|(s, k)| parts.iter().find(|p| p.key == *k).map(|p| (s, p)))
            {
                if p.asked != 2 {
                    return Err(format!("day {day}: {p:?}"));
                }
                let mut newest = None;
                for c in &p.copies {
                    let r = k.open(c).map_err(|e| e.to_string())?;
                    if newest.as_ref().is_none_or(|(at, _)| r.published > *at) {
                        newest = Some((r.published, r.payload));
                    }
                }
                if let Some((_, payload)) = newest {
                    records += 1;
                    let rec = BoxRecord::decode(&payload).map_err(|e| e.to_string())?;
                    cells += rec.occupied().count();
                }
            }
        }
        Ok((cells, records))
    })
}

fn netdb(d: &Daemon) -> String {
    let t = d.node()["transport"].clone();
    t.as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.starts_with("netdb_"))
        .map(|(k, v)| format!("{}={v}", &k[6..]))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
#[ignore = "needs the fork stand (crates/ci/p4-stand.sh)"]
fn stand_wp5d() {
    let t = tempfile::tempdir().expect("tmp");
    let logs = match out_dir() {
        Some(o) => o.join("wp5d"),
        None => t.path().join("logs"),
    };
    std::fs::create_dir_all(&logs).expect("logs");
    let start = |name: &'static str, router: &str| {
        Daemon::start(
            name,
            &t.path().join(name),
            &logs.join(format!("{name}.log")),
            stand_args(router),
        )
    };
    let (mut alice, mut bob) = (start("alice", "srv"), start("bob", "cli"));
    for d in [&alice, &bob] {
        d.ok(
            "initialize",
            json!({ "mode": "keyfile", "keyfile": t.path().join(format!("{}.key", d.name)) }),
        );
        d.ok("generate_identity", json!({}));
    }
    let running = alice.wait_node_running(60) && bob.wait_node_running(60);
    let (na, nb) = (alice.npub(), bob.npub());
    let mut failed = Vec::new();

    // NE8: from the npub alone to messages both ways
    let off = alice.ok("box.reading", json!({}))["reading"] == "off";
    alice.ok("box.reading", json!({ "reading": "daily" }));
    let t0 = Instant::now();
    let s = bob.ok(
        "search.start",
        json!({ "npub": na, "name": "Bob", "note": "found by npub" }),
    );
    let placing = s["state"] == "placing";
    // she looks at her requests: read every two minutes, a quarter of an
    // hour from the last look on
    alice.ok("box.screen", json!({ "shown": true }));
    let waiting = || {
        alice
            .list("requests.list")
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let found = running && wait(FOUND_S, || !waiting().is_empty());
    let found_s = t0.elapsed().as_secs_f64();
    let q = waiting();
    let right = q.len() == 1
        && q[0]["id"] == s["id"]
        && q[0]["npub"] == nb
        && q[0]["by_npub"] == true
        && q[0]["name"] == json!({ "text": "Bob", "untrusted": true })
        && q[0]["note"] == json!({ "text": "found by npub", "untrusted": true });
    let mut facts = format!(
        "box off at first={off}; the request at its owner after {found_s:.1} s={found}, as written={right}"
    );
    // She may find it with her first reading, seconds after he began, on three
    // days of the eight; then a yes ends the search with the others never
    // written, and NE9 has fewer records to look into than it asks for (INIM's
    // run 52123303624). So she says yes when it is on all of them.
    let placed = found && wait(PLACED_S, || bob.list("search.list")[0]["state"] == "kept");
    let placed_s = t0.elapsed().as_secs_f64();
    facts += &format!(", on all its days {placed_s:.1} s after the start={placed}");
    let mut ok8 = off && placing && found && right && placed;
    if ok8 {
        alice.ok(
            "requests.accept",
            json!({ "id": q[0]["id"], "npub": q[0]["npub"] }),
        );
        let t1 = Instant::now();
        let met = wait(ENROLL_S, || {
            alice.has_event("enrollment.established", "npub", &nb)
                && bob.has_event("enrollment.established", "npub", &na)
        }) && wait(CONVERSATION_S, || {
            conversations(&alice, &nb) == 1 && conversations(&bob, &na) == 1
        });
        let met_s = t1.elapsed().as_secs_f64();
        let talk = if met {
            both_ways(&alice, &bob, "ne8", MESSAGE_S)
        } else {
            Err("no contact".into())
        };
        let list = bob.list("search.list");
        let over = list[0]["state"] == "found" && list.as_array().map(Vec::len) == Some(1);
        let none = waiting().is_empty() && bob.list("invite.list") == json!([]);
        ok8 = met && talk.is_ok() && over && none;
        facts += &format!(
            "; contacts {met_s:.1} s after her yes={met}; a text each way {talk:?} s; the search is over={over}, no request left waiting={none}"
        );
    }
    report("NE8", ok8, &facts);
    println!("NE8 alice {} bob {}", netdb(&alice), netdb(&bob));
    if !ok8 {
        failed.push("NE8");
    }

    // NE9: nothing of it stays in the box
    let (mut ok9, mut facts) = (false, "NE8 failed".to_owned());
    if ok8 {
        let t2 = Instant::now();
        let wiped = wait(WIPED_S, || {
            bob.node()["counters"]["search_wiped"].as_u64() == Some(1)
        });
        let wiped_s = t2.elapsed().as_secs_f64();
        // a stranger looks, through either router; a reading may need another
        // pair of tunnels
        let mut left = Err("not read".to_owned());
        for router in ["cli", "srv", "cli", "srv"] {
            left = cells_left(router, &na);
            if left.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_secs(5));
        }
        let quiet = [&alice, &bob].iter().all(|d| d.node()["step_errors"] == 0);
        ok9 = wiped && matches!(left, Ok((0, n)) if n >= 8) && quiet;
        facts = format!(
            "wiped {wiped_s:.1} s later={wiped}; cells and records left on eight days {left:?}; no step errors={quiet}"
        );
    }
    report("NE9", ok9, &facts);
    if !ok9 {
        failed.push("NE9");
    }
    println!("NE9 alice {} bob {}", netdb(&alice), netdb(&bob));
    let (ca, cb) = (alice.stop(), bob.stop());
    assert_eq!((ca, cb), (Some(0), Some(0)), "exit codes");
    assert!(failed.is_empty(), "failed rows: {failed:?}");
}

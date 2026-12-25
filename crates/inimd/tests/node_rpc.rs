//! The node inside inimd without a network (Phase 4 WP5b): rows NU1 … NU6
//! of docs/plans/p4-test-matrix.md (NU7: crates/inim-cli/tests/cli.rs);
//! patch 5c: NU8 (`invite.revoke`); WP3 patch 7: NU10 … NU12 (`search.*`,
//! `box.*`; NU11 and NU12 with a network database behind the control socket).
//! Each inimd is attached to socket paths where nothing listens: the node
//! and the transport run, the transport keeps reconnecting, and everything up
//! to the network can be checked.

#[path = "../../inim-transport/tests/fake_router/mod.rs"]
mod fake_router;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use fake_router::FakeRouter;
use inim_els::record::SlotDay;
use inim_ipc::{Client, ClientError, NoParams};
use inim_wire::request_box::{BoxRecord, slot_seeds};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_inimd");

struct Daemon {
    child: Child,
    dir: PathBuf,
    log: PathBuf,
}

/// `--router-i2cp` / `--router-control` under `tmp` (nothing listens).
fn attach_args(tmp: &Path) -> Vec<String> {
    vec![
        "--router-i2cp".into(),
        tmp.join("none-i2cp.sock").display().to_string(),
        "--router-control".into(),
        tmp.join("none-ctl.sock").display().to_string(),
    ]
}

impl Daemon {
    fn start(dir: &Path, extra: &[String]) -> Daemon {
        let log = dir.with_extension("log");
        let f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log)
            .expect("log");
        let child = Command::new(BIN)
            .arg("--profile")
            .arg(dir)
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
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let up = inim_ipc::read_token(&dir.join("ipc.token"))
                .ok()
                .and_then(|tok| {
                    let mut c =
                        Client::connect(&dir.join("inimd.sock"), Duration::from_secs(5)).ok()?;
                    c.hello(&tok, "nu").ok()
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
        let mut c = Client::connect(&self.dir.join("inimd.sock"), Duration::from_secs(90))
            .expect("connect");
        c.hello(&token, "nu").expect("hello");
        c
    }

    /// A call: the result, or (code, reason) of the error.
    fn call(&self, method: &str, params: Value) -> Result<Value, (String, Option<String>)> {
        match self.client().call(method, &params) {
            Ok(v) => Ok(v),
            Err(ClientError::Rpc(r)) => Err((
                r.app_code().unwrap_or("-").to_owned(),
                r.data.as_ref().and_then(|d| d.reason.clone()),
            )),
            Err(e) => panic!("{method}: {e}\n{}", self.log()),
        }
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e:?}\n{}", self.log()))
    }

    fn code(&self, method: &str, params: Value) -> String {
        match self.call(method, params) {
            Ok(v) => panic!("{method}: expected an error, got {v}"),
            Err((c, _)) => c,
        }
    }

    fn refused(&self, method: &str, params: Value) -> String {
        match self.call(method, params) {
            Err((c, Some(r))) if c == "refused" => r,
            other => panic!("{method}: expected refused, got {other:?}"),
        }
    }

    fn node(&self) -> Value {
        self.ok("info", json!({}))["node"].clone()
    }

    fn wait_node(&self, state: &str, secs: u64) -> Value {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            let n = self.node();
            if n["state"] == state {
                return n;
            }
            assert!(
                Instant::now() < deadline,
                "node not {state}: {n}\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn init_keyfile(&self, key: &Path, lock_timeout_s: Option<u64>) {
        self.ok(
            "initialize",
            json!({ "mode": "keyfile", "keyfile": key, "lock_timeout_s": lock_timeout_s }),
        );
    }

    fn events(&self, since: u64) -> Value {
        self.ok("wait_events", json!({ "since": since }))
    }

    fn stop(mut self) -> std::process::ExitStatus {
        let _ = self.client().call("shutdown", &NoParams {});
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            if let Some(s) = self.child.try_wait().expect("wait") {
                return s;
            }
            assert!(Instant::now() < deadline, "inimd did not stop");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A daemon with a key-file profile and an identity, its node running.
fn ready(tmp: &Path, name: &str) -> Daemon {
    let d = Daemon::start(&tmp.join(name), &attach_args(tmp));
    d.init_keyfile(&tmp.join(format!("{name}.key")), None);
    d.ok("generate_identity", json!({}));
    d.wait_node("running", 30);
    d
}

fn exit_code(args: &[&str], tmp: &Path) -> i32 {
    let out = Command::new(BIN)
        .arg("--profile")
        .arg(tmp.join("refused"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("run inimd");
    assert!(
        !tmp.join("refused").join("inimd.sock").exists(),
        "{args:?} started a daemon"
    );
    out.status.code().unwrap_or(-1)
}

/// NU1: router flags; a daemon without a router has no node.
#[test]
fn nu1_options() {
    let t = tempfile::tempdir().expect("tmp");
    let tmp = t.path();
    let i = tmp.join("i.sock").display().to_string();
    let c = tmp.join("c.sock").display().to_string();
    let usage: Vec<Vec<&str>> = vec![
        vec!["--router-i2cp", &i],
        vec!["--router-control", &c],
        vec![
            "--router",
            "/bin/true",
            "--router-i2cp",
            &i,
            "--router-control",
            &c,
        ],
        vec!["--router-i2cp", "rel-i.sock", "--router-control", &c],
        vec![
            "--router-i2cp",
            &i,
            "--router-control",
            &c,
            "--session-option",
            "inbound.length=2",
        ],
        vec![
            "--router-i2cp",
            &i,
            "--router-control",
            &c,
            "--test-net",
            "2",
        ],
        vec![
            "--router-i2cp",
            &i,
            "--router-control",
            &c,
            "--test-net",
            "0",
        ],
        vec![
            "--router-i2cp",
            &i,
            "--router-control",
            &c,
            "--test-net",
            "77",
            "--session-option",
            "inim.allowlist=false",
        ],
        vec![
            "--router-i2cp",
            &i,
            "--router-control",
            &c,
            "--test-net",
            "77",
            "--session-option",
            "a=b c",
        ],
        vec![
            "--router-i2cp",
            &i,
            "--router-control",
            &c,
            "--test-net",
            "77",
            "--session-option",
            "x",
        ],
        vec![
            "--router-i2cp",
            &i,
            "--router-control",
            &c,
            "--test-net",
            "77",
            "--session-option",
            "a=1",
            "--session-option",
            "a=2",
        ],
        vec![
            "--router-i2cp",
            &i,
            "--router-control",
            &c,
            "--router-loglevel",
            "info",
        ],
        vec!["--session-option", "a=1"],
        // the lane's size: a test network's, 1 … 78
        vec!["--lane-keys", "1"],
        vec![
            "--router-i2cp",
            &i,
            "--router-control",
            &c,
            "--lane-keys",
            "1",
        ],
        vec![
            "--router-i2cp",
            &i,
            "--router-control",
            &c,
            "--test-net",
            "77",
            "--lane-keys",
            "0",
        ],
        vec![
            "--router-i2cp",
            &i,
            "--router-control",
            &c,
            "--test-net",
            "77",
            "--lane-keys",
            "79",
        ],
    ];
    for a in &usage {
        assert_eq!(exit_code(a, tmp), 2, "{a:?}");
    }

    // attached, test network, two session options
    let d = Daemon::start(
        &tmp.join("a"),
        &[
            attach_args(tmp),
            vec![
                "--test-net".into(),
                "77".into(),
                "--session-option".into(),
                "inbound.length=2".into(),
                "--session-option".into(),
                "explicitPeers=abc,def".into(),
            ],
        ]
        .concat(),
    );
    let n = d.node();
    assert_eq!(n["state"], "stopped");
    assert_eq!(n["router"], "attached");
    assert_eq!(
        n["session_options"],
        json!(["explicitPeers", "inbound.length"])
    );
    assert_eq!(n["i2cp"], json!(tmp.join("none-i2cp.sock")));
    assert_eq!(d.stop().code(), Some(0));

    // no router: no node
    let d = Daemon::start(&tmp.join("b"), &[]);
    d.init_keyfile(&tmp.join("b.key"), None);
    d.ok("generate_identity", json!({}));
    assert_eq!(d.node()["state"], "not_configured");
    for m in ["invite.list", "contacts.list", "requests.list", "link.list"] {
        assert_eq!(d.code(m, json!({})), "no_router", "{m}");
    }
    let e = d.events(0);
    assert_eq!(e["events"], json!([]));
    assert_eq!(e["next"], 0);
    assert_eq!(d.stop().code(), Some(0));
    println!("NU1 PASS {} refused flag sets", usage.len());
}

/// NU2: the node runs while the profile is unlocked with an identity.
#[test]
fn nu2_lifecycle() {
    let t = tempfile::tempdir().expect("tmp");
    let tmp = t.path();
    let dir = tmp.join("p");
    let key = tmp.join("p.key");
    let d = Daemon::start(&dir, &attach_args(tmp));
    assert_eq!(d.node()["state"], "stopped");
    assert_eq!(d.code("invite.list", json!({})), "not_initialized");
    d.init_keyfile(&key, None);
    assert_eq!(d.code("invite.list", json!({})), "no_identity");
    assert_eq!(d.node()["state"], "stopped");
    let id = d.ok("generate_identity", json!({}));
    let npub = id["identity"]["npub"].as_str().expect("npub").to_owned();
    let t0 = Instant::now();
    let n = d.wait_node("running", 30);
    let opened = t0.elapsed();
    assert_eq!(n["npub"], npub);
    assert_eq!(n["starts"], 1);
    let ev = d.events(0);
    assert_eq!(ev["events"][0]["id"], 1);
    assert_eq!(ev["events"][0]["type"], "node.started");
    assert_eq!(ev["events"][0]["npub"], npub);
    for f in ["inim.db", "engine.db"] {
        let head = std::fs::read(dir.join(f)).expect(f);
        assert!(
            head.len() > 16 && &head[..16] != b"SQLite format 3\0",
            "{f} not encrypted"
        );
    }

    let inv = d.ok("invite.create", json!({}));
    d.ok("lock", json!({}));
    assert_eq!(d.node()["state"], "stopped");
    assert_eq!(d.code("invite.list", json!({})), "locked");
    let ev = d.events(1);
    assert_eq!(ev["events"][0]["type"], "node.stopped");
    assert_eq!(ev["events"][0]["reason"], "lock");
    d.ok("unlock", json!({}));
    let n = d.wait_node("running", 30);
    assert_eq!(n["starts"], 2);
    assert_eq!(d.ok("invite.list", json!({}))[0]["id"], inv["id"]);
    let log_before = d.log();
    assert_eq!(d.stop().code(), Some(0));
    let log = std::fs::read_to_string(dir.with_extension("log")).expect("log");
    let tail = &log[log_before.len()..];
    let stopped = tail
        .find("node stopped reason=\"shutdown\"")
        .expect("node stopped");
    let locked = tail
        .find("profile locked reason=Shutdown")
        .expect("profile locked");
    assert!(stopped < locked, "the node stops before the profile locks");

    // a restart unlocks unattended (key file) and the node starts by itself
    let d = Daemon::start(&dir, &attach_args(tmp));
    let n = d.wait_node("running", 30);
    assert_eq!(n["npub"], npub);
    assert_eq!(d.ok("invite.list", json!({}))[0]["id"], inv["id"]);
    assert_eq!(d.stop().code(), Some(0));
    println!("NU2 PASS opened in {} ms", opened.as_millis());
}

/// NU3: the methods without a network (two profiles A and B).
#[test]
fn nu3_methods_offline() {
    let t = tempfile::tempdir().expect("tmp");
    let tmp = t.path();
    let a = ready(tmp, "a");
    let b = ready(tmp, "b");
    let na = a.node()["npub"].as_str().expect("npub").to_owned();
    let nb = b.node()["npub"].as_str().expect("npub").to_owned();

    // invitations
    let unix_now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_secs()
    };
    let before = unix_now();
    let inv = a.ok("invite.create", json!({ "name": "Alice" }));
    let after = unix_now();
    let uri = inv["uri"].as_str().expect("uri").to_owned();
    assert!(uri.starts_with("inim://i/"));
    // 600 s from a moment inside the call, however long the call took
    let expires = inv["expires_at"].as_u64().expect("expires");
    assert!(
        (before + 598..=after + 602).contains(&expires),
        "{expires}: called {before}, answered {after}"
    );
    assert_eq!(inv["auto_accept"], false);
    assert_eq!(inv["state"], "outstanding");
    assert_eq!(
        a.refused("invite.create", json!({ "ttl_s": 0 })),
        "invitation_lifetime"
    );
    assert_eq!(
        a.refused("invite.create", json!({ "ttl_s": 8 * 86_400 })),
        "invitation_lifetime"
    );
    let auto = a.ok(
        "invite.create",
        json!({ "ttl_s": 86_400, "auto_accept": true }),
    );
    assert_eq!(auto["auto_accept"], true);
    let list = a.ok("invite.list", json!({}));
    assert_eq!(list.as_array().map(Vec::len), Some(2));
    assert_eq!(
        a.ok("invite.state", json!({ "id": inv["id"] }))["state"],
        "outstanding"
    );
    assert_eq!(
        a.code("invite.state", json!({ "id": "00".repeat(16) })),
        "not_found"
    );
    assert_eq!(
        a.code("invite.state", json!({ "id": "xyz" })),
        "invalid_params"
    );
    assert_eq!(
        a.code("invite.create", json!({ "ttl": 5 })),
        "invalid_params",
        "unknown fields are refused"
    );

    let pv = b.ok("invite.preview", json!({ "uri": uri }));
    assert_eq!(pv["inviter"], na);
    assert_eq!(pv["id"], inv["id"]);
    assert_eq!(pv["link"], false);
    assert_eq!(pv["name"], json!({ "text": "Alice", "untrusted": true }));
    let own = a.refused("invite.accept", json!({ "uri": uri }));
    let acc = b.ok(
        "invite.accept",
        json!({ "uri": uri, "name": "Bob", "note": "hi" }),
    );
    assert_eq!(acc["inviter"], na);
    assert_eq!(acc["id"], inv["id"]);
    let st = b.ok(
        "enrollment.state",
        json!({ "id": inv["id"], "inviter": na }),
    )["state"]
        .clone();
    assert_eq!(st, acc["state"]);
    assert_eq!(
        b.code(
            "enrollment.state",
            json!({ "id": inv["id"], "inviter": nb })
        ),
        "not_found"
    );
    assert_eq!(
        b.code("invite.preview", json!({ "uri": "inim://i/AAAA" })),
        "refused"
    );

    // links
    let l = a.ok("link.create", json!({}));
    assert!(l["uri"].as_str().expect("uri").starts_with("inim://i/"));
    assert_eq!(l["expires_at"], Value::Null);
    let ls = a.ok("link.list", json!({}));
    assert_eq!(ls[0]["id"], l["id"]);
    assert_eq!(ls[0]["state"], "active");
    assert_eq!(ls[0]["waiting"], 0);
    assert_eq!(
        b.ok("invite.preview", json!({ "uri": l["uri"] }))["link"],
        true
    );
    assert_eq!(
        a.ok("link.revoke", json!({ "id": l["id"] }))["state"],
        "revoked"
    );
    let link_again = a.refused("link.revoke", json!({ "id": "00".repeat(16) }));

    // block
    assert_eq!(
        a.ok("blocklist.add", json!({ "npub": nb }))["revoked"],
        false
    );
    assert_eq!(a.ok("blocklist.list", json!({})), json!([nb]));
    a.ok("blocklist.remove", json!({ "npub": nb }));
    assert_eq!(a.ok("blocklist.list", json!({})), json!([]));
    assert_eq!(
        a.refused("blocklist.add", json!({ "npub": na })),
        "own_npub"
    );
    let hex_npub = "ab".repeat(32);
    assert_eq!(
        a.code("blocklist.add", json!({ "npub": hex_npub })),
        "invalid_params"
    );

    // contacts, conversations
    assert_eq!(a.ok("contacts.list", json!({})), json!([]));
    assert_eq!(a.ok("requests.list", json!({})), json!([]));
    assert_eq!(
        a.code("contacts.rename", json!({ "npub": nb, "petname": "B" })),
        "not_found"
    );
    assert_eq!(
        a.code(
            "contacts.rename",
            json!({ "npub": nb, "petname": "a\u{1b}[2J" })
        ),
        "invalid_params"
    );
    assert_eq!(
        a.code("contacts.revocation", json!({ "npub": nb })),
        "not_found"
    );
    assert_eq!(a.code("enrollment.sas", json!({ "npub": nb })), "not_found");
    assert_eq!(
        a.code("send_message", json!({ "to": nb, "text": "x" })),
        "no_conversation"
    );
    assert_eq!(
        a.code(
            "send_message",
            json!({ "to": "ab".repeat(32), "text": "x" })
        ),
        "not_found"
    );
    assert_eq!(
        a.code("send_message", json!({ "to": "hello", "text": "x" })),
        "invalid_params"
    );
    assert_eq!(
        a.code("send_message", json!({ "to": nb, "text": "" })),
        "invalid_params"
    );
    assert_eq!(
        a.code("messages.list", json!({ "conv": nb })),
        "no_conversation"
    );

    // transport offers
    assert_eq!(a.ok("offers.policy", json!({}))["policy"], "ask");
    assert_eq!(
        a.ok("offers.policy", json!({ "policy": "never" }))["policy"],
        "never"
    );
    assert_eq!(a.ok("offers.policy", json!({}))["policy"], "never");
    assert_eq!(
        a.code("offers.policy", json!({ "policy": "maybe" })),
        "invalid_params"
    );
    assert_eq!(a.ok("offers.list", json!({})), json!([]));
    assert_eq!(
        a.refused("offers.accept", json!({ "npub": nb })),
        "no_such_offer"
    );

    // describe lists every node method and code
    let desc = a.ok("describe", json!({}));
    let names: Vec<&str> = desc["methods"]
        .as_array()
        .expect("methods")
        .iter()
        .filter_map(|m| m["name"].as_str())
        .collect();
    let want = [
        "invite.create",
        "invite.list",
        "invite.preview",
        "invite.accept",
        "invite.state",
        "enrollment.state",
        "enrollment.sas",
        "requests.list",
        "requests.accept",
        "requests.reject",
        "link.create",
        "link.list",
        "link.revoke",
        "blocklist.add",
        "blocklist.remove",
        "blocklist.list",
        "contacts.list",
        "contacts.rename",
        "contacts.revoke",
        "contacts.revocation",
        "send_message",
        "messages.list",
        "wait_events",
        "offers.policy",
        "offers.list",
        "offers.accept",
        "offers.refuse",
    ];
    for m in want {
        assert!(names.contains(&m), "describe lacks {m}");
    }
    for c in [
        "no_router",
        "refused",
        "not_found",
        "no_conversation",
        "ambiguous_conversation",
        "node_failed",
        "access_revoked",
        "engine",
    ] {
        assert!(
            desc["error_codes"]
                .as_array()
                .expect("codes")
                .contains(&json!(c)),
            "describe lacks {c}"
        );
    }
    assert_eq!(a.node()["step_errors"], 0);
    assert_eq!(a.stop().code(), Some(0));
    assert_eq!(b.stop().code(), Some(0));
    println!(
        "NU3 PASS {} node methods; own invitation refused ({own}); B's request {}; \
         unknown link refused ({link_again})",
        want.len(),
        acc["state"]
    );
}

/// NU4: the event log through `wait_events`.
#[test]
fn nu4_events() {
    let t = tempfile::tempdir().expect("tmp");
    let tmp = t.path();
    let d = ready(tmp, "e");
    let e = d.events(0);
    let run = e["run"].as_str().expect("run").to_owned();
    assert_eq!(run.len(), 16);
    assert_eq!(e["reset"], false);
    assert_eq!(e["gap"], false);
    assert_eq!(e["events"][0]["id"], 1);
    let next = e["next"].as_u64().expect("next");
    assert_eq!(
        Some(next),
        e["events"]
            .as_array()
            .and_then(|a| a.last())
            .and_then(|v| v["id"].as_u64())
    );

    // another run's cursor starts over; limit
    let e = d.ok(
        "wait_events",
        json!({ "since": 99, "run": "0000000000000000" }),
    );
    assert_eq!(e["reset"], true);
    assert_eq!(e["events"][0]["id"], 1);
    let e = d.ok("wait_events", json!({ "since": 0, "limit": 1 }));
    assert_eq!(e["events"].as_array().map(Vec::len), Some(1));
    assert_eq!(e["next"], 1);
    assert_eq!(
        d.code("wait_events", json!({ "since": -1 })),
        "invalid_params"
    );

    // nothing new: waits the whole timeout
    let t0 = Instant::now();
    let e = d.ok("wait_events", json!({ "since": next, "timeout_ms": 1500 }));
    let waited = t0.elapsed();
    assert_eq!(e["events"], json!([]));
    assert_eq!(e["next"], next);
    assert!(waited >= Duration::from_millis(1400), "{waited:?}");

    // a waiting call wakes when an event comes
    let dir = d.dir.clone();
    let waiter = std::thread::spawn(move || {
        let token = inim_ipc::read_token(&dir.join("ipc.token")).expect("token");
        let mut c =
            Client::connect(&dir.join("inimd.sock"), Duration::from_secs(90)).expect("connect");
        c.hello(&token, "nu4").expect("hello");
        let t0 = Instant::now();
        let v = c
            .call(
                "wait_events",
                &json!({ "since": next, "timeout_ms": 30_000 }),
            )
            .expect("wait");
        (v, t0.elapsed())
    });
    std::thread::sleep(Duration::from_secs(1));
    d.ok("lock", json!({}));
    let (v, took) = waiter.join().expect("waiter");
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert_eq!(v["events"][0]["type"], "node.stopped");
    assert_eq!(v["events"][0]["id"], next + 1);
    assert_eq!(d.stop().code(), Some(0));
    println!("NU4 PASS woke after {} ms", took.as_millis());
}

/// NU5: owner requests to the node keep the profile unlocked; following
/// events does not; the idle lock stops the node first. The lock timeout is
/// 15 s: longer than the node takes to open on a loaded runner (4.3 s in run
/// 50829196489, where a 3 s timeout locked the profile while the node was
/// still opening — amended by the owner on 2026-12-21).
#[test]
fn nu5_idle_lock() {
    let t = tempfile::tempdir().expect("tmp");
    let tmp = t.path();
    let d = Daemon::start(&tmp.join("i"), &attach_args(tmp));
    d.init_keyfile(&tmp.join("i.key"), Some(15));
    d.ok("generate_identity", json!({}));
    // a node request: it counts as activity and answers once the node opened
    let t_open = Instant::now();
    d.ok("contacts.list", json!({}));
    let opened = t_open.elapsed();
    assert_eq!(d.node()["state"], "running");
    for _ in 0..20 {
        std::thread::sleep(Duration::from_secs(1));
        d.ok("contacts.list", json!({}));
    }
    let last = Instant::now();
    assert_eq!(d.ok("info", json!({}))["state"], "unlocked");
    assert_eq!(d.node()["state"], "running");
    let since = d.events(0)["next"].as_u64().expect("next");
    let mut stopped = None;
    while last.elapsed() < Duration::from_secs(20) {
        let e = d.ok("wait_events", json!({ "since": since, "timeout_ms": 500 }));
        if let Some(ev) = e["events"].as_array().and_then(|a| a.first()) {
            stopped = Some(ev.clone());
            break;
        }
    }
    let locked_after = last.elapsed();
    let ev = stopped.expect("idle lock within 20 s of the last node request");
    assert_eq!(ev["type"], "node.stopped");
    assert_eq!(ev["reason"], "idle_lock");
    assert!(
        locked_after >= Duration::from_secs(14),
        "locked {locked_after:?} after the last node request: before the timeout"
    );
    assert_eq!(d.ok("info", json!({}))["state"], "locked");
    assert_eq!(d.node()["state"], "stopped");
    d.ok("unlock", json!({}));
    d.wait_node("running", 30);
    assert_eq!(d.stop().code(), Some(0));
    println!(
        "NU5 PASS node opened in {} ms; locked {} ms after the last node request",
        opened.as_millis(),
        locked_after.as_millis()
    );
}

/// NU6: core and node requests at once, reading and writing the same
/// database file: every one answered, none with a storage error.
#[test]
fn nu6_concurrent_calls() {
    let t = tempfile::tempdir().expect("tmp");
    let tmp = t.path();
    let d = ready(tmp, "c");
    let dir = d.dir.clone();
    let mut threads = Vec::new();
    for k in 0..6 {
        let dir = dir.clone();
        threads.push(std::thread::spawn(move || {
            let token = inim_ipc::read_token(&dir.join("ipc.token")).expect("token");
            let mut c =
                Client::connect(&dir.join("inimd.sock"), Duration::from_secs(90)).expect("connect");
            c.hello(&token, "nu6").expect("hello");
            let mut n = 0;
            for i in 0..40 {
                let (m, p) = match k {
                    0 => ("info", json!({})),
                    1 => ("list_audit_log", json!({ "limit": 5 })),
                    // a core write: a refused export is audited
                    2 => ("export_identity", json!({ "confirm": false })),
                    3 => ("contacts.list", json!({})),
                    4 => ("invite.list", json!({})),
                    // a node write
                    _ => (
                        "offers.policy",
                        json!({ "policy": if i % 2 == 0 { "never" } else { "ask" } }),
                    ),
                };
                match c.call(m, &p) {
                    Ok(_) => n += 1,
                    Err(ClientError::Rpc(r))
                        if m == "export_identity"
                            && r.app_code() == Some("confirmation_required") =>
                    {
                        n += 1
                    }
                    Err(e) => panic!("{m}: {e}"),
                }
            }
            n
        }));
    }
    let total: i32 = threads.into_iter().map(|t| t.join().expect("thread")).sum();
    assert_eq!(total, 240);
    assert_eq!(d.node()["step_errors"], 0);
    assert_eq!(d.stop().code(), Some(0));
    println!("NU6 PASS {total} calls");
}

/// NU8 (patch 5c): `invite.revoke` over the node's `revoke_invitation`
/// (WP4 patch D3).
#[test]
fn nu8_invite_revoke() {
    let t = tempfile::tempdir().expect("tmp");
    let tmp = t.path();
    let dir = tmp.join("r");
    let d = ready(tmp, "r");
    let i1 = d.ok("invite.create", json!({}));
    let i2 = d.ok("invite.create", json!({ "auto_accept": true }));
    let r = d.ok("invite.revoke", json!({ "id": i1["id"] }));
    assert_eq!(r["id"], i1["id"]);
    assert_eq!(r["state"], "revoked");
    assert_eq!(
        d.ok("invite.state", json!({ "id": i1["id"] }))["state"],
        "revoked"
    );
    let list = d.ok("invite.list", json!({}));
    let row = |l: &Value, id: &Value| {
        l.as_array()
            .expect("list")
            .iter()
            .find(|x| x["id"] == *id)
            .cloned()
            .expect("listed")
    };
    let r1 = row(&list, &i1["id"]);
    assert_eq!(r1["state"], "revoked");
    assert!(r1["revoked_at"].as_u64().is_some());
    let r2 = row(&list, &i2["id"]);
    assert_eq!(r2["state"], "outstanding", "the other invitation untouched");
    assert_eq!(r2["revoked_at"], Value::Null);
    assert_eq!(
        d.refused("invite.revoke", json!({ "id": i1["id"] })),
        "not_outstanding"
    );
    assert_eq!(
        d.refused("invite.revoke", json!({ "id": "00".repeat(16) })),
        "unknown_invitation"
    );
    assert_eq!(
        d.code("invite.revoke", json!({ "id": "xyz" })),
        "invalid_params"
    );
    assert_eq!(d.code("invite.revoke", json!({})), "invalid_params");
    let names: Vec<String> = d.ok("describe", json!({}))["methods"]
        .as_array()
        .expect("methods")
        .iter()
        .filter_map(|m| m["name"].as_str().map(str::to_owned))
        .collect();
    assert!(names.iter().any(|n| n == "invite.revoke"));
    assert_eq!(d.node()["step_errors"], 0);
    assert_eq!(d.stop().code(), Some(0));
    // after a restart (key file: unlocked at start) still revoked
    let d = Daemon::start(&dir, &attach_args(tmp));
    d.wait_node("running", 30);
    assert_eq!(
        d.ok("invite.state", json!({ "id": i1["id"] }))["state"],
        "revoked"
    );
    assert_eq!(
        row(&d.ok("invite.list", json!({})), &i1["id"])["state"],
        "revoked"
    );
    assert_eq!(d.stop().code(), Some(0));
    println!(
        "NU8 PASS revoked, listed revoked, refusals not_outstanding and unknown_invitation, revoked after a restart"
    );
}

const DAY_S: u64 = 86_400;

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_secs()
}

fn npub_of(d: &Daemon) -> String {
    d.node()["npub"].as_str().expect("npub").to_owned()
}

fn wait_for(what: &str, secs: u64, d: &Daemon, mut f: impl FnMut() -> bool) -> Duration {
    let from = Instant::now();
    while !f() {
        assert!(
            from.elapsed() < Duration::from_secs(secs),
            "not in {secs} s: {what}\n{}\n{}",
            d.node(),
            d.log()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    from.elapsed()
}

/// NU10 (WP3 patch 7): `search.*` and `box.*` without a network.
#[test]
fn nu10_search_and_box_methods() {
    let t = tempfile::tempdir().expect("tmp");
    let tmp = t.path();
    let a = ready(tmp, "a");
    let b = ready(tmp, "b");
    let c = ready(tmp, "c");
    let (na, nb, nc) = (npub_of(&a), npub_of(&b), npub_of(&c));

    // my own box: off until somebody says otherwise
    let off = json!({ "reading": "off", "read_at": null });
    assert_eq!(a.ok("box.reading", json!({})), off);
    assert_eq!(a.ok("box.screen", json!({ "shown": true })), off);
    assert_eq!(a.ok("box.npub_copied", json!({})), off);
    for m in ["daily", "hourly", "off", "daily"] {
        assert_eq!(a.ok("box.reading", json!({ "reading": m }))["reading"], m);
        assert_eq!(a.ok("box.reading", json!({}))["reading"], m);
    }
    assert_eq!(
        a.ok("box.screen", json!({ "shown": false }))["read_at"],
        json!(null)
    );
    for (m, p) in [
        ("box.reading", json!({ "reading": "weekly" })),
        ("box.reading", json!({ "mode": "daily" })),
        ("box.screen", json!({})),
        ("search.start", json!({})),
        ("search.start", json!({ "npub": "00".repeat(32) })),
        ("search.now", json!({ "id": "xyz" })),
    ] {
        assert_eq!(a.code(m, p.clone()), "invalid_params", "{m} {p}");
    }

    // looking for people
    assert_eq!(a.ok("search.list", json!({})), json!([]));
    for (p, reason) in [
        (json!({ "npub": na }), "own_npub"),
        (json!({ "npub": nb, "ttl_s": 0 }), "search_lifetime"),
        (
            json!({ "npub": nb, "ttl_s": 365 * DAY_S + 1 }),
            "search_lifetime",
        ),
        (
            json!({ "npub": nb, "name": "n".repeat(64), "note": "é".repeat(250) }),
            "text_too_long",
        ),
    ] {
        assert_eq!(a.refused("search.start", p.clone()), reason, "{p}");
    }
    let before = unix_now();
    let s1 = a.ok(
        "search.start",
        json!({ "npub": nb, "name": "Alice", "note": "from the lake" }),
    );
    assert_eq!((&s1["npub"], &s1["state"]), (&json!(nb), &json!("placing")));
    let (from, to) = (
        s1["created_at"].as_u64().expect("time"),
        s1["expires_at"].as_u64().expect("time"),
    );
    assert!((before..=unix_now()).contains(&from));
    assert_eq!(to - from, 30 * DAY_S, "30 days unless chosen otherwise");
    assert_eq!(a.ok("search.list", json!({})), json!([s1]));
    assert_eq!(
        a.ok("invite.list", json!({})),
        json!([]),
        "the invitation inside is no invitation to hand out"
    );
    assert_eq!(a.ok("search.now", json!({ "id": s1["id"] })), s1);
    // anew: the newer takes its place
    let s2 = a.ok("search.start", json!({ "npub": nb, "ttl_s": 365 * DAY_S }));
    assert_ne!(s1["id"], s2["id"]);
    let states = |d: &Daemon| -> BTreeMap<String, String> {
        d.ok("search.list", json!({}))
            .as_array()
            .expect("list")
            .iter()
            .map(|s| {
                let f = |k: &str| s[k].as_str().expect("text").to_owned();
                (f("id"), f("state"))
            })
            .collect()
    };
    let id = |s: &Value| s["id"].as_str().expect("id").to_owned();
    let want = |v: &[(&Value, &str)]| -> BTreeMap<String, String> {
        v.iter().map(|(s, st)| (id(s), (*st).to_owned())).collect()
    };
    assert_eq!(states(&a), want(&[(&s1, "withdrawn"), (&s2, "placing")]));
    for m in ["search.now", "search.withdraw"] {
        assert_eq!(a.refused(m, json!({ "id": s1["id"] })), "no_open_search");
        let nobody = json!({ "id": "00".repeat(16) });
        assert_eq!(a.refused(m, nobody), "no_open_search");
    }
    assert_eq!(
        a.ok("search.withdraw", json!({ "id": s2["id"] }))["state"],
        "withdrawn"
    );
    // a blocked npub is not looked for
    let s3 = a.ok("search.start", json!({ "npub": nc }));
    a.ok("blocklist.add", json!({ "npub": nc }));
    assert_eq!(states(&a)[&id(&s3)], "withdrawn");
    assert_eq!(a.refused("search.start", json!({ "npub": nc })), "blocked");
    let s4 = a.ok("search.start", json!({ "npub": nb }));
    let changed: BTreeSet<String> = a.events(0)["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|e| e["type"] == "search.changed" && e["state"] == "withdrawn")
        .map(|e| e["id"].to_string())
        .collect();
    assert_eq!(changed.len(), 3);

    let names: Vec<String> = a.ok("describe", json!({}))["methods"]
        .as_array()
        .expect("methods")
        .iter()
        .filter_map(|m| m["name"].as_str().map(str::to_owned))
        .collect();
    let new = [
        "search.start",
        "search.list",
        "search.now",
        "search.withdraw",
        "box.reading",
        "box.screen",
        "box.npub_copied",
    ];
    assert!(new.iter().all(|n| names.iter().any(|x| x == n)));
    assert_eq!(a.node()["step_errors"], 0);
    // it all stays over a restart; nothing is handed out while locked
    a.ok("lock", json!({}));
    for m in ["search.list", "box.npub_copied"] {
        assert_eq!(a.code(m, json!({})), "locked");
    }
    let dir = a.dir.clone();
    assert_eq!(a.stop().code(), Some(0));
    let a = Daemon::start(&dir, &attach_args(tmp));
    a.wait_node("running", 30);
    assert_eq!(states(&a)[&id(&s4)], "placing");
    assert_eq!(a.ok("box.reading", json!({}))["reading"], "daily");
    println!("NU10 PASS 7 methods, 4 searches");
}

/// Every record the floodfills hold of a box's slots, by (kind, day, slot):
/// the requests in it.
fn shelf_of(r: &FakeRouter, npub: &str) -> BTreeMap<(String, u32, usize), usize> {
    let npub = inim_core::identity::parse_npub(npub).expect("npub");
    let today = (unix_now() / DAY_S) as u32;
    let mut out = BTreeMap::new();
    let g = r.shared.lock().expect("lock");
    for (i, seed) in slot_seeds(&npub).iter().enumerate() {
        for day in today - 1..=today + 8 {
            let k = SlotDay::new(seed, day).expect("day");
            for kind in ["i2pd", "java"] {
                let Some(c) = g.shelf.get(&(kind.to_owned(), k.store_hash())) else {
                    continue;
                };
                assert_eq!(c[0].len(), inim_els::LEASESET_LEN);
                let rec = k.open(&c[0]).expect("opens with the slot's key");
                let rec = BoxRecord::decode(&rec.payload).expect("a record");
                out.insert((kind.to_owned(), day, i), rec.occupied().count());
            }
        }
    }
    assert_eq!(out.len(), g.shelf.len(), "nothing else is there");
    out
}

/// NU11 and NU12 (WP3 patch 7): from npub to the request, and back out of
/// the box, over two inimd and one network database behind their control
/// sockets (no I2CP: the enrollment itself is the stand's, NE8).
#[test]
fn nu11_nu12_request_through_the_box() {
    // four minutes on one UTC day: the days ahead are counted from it
    let left = DAY_S - unix_now() % DAY_S;
    if left < 240 {
        std::thread::sleep(Duration::from_secs(left + 1));
    }
    let t = tempfile::tempdir().expect("tmp");
    let tmp = t.path();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("runtime");
    let router = {
        let _g = rt.enter();
        FakeRouter::start(&tmp.join("none-ctl.sock"))
    };
    let alice = ready(tmp, "alice");
    let bob = ready(tmp, "bob");
    let (na, nb) = (npub_of(&alice), npub_of(&bob));

    // Bob asks; Alice's box is read by nobody
    let s = bob.ok(
        "search.start",
        json!({ "npub": na, "name": "Bob", "note": "we met at the lake" }),
    );
    let put = wait_for("the request in the box", 30, &bob, || {
        shelf_of(&router, &na)
            .iter()
            .any(|((k, ..), n)| k == "i2pd" && *n == 1)
    });
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(alice.ok("requests.list", json!({})), json!([]));
    // she switches it on: read at once
    alice.ok("box.reading", json!({ "reading": "daily" }));
    let found = wait_for("the request at its owner", 30, &alice, || {
        alice.ok("requests.list", json!({})) != json!([])
    });
    let q = alice.ok("requests.list", json!({}));
    assert_eq!(q.as_array().map(Vec::len), Some(1));
    let q = &q[0];
    assert_eq!((&q["id"], &q["npub"]), (&s["id"], &json!(nb)));
    assert_eq!((&q["by_npub"], &q["again"]), (&json!(true), &json!(false)));
    assert_eq!(q["name"], json!({ "text": "Bob", "untrusted": true }));
    assert_eq!(
        q["note"],
        json!({ "text": "we met at the lake", "untrusted": true })
    );
    assert_eq!(q["expires_at"], s["expires_at"]);
    let evs = alice.events(0);
    assert!(
        evs["events"]
            .as_array()
            .expect("events")
            .iter()
            .any(|e| e["type"] == "box.requests" && e["waiting"] == 1)
    );
    let read_at = alice.ok("box.reading", json!({}))["read_at"]
        .as_u64()
        .expect("read");
    assert!((unix_now() - 60..=unix_now()).contains(&read_at));
    // it is read back, and put for the days ahead
    let kept = wait_for("kept", 180, &bob, || {
        bob.ok("search.list", json!({}))[0]["state"] == "kept"
    });
    let shelf = shelf_of(&router, &na);
    let today = (unix_now() / DAY_S) as u32;
    let days: BTreeSet<u32> = shelf
        .iter()
        .filter(|((k, ..), n)| k == "i2pd" && **n == 1)
        .map(|((_, d, _), _)| *d)
        .collect();
    assert!((today..=today + 7).all(|d| days.contains(&d)), "{days:?}");
    assert!(shelf.keys().any(|(k, ..)| k == "java"), "{shelf:?}");
    for d in [&alice, &bob] {
        let n = d.node();
        assert_eq!(n["step_errors"], 0);
        assert!(n["transport"]["netdb_done"].as_u64() > Some(0));
        assert_eq!(n["transport"]["netdb_zeros"], json!(null), "{n}");
    }
    println!(
        "NU11 PASS put in {} ms, found {} ms after the box was switched on, kept for 8 days after {} s",
        put.as_millis(),
        found.as_millis(),
        kept.as_secs()
    );

    // NU12: withdrawn: the box is empty again, on every day
    let w = bob.ok("search.withdraw", json!({ "id": s["id"] }));
    assert_eq!(w["state"], "withdrawn");
    let gone = wait_for("the cells taken out", 240, &bob, || {
        shelf_of(&router, &na)
            .iter()
            .all(|((k, ..), n)| k == "java" || *n == 0)
    });
    // switched off: read no more
    alice.ok("box.reading", json!({ "reading": "off" }));
    std::thread::sleep(Duration::from_secs(1));
    let asked = router.ops().len();
    alice.ok("box.screen", json!({ "shown": true }));
    alice.ok("box.npub_copied", json!({}));
    std::thread::sleep(Duration::from_secs(3));
    let after = router.ops();
    let of_alice: Vec<[u8; 32]> = {
        let npub = inim_core::identity::parse_npub(&na).expect("npub");
        slot_seeds(&npub)
            .iter()
            .map(|s| SlotDay::new(s, today).expect("day").store_hash())
            .collect()
    };
    let whole_box = after[asked..]
        .iter()
        .filter(|o| of_alice.iter().all(|k| o.keys.contains(k)))
        .count();
    assert_eq!(whole_box, 0, "a box that is off was read");
    println!(
        "NU12 PASS wiped from every day {} s after it was withdrawn",
        gone.as_secs()
    );
}

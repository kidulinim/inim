//! The node inside inimd without a network (Phase 4 WP5b): rows NU1 … NU6
//! of docs/plans/p4-test-matrix.md (NU7: crates/inim-cli/tests/cli.rs);
//! patch 5c: NU8 (`invite.revoke`).
//! Each inimd is attached to socket paths where nothing listens: the node
//! and the transport run, the transport keeps reconnecting, and everything up
//! to the network can be checked.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use inim_ipc::{Client, ClientError, NoParams};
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

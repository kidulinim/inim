//! Agents at inimd as a process (Phase 6 patch P6.1, ADR-015): rows AG1 …
//! AG4, AG8, AG10, AG13, AG16 … AG19 and AG23 of
//! docs/plans/p6-test-matrix.md. As in node_rpc.rs, each inimd is attached to
//! socket paths where nothing listens: the node runs, there is no network.
//! What needs conversations is in src/agent_gate/tests.rs.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt, symlink};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use inim_ipc::METHODS;
use inim_ipc::agents::{CAPABILITIES, Form, Need, need};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_inimd");
/// Another user of the machine: `nobody`.
const NOBODY: u32 = 65534;

type Answer = Result<Value, Value>;

/// Prints a line and, when `INIM_P3_REPORT` names a file, appends it there
/// (CI keeps it as evidence: check C8 of `crates/ci/core-evidence.sh`).
fn report(line: &str) {
    println!("{line}");
    if let Some(path) = std::env::var_os("INIM_P3_REPORT") {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .expect("report file");
        writeln!(f, "{line}").expect("write the report");
    }
}

// ---- a connection --------------------------------------------------------------

/// One connection, line by line.
struct Conn {
    r: BufReader<UnixStream>,
    n: u64,
}

impl Conn {
    fn open(path: &Path) -> Conn {
        let s = UnixStream::connect(path).expect("connect");
        s.set_read_timeout(Some(Duration::from_secs(90)))
            .expect("timeout");
        Conn {
            r: BufReader::new(s),
            n: 0,
        }
    }

    fn send(&mut self, method: &str, params: &Value) {
        self.n += 1;
        let q = json!({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params});
        // a connection that has ended is noticed when it is read
        let _ = self.r.get_mut().write_all(format!("{q}\n").as_bytes());
    }

    /// The next answer; `None` when the connection has ended.
    fn line(&mut self) -> Option<Value> {
        let mut s = String::new();
        match self.r.read_line(&mut s) {
            Ok(0) => None,
            Ok(_) => Some(serde_json::from_str(&s).expect("json")),
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => None,
            Err(e) => panic!("no answer: {e}"),
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Answer {
        self.send(method, &params);
        let v = self
            .line()
            .unwrap_or_else(|| panic!("{method}: the connection has ended"));
        assert_eq!(v["id"], self.n);
        if v["error"].is_null() {
            Ok(v["result"].clone())
        } else {
            Err(v["error"].clone())
        }
    }

    fn ok(&mut self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    fn hello(&mut self, token: &str) -> Answer {
        self.call("hello", json!({"token": token}))
    }

    /// Whether the connection ends within `within`, with nothing more on it.
    fn ends(&mut self, within: Duration) -> bool {
        self.r
            .get_ref()
            .set_read_timeout(Some(within))
            .expect("timeout");
        let mut s = String::new();
        match self.r.read_line(&mut s) {
            Ok(n) => {
                assert_eq!(n, 0, "one more answer: {s}");
                true
            }
            Err(e) => e.kind() == std::io::ErrorKind::ConnectionReset,
        }
    }
}

fn code(r: &Answer) -> &str {
    r.as_ref().expect_err("an error")["data"]["code"]
        .as_str()
        .expect("code")
}

/// Code and `needs` or `reason`.
fn why(r: &Answer) -> (&str, &str) {
    let d = &r.as_ref().expect_err("an error")["data"];
    let w = d["needs"].as_str().or(d["reason"].as_str());
    (d["code"].as_str().expect("code"), w.unwrap_or("-"))
}

// ---- a daemon ------------------------------------------------------------------

struct Daemon {
    child: Child,
    dir: PathBuf,
    log: PathBuf,
}

impl Daemon {
    /// inimd on the profile `dir`, with an identity; its node runs.
    fn start(tmp: &Path, extra: &[&str]) -> Daemon {
        Daemon::start_with(tmp, extra, None)
    }

    fn start_with(tmp: &Path, extra: &[&str], lock_timeout_s: Option<u64>) -> Daemon {
        let d = Daemon::spawn(Command::new(BIN), tmp, extra);
        let mut o = d.owner();
        o.ok(
            "initialize",
            json!({
                "mode": "keyfile", "keyfile": tmp.join("p.key"), "lock_timeout_s": lock_timeout_s,
            }),
        );
        o.ok("generate_identity", json!({}));
        d.wait_node();
        d
    }

    fn spawn(mut inimd: Command, tmp: &Path, extra: &[&str]) -> Daemon {
        let (dir, log) = (tmp.join("p"), tmp.join("p.log"));
        let f = std::fs::File::create(&log).expect("log");
        let child = inimd
            .arg("--profile")
            .arg(&dir)
            .arg("--router-i2cp")
            .arg(tmp.join("none-i2cp.sock"))
            .arg("--router-control")
            .arg(tmp.join("none-ctl.sock"))
            .args(extra)
            .env("INIM_LOG", "debug")
            .stdin(Stdio::null())
            .stdout(f.try_clone().expect("dup"))
            .stderr(f)
            .spawn()
            .expect("spawn inimd");
        let d = Daemon { child, dir, log };
        let deadline = Instant::now() + Duration::from_secs(120);
        while !d.log().contains("inimd ready") {
            assert!(Instant::now() < deadline, "inimd not ready:\n{}", d.log());
            std::thread::sleep(Duration::from_millis(50));
        }
        d
    }

    fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    fn sock(&self) -> PathBuf {
        self.dir.join("inimd.sock")
    }

    fn owner_token(&self) -> String {
        let t = inim_ipc::read_token(&self.dir.join("ipc.token")).expect("token");
        t.as_str().to_owned()
    }

    fn owner(&self) -> Conn {
        let mut c = Conn::open(&self.sock());
        c.hello(&self.owner_token()).expect("hello");
        c
    }

    fn wait_node(&self) {
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut o = self.owner();
        while o.ok("info", json!({}))["node"]["state"] != "running" {
            assert!(Instant::now() < deadline, "no node:\n{}", self.log());
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// A token with `capabilities` (`read` and `send` for all).
    fn token(&self, name: &str, capabilities: &[&str]) -> (String, String) {
        self.token_for(name, capabilities, json!(null))
    }

    fn token_for(&self, name: &str, capabilities: &[&str], ttl_s: Value) -> (String, String) {
        let give: Vec<Value> = capabilities.iter().map(|c| give(c)).collect();
        let a = self.owner().ok(
            "agents.create",
            json!({"name": name, "capabilities": give, "ttl_s": ttl_s}),
        );
        let s = |k: &str| a[k].as_str().expect("string").to_owned();
        (s("id"), s("token"))
    }

    /// An agent at the owner's socket.
    fn agent(&self, token: &str) -> Conn {
        let mut c = Conn::open(&self.sock());
        c.hello(token).expect("hello");
        c
    }

    fn stop(mut self) {
        self.owner().ok("shutdown", json!({}));
        let deadline = Instant::now() + Duration::from_secs(40);
        while self.child.try_wait().expect("wait").is_none() {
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

/// The right as `agents.create` takes it, for all conversations if it is for
/// any. `?` before the name: one that asks, as the export always is, and as
/// transit is beside `read`.
fn give(capability: &str) -> Value {
    let name = capability.trim_start_matches('?');
    let mut c = json!({"capability": name});
    if ["read", "send"].contains(&name) {
        c["conv"] = json!("all");
    }
    if name != capability || ["identity.export", "transit.configure"].contains(&name) {
        c["ask"] = json!(true);
    }
    c
}

fn every() -> Vec<&'static str> {
    CAPABILITIES.iter().map(|c| c.as_str()).collect()
}

fn keys(v: &Value) -> Vec<&str> {
    v.as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect()
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs()
}

fn stranger() -> String {
    let k = inim_wire::contact::npub_of(&[9; 32]).expect("npub");
    inim_core::identity::npub_bech32(&k).expect("npub")
}

const S: Duration = Duration::from_secs(1);

// ---- a call without an id -----------------------------------------------------

/// SF1: whoever forgets the `id` of a call hears nothing; the log says why. It
/// has the method and whose call it was, nothing else of the line, and at the
/// agents' socket it says so once a minute, however many they are.
#[test]
fn sf1_no_id_in_the_log() {
    let t = tempfile::tempdir().expect("tmp");
    let sock = private_dir(t.path(), "agents").join("s");
    let d = Daemon::start(t.path(), &["--agent-socket", sock.to_str().expect("utf-8")]);
    let (id, token) = d.token("a", &["send"]);
    let said = || -> Vec<String> {
        let l = d.log();
        let l = l.lines().filter(|l| l.contains("a call without an id"));
        l.map(str::to_owned).collect()
    };
    let lines = |c: &mut UnixStream, lines: &[String]| {
        let all: String = lines.iter().map(|l| format!("{l}\n")).collect();
        c.write_all(all.as_bytes()).expect("write");
    };
    let hello = json!({"jsonrpc": "2.0", "method": "hello", "params": {"token": token}});
    let text = json!({"to": stranger(), "text": "not for the log"});
    let send = json!({"jsonrpc": "2.0", "method": "send_message", "params": text});
    let none = json!({"jsonrpc": "2.0", "method": "a line\nnot for the log"});

    // at the owner's socket each of them
    let mut c = d.agent(&token);
    lines(c.r.get_mut(), &[send.to_string(), none.to_string()]);
    c.ok("info", json!({}));
    let l = said();
    assert_eq!(l.len(), 2, "{l:?}");
    assert!(l[0].contains("method=\"send_message\""), "{}", l[0]);
    assert!(l[1].contains("method=\"?\""), "{}", l[1]);
    for l in &l {
        assert!(l.contains(" WARN ") && l.contains(&id), "{l}");
    }
    // at the agents': the first word of whoever forgets it there is `hello`
    for _ in 0..5 {
        let mut c = Conn::open(&sock);
        lines(c.r.get_mut(), &vec![hello.to_string(); 100]);
        c.hello(&token).expect("hello, as it has to be");
        lines(c.r.get_mut(), &vec![send.to_string(); 100]);
        c.ok("info", json!({}));
    }
    let l = said();
    assert_eq!(l.len(), 3, "{l:?}");
    assert!(l[2].contains("method=\"hello\""), "{}", l[2]);
    let log = d.log();
    assert!(!log.contains("not for the log") && !log.contains(&token));
    d.stop();
}

// ---- tokens ----------------------------------------------------------------------

/// AG1 (AC-P6-D05): a token is shown once, ends, and is made whole or not at
/// all.
#[test]
fn ag1_tokens() {
    let t = tempfile::tempdir().expect("tmp");
    let d = Daemon::start(t.path(), &[]);
    let mut o = d.owner();
    let a = o.ok("agents.create", json!({"name": " helper "}));
    let token = a["token"].as_str().expect("token").to_owned();
    assert!(inim_core::agents::is_token(&token), "{token}");
    assert_eq!(
        (&a["name"], &a["rights"], &a["sends_per_min"]),
        (&json!("helper"), &json!([]), &json!(20))
    );
    let ends = a["expires_at"].as_u64().expect("end");
    assert!((now() + 90 * 86_400).abs_diff(ends) <= 2);
    d.agent(&token).ok("info", json!({}));

    // the secret is in no other answer and not in the log
    let secret = token.rsplit('.').next().expect("secret").to_owned();
    for m in ["agents.list", "info", "describe", "list_audit_log"] {
        let v = o.ok(m, json!({}));
        assert!(!v.to_string().contains(&secret), "the secret in {m}");
    }
    assert!(d.log().contains("DEBUG"), "the log is at debug");
    assert!(!d.log().contains(&secret), "the secret in the log");

    // its end
    let id = a["id"].clone();
    for ttl in [0, 366 * 86_400 + 1] {
        for (m, p) in [
            ("agents.create", json!({"name": "x", "ttl_s": ttl})),
            ("agents.renew", json!({"id": id, "ttl_s": ttl})),
        ] {
            assert_eq!(code(&o.call(m, p)), "invalid_params", "{m} {ttl}");
        }
    }
    let r = o.ok("agents.renew", json!({"id": id, "ttl_s": 366 * 86_400}));
    assert!((now() + 366 * 86_400).abs_diff(r["expires_at"].as_u64().expect("end")) <= 2);
    let (short, its) = d.token_for("short", &[], json!(1));
    std::thread::sleep(2 * S);
    assert_eq!(code(&Conn::open(&d.sock()).hello(&its)), "unauthorized");
    o.ok("agents.renew", json!({"id": short, "ttl_s": 600}));
    d.agent(&its);
    o.ok("agents.revoke", json!({"id": short}));
    let r = o.call("agents.renew", json!({"id": short}));
    assert_eq!(why(&r), ("refused", "agent_revoked"));

    // its name
    for bad in ["", "  ", "a\nb", &"x".repeat(65)] {
        let r = o.call("agents.create", json!({"name": bad}));
        assert_eq!(code(&r), "invalid_params", "{bad:?}");
    }
    let r = o.call("agents.create", json!({"name": "helper"}));
    assert_eq!(why(&r), ("refused", "agent_name_taken"));

    // all of it or nothing
    let before = o.ok("agents.list", json!({}));
    let read = json!({"capability": "read", "conv": "all"});
    for (bad, want) in [
        (json!({"capability": "fly"}), "invalid_params"),
        (json!({"capability": "read"}), "invalid_params"),
        (
            json!({"capability": "read", "conv": "bob"}),
            "invalid_params",
        ),
        (
            json!({"capability": "invite.create", "conv": "all"}),
            "invalid_params",
        ),
        (
            json!({"capability": "read", "conv": stranger()}),
            "no_conversation",
        ),
        (
            json!({"capability": "send", "conv": "ab".repeat(16)}),
            "not_found",
        ),
        (json!({"capability": "admin", "ttl_s": 0}), "invalid_params"),
        (json!({"capability": "group.manage"}), "invalid_params"),
        (
            json!({"capability": "transit.configure", "ask": false}),
            "refused",
        ),
        (json!({"capability": "identity.export"}), "invalid_params"),
    ] {
        let p = json!({"name": "half", "capabilities": [read, bad]});
        assert_eq!(code(&o.call("agents.create", p)), want, "{bad}");
    }
    for limit in [0, 601] {
        let p = json!({"name": "half", "sends_per_min": limit});
        assert_eq!(code(&o.call("agents.create", p)), "invalid_params");
    }
    assert_eq!(o.ok("agents.list", json!({})), before, "nothing was made");

    for k in 1..64 {
        o.ok("agents.create", json!({"name": format!("agent {k}")}));
    }
    let r = o.call("agents.create", json!({"name": "one more"}));
    assert_eq!(why(&r), ("refused", "agents_full"));
    d.stop();
}

/// AG2: whoever has no good token hears one and the same thing.
#[test]
fn ag2_hello() {
    let t = tempfile::tempdir().expect("tmp");
    let d = Daemon::start(t.path(), &[]);
    let (id, token) = d.token("helper", &["search"]);
    let h = Conn::open(&d.sock()).hello(&token).expect("hello");
    assert_eq!(
        keys(&h),
        ["agent", "api_version", "daemon_version", "state"]
    );
    assert_eq!(
        keys(&h["agent"]),
        ["expires_at", "id", "name", "rights", "sends_per_min"]
    );
    assert_eq!(
        (&h["agent"]["id"], &h["state"]),
        (&json!(id), &json!("unlocked"))
    );
    assert_eq!(h["agent"]["rights"][0]["capability"], "search");

    let (_, ended) = d.token_for("ended", &[], json!(1));
    let (gone, revoked) = d.token("revoked", &[]);
    d.owner().ok("agents.revoke", json!({"id": gone}));
    std::thread::sleep(2 * S);
    let (head, secret) = token.rsplit_once('.').expect("secret");
    let mut answers = Vec::new();
    for bad in [
        format!("{head}.{}", "0".repeat(64)),
        format!("inim-agent-v1.{}.{secret}", "0".repeat(16)),
        ended,
        revoked,
        token[..token.len() - 1].to_owned(),
        token.to_uppercase(),
        String::new(),
        "0".repeat(64),
    ] {
        let mut c = Conn::open(&d.sock());
        answers.push(c.hello(&bad).expect_err("not a good one"));
        assert!(c.ends(5 * S), "the connection stays");
    }
    // no hello at all
    let mut c = Conn::open(&d.sock());
    answers.push(c.call("info", json!({})).expect_err("no hello"));
    assert!(c.ends(5 * S), "the connection stays");
    assert_eq!(answers[0]["data"]["code"], "unauthorized");
    assert!(answers.iter().all(|a| *a == answers[0]), "{answers:?}");

    // the owner's as it was
    let h = Conn::open(&d.sock())
        .hello(&d.owner_token())
        .expect("hello");
    assert_eq!(
        keys(&h),
        ["api_version", "daemon_version", "pid", "profile", "state"]
    );
    d.stop();
}

/// AG3: a locked profile knows no agent, and does not say so.
#[test]
fn ag3_locked_profile() {
    let t = tempfile::tempdir().expect("tmp");
    let d = Daemon::start(t.path(), &[]);
    let (_, token) = d.token("every", &every());
    let (gone, revoked) = d.token("revoked", &[]);
    let (_, short) = d.token_for("short", &["search"], json!(4));
    let mut o = d.owner();
    o.ok("agents.revoke", json!({"id": gone}));
    let mut open = d.agent(&token);
    let mut ending = d.agent(&short);
    let mut waiting = d.agent(&token);
    let last = waiting.ok("wait_events", json!({}))["next"].clone();
    waiting.send("wait_events", &json!({"since": last, "timeout_ms": 60_000}));
    std::thread::sleep(S / 2);

    o.ok("lock", json!({}));
    let locked = Instant::now();
    // It hears that the node stopped, or that the profile is locked.
    let v = waiting.line().expect("an answer");
    assert!(locked.elapsed() < 2 * S, "{:?}", locked.elapsed());
    let events = v["result"]["events"].as_array();
    assert!(
        v["error"]["data"]["code"] == "locked"
            || events.is_some_and(|e| e.iter().all(|e| e["type"] == "node.stopped")),
        "{v}"
    );

    let good = token.clone();
    let wrong = format!(
        "{}.{}",
        token.rsplit_once('.').expect("secret").0,
        "0".repeat(64)
    );
    let mut answers = Vec::new();
    for t in [good, wrong, revoked] {
        let mut c = Conn::open(&d.sock());
        answers.push(c.hello(&t).expect_err("locked"));
        assert!(c.ends(5 * S), "the connection stays");
    }
    assert_eq!(
        (
            &answers[0]["data"]["code"],
            &answers[0]["data"]["retry_after_s"]
        ),
        (&json!("locked"), &json!(5))
    );
    assert!(answers.iter().all(|a| *a == answers[0]), "{answers:?}");
    let mut c = Conn::open(&d.sock());
    assert_eq!(code(&c.hello("inim-agent-v1.short")), "unauthorized");

    // a connection from before
    for m in METHODS {
        let r = open.call(m.name, json!({}));
        match (m.name, need(m.name)) {
            ("describe", _) => assert!(r.is_ok()),
            ("hello", _) => assert_eq!(code(&r), "invalid_request"),
            (_, Need::Owner) => assert_eq!(why(&r), ("permission_denied", "owner"), "{}", m.name),
            _ => assert_eq!(code(&r), "locked", "{}", m.name),
        }
    }
    assert_eq!(o.ok("info", json!({}))["state"], "locked");
    std::thread::sleep((4 * S).saturating_sub(locked.elapsed()));
    o.ok("unlock", json!({}));
    open.ok("contacts.list", json!({}));
    let r = open.call("unlock", json!({}));
    assert_eq!(why(&r), ("permission_denied", "owner"));
    // one that ended meanwhile
    assert_eq!(code(&ending.call("search.list", json!({}))), "unauthorized");
    assert!(ending.ends(5 * S));
    d.stop();
}

/// AG4: what no right opens is closed.
#[test]
fn ag4_closed_by_default() {
    let t = tempfile::tempdir().expect("tmp");
    let d = Daemon::start(t.path(), &[]);
    let mut o = d.owner();
    let lists = |o: &mut Conn| {
        [
            "invite.list",
            "link.list",
            "search.list",
            "contacts.list",
            "blocklist.list",
            "box.reading",
            "offers.policy",
        ]
        .map(|m| o.ok(m, json!({})))
    };
    o.ok("invite.create", json!({}));
    o.ok("search.start", json!({"npub": stranger()}));
    let tokens: Vec<(Vec<&str>, String)> = every()
        .into_iter()
        .map(|c| (vec![c], d.token(c, &[c]).1))
        .chain([
            (vec![], d.token("none", &[]).1),
            (every(), d.token("all", &every()).1),
        ])
        // a right that asks opens the same methods
        .chain(
            CAPABILITIES
                .iter()
                .filter(|c| c.form() == Form::Either)
                .map(|c| {
                    let asks = format!("?{}", c.as_str());
                    (vec![c.as_str()], d.token(&asks, &[&asks]).1)
                }),
        )
        .collect();
    let before = (lists(&mut o), o.ok("agents.list", json!({})));
    let mut calls = 0;
    for (has, token) in &tokens {
        let mut a = d.agent(token);
        for m in METHODS {
            // Not well-formed: whoever gets past the gate does nothing.
            let r = a.call(m.name, json!({"bogus": 1}));
            calls += 1;
            let what = format!("{} with {has:?}", m.name);
            match need(m.name) {
                _ if m.name == "hello" => assert_eq!(code(&r), "invalid_request"),
                Need::Any => assert_eq!(code(&r), "invalid_params", "{what}"),
                Need::Owner => assert_eq!(why(&r), ("permission_denied", "owner"), "{what}"),
                Need::Of(c) if c.iter().any(|c| has.contains(&c.as_str())) => {
                    assert_eq!(code(&r), "invalid_params", "{what}");
                }
                Need::Of(c) => {
                    assert_eq!(why(&r), ("permission_denied", c[0].as_str()), "{what}");
                }
            }
        }
        assert_eq!(
            code(&a.call("a.method.of.tomorrow", json!({}))),
            "method_not_found"
        );
    }
    report(&format!(
        "AG4 {} methods, {} tokens: {calls} calls as the table says",
        METHODS.len(),
        tokens.len()
    ));

    // without any right
    let mut a = d.agent(&tokens[every().len()].1);
    for m in ["describe", "info", "wait_events"] {
        a.ok(m, json!({}));
    }
    // `describe` tells everybody the same, with what each method needs
    let table = a.ok("describe", json!({}));
    assert_eq!(table, o.ok("describe", json!({})));
    for m in table["methods"].as_array().expect("methods") {
        let name = m["name"].as_str().expect("name");
        assert_eq!(m["x-capabilities"], json!(need(name).names()), "{name}");
    }
    // nothing has changed but the audit log
    let mut after = (lists(&mut o), o.ok("agents.list", json!({})));
    let of = |v: &mut Value| {
        for a in v["agents"].as_array_mut().expect("list") {
            a["connections"] = json!(0);
        }
    };
    let mut before = before;
    of(&mut before.1);
    of(&mut after.1);
    assert_eq!(after, before);
    let log = o.ok("list_audit_log", json!({"limit": 1000}));
    let refused = |r: &&Value| {
        r["outcome"] == "refused" && r["actor"].as_str().is_some_and(|a| a.starts_with("agent:"))
    };
    let rows = inim_ipc::list_of(&log).iter().filter(refused).count();
    assert!(rows > 200, "{rows} refusals in the audit log");
    d.stop();
}

// ---- rights ------------------------------------------------------------------------

/// AG8: a right holds from the moment it is given to the moment it ends or is
/// taken, whatever the agent is doing.
#[test]
fn ag8_rights_end_at_once() {
    let t = tempfile::tempdir().expect("tmp");
    let d = Daemon::start(t.path(), &[]);
    let mut o = d.owner();
    let (id, token) = d.token("one", &[]);
    let mut a = d.agent(&token);
    let mut can = |m: &str| match a.call(m, json!({})) {
        Ok(_) => true,
        Err(e) => {
            assert_eq!(e["data"]["code"], "permission_denied", "{m}: {e}");
            false
        }
    };
    let mut grant = |c: &str, ttl: Value| {
        let r = o.ok(
            "agents.grant",
            json!({"id": id, "capability": c, "ttl_s": ttl}),
        );
        assert_eq!(
            (&r["capability"], &r["state"]),
            (&json!(c), &json!("active"))
        );
        r["id"].clone()
    };
    assert!(!can("invite.list") && !can("search.list"));
    let invites = grant("invite.create", json!(null));
    assert!(can("invite.list") && !can("search.list"));
    grant("search", json!(null));
    let five = Instant::now();
    grant("admin", json!(5));
    assert!(can("invite.list") && can("search.list") && can("link.list"));
    let r = d
        .owner()
        .ok("agents.revoke", json!({"id": id, "right": invites}));
    assert_eq!((&r["state"], &r["right"]), (&json!("revoked"), &invites));
    assert!(!can("invite.list") && can("search.list") && can("link.list"));
    std::thread::sleep((6 * S).saturating_sub(five.elapsed()));
    assert!(can("search.list") && !can("link.list"), "it has ended");

    // a token that ends
    let (_, short) = d.token_for("short", &["search"], json!(5));
    let mut b = d.agent(&short);
    b.ok("search.list", json!({}));
    let end = b.ok("wait_events", json!({"last": 0}))["next"].clone();
    let mut waiting = d.agent(&short);
    waiting.send("wait_events", &json!({"since": end, "timeout_ms": 60_000}));
    let t0 = Instant::now();
    assert_eq!(
        waiting.line().expect("answer")["error"]["data"]["code"],
        "unauthorized"
    );
    assert!(t0.elapsed() < 7 * S, "it waits beyond the end of its token");
    assert!(waiting.ends(2 * S));
    std::thread::sleep((6 * S).saturating_sub(t0.elapsed()));
    assert_eq!(code(&b.call("search.list", json!({}))), "unauthorized");
    assert!(b.ends(2 * S));

    // a token that is taken: its connections end, nobody else's
    let (_, other) = d.token("other", &[]);
    let wait = json!({"since": end, "timeout_ms": 8_000});
    let mut others = d.agent(&other);
    others.send("wait_events", &wait);
    let (mut idle, mut waiting, mut deaf) = (d.agent(&token), d.agent(&token), d.agent(&token));
    waiting.send("wait_events", &json!({"since": end, "timeout_ms": 60_000}));
    // one that asks and never reads
    for _ in 0..90 {
        deaf.send("describe", &json!({}));
    }
    std::thread::sleep(S);
    let mut o = d.owner();
    let t0 = Instant::now();
    let r = o.ok("agents.revoke", json!({"id": id}));
    assert_eq!(r["connections_closed"], 4, "{r}");
    assert!(idle.ends(2 * S), "the idle one stays");
    if let Some(v) = waiting.line() {
        assert_eq!(v["error"]["data"]["code"], "unauthorized", "{v}");
        assert!(waiting.ends(2 * S), "the waiting one stays");
    }
    assert!(t0.elapsed() < 2 * S, "{:?}", t0.elapsed());
    let open = |o: &mut Conn| {
        let l = o.ok("agents.list", json!({}));
        let mut l = inim_ipc::list_of(&l).iter();
        let a = l.find(|a| a["id"] == id.as_str());
        a.expect("the agent")["connections"].clone()
    };
    while open(&mut o) != 0 {
        assert!(t0.elapsed() < 5 * S, "one that does not read stays");
        std::thread::sleep(S / 20);
    }
    assert_eq!(code(&Conn::open(&d.sock()).hello(&token)), "unauthorized");
    let v = others.line().expect("waits its time out");
    assert_eq!(v["result"]["events"], json!([]), "{v}");
    others.ok("info", json!({}));
    d.stop();
}

/// AG10: what an agent is told of the profile.
#[test]
fn ag10_info() {
    let t = tempfile::tempdir().expect("tmp");
    let sock = private_dir(t.path(), "agents").join("s");
    let d = Daemon::start(t.path(), &["--agent-socket", sock.to_str().expect("utf-8")]);
    let (id, token) = d.token("helper", &["admin"]);
    let (other, _) = d.token("somebody else", &["search"]);
    let mut o = d.owner();
    let before = o.ok("info", json!({}));
    let v = d.agent(&token).ok("info", json!({}));
    assert_eq!(
        keys(&v),
        [
            "agent",
            "api_version",
            "daemon_version",
            "node",
            "npub",
            "state"
        ]
    );
    assert_eq!(
        (&v["node"], &v["state"]),
        (&json!("running"), &json!("unlocked"))
    );
    assert_eq!(v["npub"], before["identity"]["npub"]);
    assert_eq!(v["agent"]["id"], id.as_str());
    let text = v.to_string();
    let profile = before["profile"]["id"].as_str().expect("id");
    let path = t.path().to_str().expect("utf-8");
    for not in [
        path,
        profile,
        "sock",
        other.as_str(),
        "somebody else",
        "counters",
    ] {
        assert!(!text.contains(not), "{not} in {text}");
    }

    let kept = d.agent(&token);
    // (the connection of before counts until the daemon has seen it end)
    let t0 = Instant::now();
    let v = loop {
        let v = o.ok("info", json!({}));
        if v["agents"]["connections"] == 1 || t0.elapsed() > 5 * S {
            break v;
        }
        std::thread::sleep(S / 20);
    };
    for section in [
        "app",
        "profile",
        "state",
        "unlock",
        "identity",
        "storage",
        "transport",
        "transit",
        "node",
        "groups",
    ] {
        assert!(!v[section].is_null(), "{section} of the owner's info");
    }
    let a = &v["agents"];
    assert_eq!(
        (&a["socket"], &a["group"], &a["tokens"], &a["connections"]),
        (&json!(sock), &json!(null), &json!(2), &json!(1)),
        "{a}"
    );
    drop(kept);
    d.stop();
}

/// AG13 at the daemon: a hundred calls at once, ten a second after that.
#[test]
fn ag13_calls() {
    let t = tempfile::tempdir().expect("tmp");
    let d = Daemon::start(t.path(), &[]);
    let (_, token) = d.token("one", &[]);
    let (_, other) = d.token("two", &[]);
    let mut a = d.agent(&token);
    let burst = |a: &mut Conn| -> Vec<Value> {
        for _ in 0..150 {
            a.send("wait_events", &json!({}));
        }
        (0..150).map(|_| a.line().expect("answer")).collect()
    };
    let passed = |v: &[Value]| v.iter().filter(|v| v["error"].is_null()).count();
    let t0 = Instant::now();
    let answers = burst(&mut a);
    let ten_a_second = |since: Instant| (10.0 * since.elapsed().as_secs_f64()) as usize + 1;
    let (n, most) = (passed(&answers), 100 + ten_a_second(t0));
    assert!((100..=most).contains(&n), "{n} of 150, at most {most}");
    assert_eq!(passed(&answers[..100]), 100);
    let limited = answers.iter().find(|v| !v["error"].is_null()).expect("one");
    let e = &limited["error"]["data"];
    assert_eq!(e["code"], "rate_limited");
    let wait = Duration::from_secs(e["retry_after_s"].as_u64().expect("when"));
    d.agent(&other).ok("info", json!({}));
    for _ in 0..150 {
        d.owner().ok("wait_events", json!({}));
    }
    // locking the profile gives nothing back
    burst(&mut a);
    let t0 = Instant::now();
    let mut o = d.owner();
    o.ok("lock", json!({}));
    o.ok("unlock", json!({}));
    let (n, most) = (passed(&burst(&mut a)), ten_a_second(t0));
    assert!(n <= most, "{n} right after the lock, at most {most}");
    std::thread::sleep(wait);
    a.ok("info", json!({}));
    d.stop();
}

/// AG16: agents do not keep a person's profile open.
#[test]
fn ag16_idle_lock() {
    let t = tempfile::tempdir().expect("tmp");
    let d = Daemon::start_with(t.path(), &[], Some(5));
    let (_, token) = d.token("busy", &["contacts.manage"]);
    let (_, other) = d.token("waiting", &[]);
    let t0 = Instant::now();
    let (mut a, mut b) = (d.agent(&token), d.agent(&other));
    let end = b.ok("wait_events", json!({"last": 0}))["next"].clone();
    b.send("wait_events", &json!({"since": end, "timeout_ms": 60_000}));
    while a.call("contacts.list", json!({})).is_ok() {
        assert!(t0.elapsed() < 20 * S, "an agent keeps the profile open");
        std::thread::sleep(S / 5);
    }
    let took = t0.elapsed();
    assert!((4 * S..15 * S).contains(&took), "{took:?}");
    report(&format!(
        "AG16 locked {took:?} after the owner's last call, two agents busy"
    ));
    assert_eq!(d.owner().ok("info", json!({}))["state"], "locked");
    d.stop();
}

// ---- the agent socket ---------------------------------------------------------------

/// A directory of ours nobody else writes to; others may pass.
fn private_dir(tmp: &Path, name: &str) -> PathBuf {
    let tmp = std::fs::canonicalize(tmp).expect("real path");
    // whatever the umask has made of it
    mode(&tmp, 0o711);
    let d = tmp.join(name);
    std::fs::create_dir(&d).expect("dir");
    mode(&d, 0o711);
    d
}

fn mode(p: &Path, m: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).expect("chmod");
}

fn me() -> u32 {
    rustix::process::geteuid().as_raw()
}

/// A command as another user and group: root may, and so may whoever has
/// `sudo` without a password (the CI runner).
fn as_other(uid: u32, gid: u32) -> Option<Command> {
    let mut c = if me() == 0 {
        Command::new("setpriv")
    } else {
        let sudo = Command::new("sudo").args(["-n", "true"]).output().ok()?;
        if !sudo.status.success() {
            return None;
        }
        let mut c = Command::new("sudo");
        c.args(["-n", "setpriv"]);
        c
    };
    c.args([
        &format!("--reuid={uid}"),
        &format!("--regid={gid}"),
        "--clear-groups",
    ]);
    Some(c)
}

/// AG17: a path that somebody else could have a hand in is not taken, and
/// what lies there is not touched.
#[test]
fn ag17_agent_socket_path() {
    let t = tempfile::tempdir().expect("tmp");
    let dir = private_dir(t.path(), "agents");
    let tmp = std::fs::canonicalize(t.path()).expect("real path");
    let profile = tmp.join("p");
    // status and what was said
    let run = |args: &[&str]| -> (i32, String) {
        let said = tmp.join("said");
        let mut child = Command::new(BIN)
            .arg("--profile")
            .arg(&profile)
            .args(args)
            .stdin(Stdio::null())
            .stderr(std::fs::File::create(&said).expect("file"))
            .spawn()
            .expect("run inimd");
        let since = Instant::now();
        let status = loop {
            if let Some(s) = child.try_wait().expect("wait") {
                break s;
            }
            if since.elapsed() > 20 * S {
                let _ = child.kill();
                panic!("{args:?}: inimd has started");
            }
            std::thread::sleep(S / 50);
        };
        assert!(!profile.exists(), "{args:?} made something");
        let said = std::fs::read_to_string(&said).expect("what it said");
        (status.code().unwrap_or(-1), said)
    };
    let refused = |p: &Path, status: i32, says: &str| {
        let (got, said) = run(&["--agent-socket", p.to_str().expect("utf-8")]);
        assert_eq!(got, status, "{}: {said}", p.display());
        assert!(said.contains(says), "{}: {said}", p.display());
    };
    let good = dir.join("s");
    refused(Path::new("agents/s"), 2, "absolute");
    let (got, _) = run(&["--agent-socket-group", "0"]);
    assert_eq!(got, 2, "a group without a socket");
    refused(&profile.join("s"), 1, "directory");
    refused(&tmp.join("none/s"), 1, "directory");
    refused(&dir.join("x".repeat(120)), 1, "longer");
    refused(&dir.join("../agents/s"), 1, "without links");
    symlink(&dir, tmp.join("link")).expect("link");
    refused(&tmp.join("link/s"), 1, "without links");
    // it holds the profile directory, now or later
    refused(&tmp.join("s"), 1, "holds the profile");
    let (got, said) = run(&[
        "--agent-socket",
        good.to_str().expect("utf-8"),
        "--agent-socket-group",
        "no-such-group",
    ]);
    assert!(got == 1 && said.contains("no group"), "{got}: {said}");
    // whoever may write to it or above it could put another in its place
    let sub = dir.join("sub");
    std::fs::create_dir(&sub).expect("dir");
    mode(&sub, 0o700);
    for m in [0o770, 0o702, 0o1777] {
        mode(&sub, m);
        refused(&sub.join("s"), 1, "others may write");
    }
    mode(&sub, 0o700);
    for m in [0o770, 0o722] {
        mode(&dir, m);
        refused(&sub.join("s"), 1, "others may write");
    }
    mode(&dir, 0o711);
    // others' things
    std::fs::write(dir.join("file"), "mine").expect("write");
    refused(&dir.join("file"), 1, "not touched");
    assert_eq!(std::fs::read(dir.join("file")).expect("read"), b"mine");
    let alive = UnixListener::bind(dir.join("alive")).expect("bind");
    refused(&dir.join("alive"), 1, "answers");
    alive.accept().expect("still there");
    // a directory of somebody else, or in one of theirs
    if let Some(mut chown) = as_other(0, 0) {
        let owner = |c: &mut Command, of: u32, p: &Path| {
            let ok = c.arg("chown").arg(of.to_string()).arg(p).status();
            assert!(ok.expect("chown").success());
        };
        owner(&mut chown, NOBODY, &sub);
        refused(&sub.join("s"), 1, "another user");
        let below = dir.join("theirs");
        std::fs::create_dir_all(below.join("ours")).expect("dir");
        mode(&below, 0o711);
        mode(&below.join("ours"), 0o711);
        owner(&mut as_other(0, 0).expect("root"), NOBODY, &below);
        refused(&below.join("ours/s"), 1, "another user");
        // back, so that they can be cleaned up
        for p in [&sub, &below] {
            owner(&mut as_other(0, 0).expect("root"), me(), p);
        }
        report("AG17 directories of another user: refused");
    }

    // a dead one is replaced; mode and group; gone at the end
    drop(UnixListener::bind(&good).expect("bind"));
    assert!(UnixStream::connect(&good).is_err(), "dead");
    let is = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_socket());
    let gid = rustix::process::getegid().as_raw();
    for (group, mode) in [(None, 0o600), (Some(gid.to_string()), 0o660)] {
        let mut args = vec!["--agent-socket", good.to_str().expect("utf-8")];
        if let Some(g) = &group {
            args.extend(["--agent-socket-group", g]);
        }
        let d = Daemon::spawn(Command::new(BIN), &tmp, &args);
        let m = std::fs::symlink_metadata(&good).expect("the socket");
        assert!(m.file_type().is_socket());
        assert_eq!((m.mode() & 0o7777, m.gid()), (mode, gid));
        // a second inimd of the same profile, with the same options
        let second = Command::new(BIN)
            .arg("--profile")
            .arg(&profile)
            .args(&args)
            .stdin(Stdio::null())
            .output()
            .expect("run inimd");
        assert_eq!(second.status.code(), Some(3), "owned");
        assert!(is(&good), "and it took nothing with it");
        d.stop();
        assert!(!is(&good), "left behind");
    }
    // killed: the next one replaces it
    let args = ["--agent-socket", good.to_str().expect("utf-8")];
    drop(Daemon::spawn(Command::new(BIN), &tmp, &args));
    assert!(is(&good), "a killed inimd leaves it");
    Daemon::spawn(Command::new(BIN), &tmp, &args).stop();
    let left: Vec<_> = std::fs::read_dir(&dir).expect("dir").collect();
    assert!(!is(&good));
    // without the option there is one socket, the owner's
    let d = Daemon::spawn(Command::new(BIN), &tmp, &[]);
    assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), left.len());
    assert_eq!(
        d.owner().ok("info", json!({}))["agents"]["socket"],
        json!(null)
    );
    d.stop();
}

/// What a program of another user gets: the answers to its lines, `closed`
/// where the connection ended, `no way in` if the system does not let it
/// connect.
const PROGRAM: &str = r#"
import socket, sys
s = socket.socket(socket.AF_UNIX)
s.settimeout(30)
try:
    s.connect(sys.argv[1])
except PermissionError:
    print("no way in")
    sys.exit(0)
f = s.makefile("rwb")
for line in sys.stdin:
    try:
        f.write(line.encode())
        f.flush()
        print(f.readline().decode().strip() or "closed")
    except (BrokenPipeError, ConnectionResetError):
        print("closed")
"#;

fn program(mut c: Command, socket: &Path, lines: &[Value]) -> Vec<String> {
    let mut child = c
        .args(["python3", "-I", "-c", PROGRAM])
        .arg(socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("python3");
    let input: String = lines.iter().map(|l| format!("{l}\n")).collect();
    // it may be gone already
    let _ = child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes());
    let out = child.wait_with_output().expect("wait");
    assert!(out.status.success(), "{:?}", out.status);
    String::from_utf8(out.stdout)
        .expect("utf-8")
        .lines()
        .map(str::to_owned)
        .collect()
}

/// AG18: an agent under another user gets in by the group of the socket and
/// a token of its own, and by nothing else.
#[test]
fn ag18_another_user() {
    let t = tempfile::tempdir().expect("tmp");
    let sock = private_dir(t.path(), "agents").join("s");
    // a group the daemon may give the socket to
    let gid = if me() == 0 {
        4242
    } else {
        rustix::process::getegid().as_raw()
    };
    if as_other(NOBODY, gid).is_none() {
        println!("AG18 SKIPPED: neither root nor sudo without a password");
        return;
    }
    let args = ["--agent-socket", sock.to_str().expect("utf-8")];
    let group = gid.to_string();
    let d = Daemon::start(
        t.path(),
        &[&args[..], &["--agent-socket-group", &group]].concat(),
    );
    let (_, token) = d.token("theirs", &["search"]);
    let hello =
        |t: &str| json!({"jsonrpc": "2.0", "id": 1, "method": "hello", "params": {"token": t}});
    let list = json!({"jsonrpc": "2.0", "id": 2, "method": "search.list"});
    let theirs = || as_other(NOBODY, gid).expect("as before");

    let r = program(theirs(), &sock, &[hello(&token), list.clone()]);
    let v: Vec<Value> = r
        .iter()
        .map(|l| serde_json::from_str(l).expect("json"))
        .collect();
    assert_eq!(v[0]["result"]["agent"]["name"], "theirs", "{r:?}");
    assert_eq!(v[1]["result"]["searches"], json!([]), "{r:?}");
    assert!(
        d.log().contains(&format!("peer_uid={NOBODY}")),
        "the log names the uid"
    );

    // the owner's token is worth nothing there, whoever brings it
    let r = program(theirs(), &sock, &[hello(&d.owner_token()), list.clone()]);
    let v: Value = serde_json::from_str(&r[0]).expect("json");
    assert_eq!(v["error"]["data"]["code"], "unauthorized");
    assert_eq!(r[1], "closed");
    let mut mine = Conn::open(&sock);
    assert_eq!(code(&mine.hello(&d.owner_token())), "unauthorized");

    // without the group, and at the owner's socket, the system says no
    let stranger = as_other(NOBODY, NOBODY).expect("as before");
    assert_eq!(
        program(stranger, &sock, std::slice::from_ref(&list)),
        ["no way in"]
    );
    assert_eq!(program(theirs(), &d.sock(), &[list]), ["no way in"]);
    d.stop();
    report("AG18 another user: ok");
}

/// AG19: agents take neither the owner's place nor each other's for good.
#[test]
fn ag19_connections() {
    let t = tempfile::tempdir().expect("tmp");
    let sock = private_dir(t.path(), "agents").join("s");
    let d = Daemon::start(t.path(), &["--agent-socket", sock.to_str().expect("utf-8")]);
    let tokens: Vec<String> = (0..4)
        .map(|k| d.token(&format!("agent {k}"), &[]).1)
        .collect();
    let mut open: Vec<Conn> = Vec::new();
    for t in &tokens {
        open.extend((0..8).map(|_| d.agent(t)));
        let mut c = Conn::open(&d.sock());
        assert_eq!(code(&c.hello(t)), "rate_limited", "the ninth");
        assert!(c.ends(5 * S));
    }
    let silent: Vec<UnixStream> = (0..40)
        .map(|_| UnixStream::connect(&sock).expect("connect"))
        .collect();
    let t0 = Instant::now();
    let v = d.owner().ok("info", json!({}));
    assert_eq!(v["agents"]["connections"], 32);
    assert!(t0.elapsed() < 5 * S, "{:?}", t0.elapsed());
    for c in &mut open {
        c.ok("info", json!({}));
    }
    drop((open, silent));
    std::thread::sleep(S);

    // connections that say nothing, at both sockets
    let t0 = Instant::now();
    let mut silent: Vec<Conn> = (0..40).map(|_| Conn::open(&sock)).collect();
    let mut at_the_owners = Conn::open(&d.sock());
    let mut late = Conn::open(&sock);
    late.send("hello", &json!({"token": tokens[0]}));
    assert!(late.line().is_none(), "every place is taken");
    let left = || (20 * S).saturating_sub(t0.elapsed()).max(S / 100);
    for c in silent.iter_mut().chain([&mut at_the_owners]) {
        assert!(c.ends(left()), "still open");
    }
    let took = t0.elapsed();
    assert!((9 * S..15 * S).contains(&took), "{took:?}");
    report(&format!("AG19 silent connections ended after {took:?}"));
    Conn::open(&sock).hello(&tokens[0]).expect("room again");
    d.stop();
}

/// AG23: a program of the same user reads neither the daemon's memory nor its
/// files through `/proc` (ADR-015 §2, way B). Root reads everything, so under
/// root both run as somebody else.
#[test]
fn ag23_memory_is_closed() {
    let t = tempfile::tempdir().expect("tmp");
    let tmp = std::fs::canonicalize(t.path()).expect("real path");
    let as_root = me() == 0;
    let other = || as_other(NOBODY, NOBODY).expect("root");
    let inimd = if as_root {
        // the log, the profile and a binary it can get at
        std::fs::copy(BIN, tmp.join("inimd")).expect("copy");
        std::os::unix::fs::chown(&tmp, Some(NOBODY), Some(NOBODY)).expect("chown");
        let mut c = other();
        c.arg(tmp.join("inimd"));
        c
    } else {
        Command::new(BIN)
    };
    let d = Daemon::spawn(inimd, &tmp, &[]);
    // what the same reader gets of a process that does not mind
    let mut open = if as_root {
        let mut c = other();
        c.arg("sleep");
        c
    } else {
        Command::new("sleep")
    }
    .arg("60")
    .spawn()
    .expect("sleep");
    std::thread::sleep(S);
    let reads = |pid: u32, what: &str| {
        let path = format!("/proc/{pid}/{what}");
        if as_root {
            let code = "import sys; open(sys.argv[1], 'rb')";
            let out = other()
                .args(["python3", "-I", "-c", code, &path])
                .output()
                .expect("python3");
            out.status.success()
        } else {
            std::fs::File::open(path).is_ok()
        }
    };
    for what in ["mem", "environ", "maps", "root/etc/passwd"] {
        assert!(reads(open.id(), what), "{what} of another process");
        assert!(!reads(d.child.id(), what), "{what} of inimd");
    }
    let _ = open.kill();
    let _ = open.wait();
}

//! Rows MC1 … of docs/plans/p6-test-matrix.md that need no inimd: here the
//! socket has somebody behind it who answers as the test wants it, or nobody.
//! What `inim-mcp` does with inimd is in crates/inimd/tests/mcp.rs.

mod client;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

use crate::client::{Mcp, NEW, OLD, command};

const BIN: &str = env!("CARGO_BIN_EXE_inim-mcp");

// ---- somebody behind the socket --------------------------------------------------

/// What becomes of a call.
enum Reply {
    Good(Value),
    Bad(Value),
    /// A result, and the connection ends.
    Last(Value),
    /// Nothing, for ever.
    Silence,
    /// The connection ends.
    Gone,
}
use Reply::*;

/// The calls that came: which connection, method, parameters.
type Calls = Arc<Mutex<Vec<(usize, String, Value)>>>;

struct Fake {
    tmp: TempDir,
    calls: Calls,
    /// Connections there are.
    open: Arc<Mutex<Vec<usize>>>,
}

impl Fake {
    /// Nobody at all; the token is there.
    fn nobody() -> Fake {
        let f = Fake {
            tmp: tempfile::tempdir().expect("tmp"),
            calls: Calls::default(),
            open: Arc::default(),
        };
        f.token(&good_token());
        f
    }

    /// `reply` gets the method, the parameters and how many calls came before.
    fn new(reply: impl Fn(&str, &Value, usize) -> Reply + Send + Sync + 'static) -> Fake {
        let f = Fake::nobody();
        f.listen(reply);
        f
    }

    fn listen(&self, reply: impl Fn(&str, &Value, usize) -> Reply + Send + Sync + 'static) {
        let listener = UnixListener::bind(self.socket()).expect("bind");
        let (calls, open, reply) = (self.calls.clone(), self.open.clone(), Arc::new(reply));
        std::thread::spawn(move || {
            for (n, s) in listener.incoming().map_while(Result::ok).enumerate() {
                let (calls, open, reply) = (calls.clone(), open.clone(), reply.clone());
                open.lock().expect("lock").push(n);
                std::thread::spawn(move || {
                    serve(n, s, &calls, &*reply);
                    open.lock().expect("lock").retain(|o| *o != n);
                });
            }
        });
    }

    fn socket(&self) -> PathBuf {
        self.tmp.path().join("inimd.sock")
    }

    fn file(&self) -> PathBuf {
        self.tmp.path().join("token")
    }

    fn token(&self, t: &str) {
        let _ = std::fs::remove_file(self.file());
        write_private(&self.file(), t);
    }

    fn command(&self) -> Command {
        let (file, socket) = (self.file(), self.socket());
        command(
            Path::new(BIN),
            &[
                "--token-file",
                file.to_str().expect("path"),
                "--socket",
                socket.to_str().expect("path"),
            ],
        )
    }

    /// The methods that were called, `hello` left out.
    fn methods(&self) -> Vec<String> {
        let calls = self.calls.lock().expect("lock");
        let m = calls.iter().filter(|c| c.1 != "hello").map(|c| c.1.clone());
        m.collect()
    }

    fn until(&self, what: &str, is: impl Fn(&Fake) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !is(self) {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn connections(&self) -> usize {
        self.open.lock().expect("lock").len()
    }
}

fn serve(
    n: usize,
    s: UnixStream,
    calls: &Calls,
    reply: &(dyn Fn(&str, &Value, usize) -> Reply + Send + Sync),
) {
    let mut to = s.try_clone().expect("clone");
    for line in BufReader::new(s).lines().map_while(Result::ok) {
        let q: Value = serde_json::from_str(&line).expect("JSON");
        let method = q["method"].as_str().expect("method").to_owned();
        let before = {
            let mut calls = calls.lock().expect("lock");
            calls.push((n, method.clone(), q["params"].clone()));
            calls.iter().filter(|c| c.1 != "hello").count().max(1) - 1
        };
        let reply = reply(&method, &q["params"], before);
        let last = matches!(reply, Last(_));
        let a = match reply {
            Good(v) | Last(v) => json!({"jsonrpc": "2.0", "id": q["id"], "result": v}),
            Bad(e) => json!({"jsonrpc": "2.0", "id": q["id"], "error": e}),
            Silence => continue,
            Gone => return,
        };
        if to.write_all(format!("{a}\n").as_bytes()).is_err() || last {
            return;
        }
    }
}

fn write_private(path: &Path, text: &str) {
    let mut o = std::fs::OpenOptions::new();
    let mut f = o.write(true).create_new(true).mode(0o600).open(path);
    let f = f.as_mut().expect("a new file");
    writeln!(f, "{text}").expect("write");
}

fn good_token() -> String {
    format!("inim-agent-v1.{}.{}", "ab".repeat(8), "cd".repeat(32))
}

/// `hello` for a token with these rights.
fn hello(rights: &[&str]) -> Reply {
    let rights: Vec<Value> = rights.iter().map(|r| json!({"capability": r})).collect();
    Good(json!({"api_version": 1, "state": "unlocked", "agent": {"rights": rights}}))
}

const ALL: [&str; 11] = [
    "inim_info",
    "inim_contacts",
    "inim_read",
    "inim_message",
    "inim_send",
    "inim_send_again",
    "inim_withdraw",
    "inim_wait_events",
    "inim_invite_create",
    "inim_invite_accept",
    "inim_approvals",
];

// ---- the rows ------------------------------------------------------------------------

/// MC1: programs of both ages of the protocol get the same tools and the same
/// answers.
#[test]
fn mc1_both_ages() {
    let f = Fake::new(|m, p, _| match m {
        "hello" => hello(&["admin"]),
        "info" => Good(json!({"state": "unlocked"})),
        m => Bad(json!({"code": -31022, "message": "no", "data": {
            "code": "permission_denied", "needs": format!("{m} {p}")}})),
    });
    let (mut new, is) = Mcp::begin(f.command(), NEW);
    assert_eq!(is["resultType"], "complete");
    let versions = is["supportedVersions"]
        .as_array()
        .expect("versions")
        .clone();
    assert!(versions.contains(&json!(NEW)) && versions.contains(&json!(OLD)));
    let tools = new.request("tools/list", json!({}));
    assert_eq!(tools["cacheScope"], "private");
    assert_eq!(tools["ttlMs"], 60_000);
    // whoever knows the server need not ask who it is
    let mut at_once = Mcp::new(f.command());
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": NEW,
        "io.modelcontextprotocol/clientInfo": {"name": "t", "version": "1"},
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    at_once.write(&json!({"jsonrpc": "2.0", "id": "a", "method": "tools/call",
        "params": {"_meta": meta, "name": "inim_info"}}));
    let first = at_once.next(Duration::from_secs(60)).expect("an answer");
    assert_eq!(
        (first["id"].as_str(), Mcp::read(&first).0),
        (Some("a"), false)
    );

    for (asked, given) in [
        (OLD, OLD),
        ("2024-11-05", "2024-11-05"),
        ("2025-03-26", "2025-03-26"),
        ("2025-11-25", "2025-11-25"),
        // the new age has no `initialize`, and of the next one nobody knows
        ("1999-01-01", "2025-11-25"),
    ] {
        let (mut old, was) = Mcp::begin(f.command(), asked);
        assert_eq!(was["protocolVersion"], given, "{asked}");
        assert_eq!(was["instructions"], is["instructions"]);
        assert_eq!(was["serverInfo"]["name"], "inim-mcp");
        let mut same = old.request("tools/list", json!({}));
        for (k, v) in tools.as_object().expect("object") {
            if k != "tools" {
                assert!(same[k].is_null(), "{k}");
                same[k] = v.clone();
            }
        }
        assert_eq!(same, tools);
        assert_eq!(
            old.ok("inim_info", json!({})),
            new.ok("inim_info", json!({}))
        );
        let args = json!({"to": "x", "text": "y", "idempotency_key": "z"});
        let no = old.refused("inim_send", args.clone());
        assert_eq!(no, new.refused("inim_send", args));
        assert!(
            no["needs"]
                .as_str()
                .expect("needs")
                .starts_with("send_message {")
        );
        assert_eq!(old.end().status, Some(0));
    }
}

/// MC2: who it is and what it can is said at once, whatever is behind the
/// socket.
#[test]
fn mc2_at_once() {
    let nobody = Fake::nobody();
    let deaf = Fake::new(|_, _, _| Silence);
    let locked = Fake::new(|_, _, _| {
        Bad(json!({"code": -31010, "message": "locked", "data": {
            "code": "locked", "retry_after_s": 5}}))
    });
    for (f, code) in [(&nobody, "unavailable"), (&deaf, ""), (&locked, "locked")] {
        for version in [OLD, NEW] {
            let t = Instant::now();
            let (mut m, _) = Mcp::begin(f.command(), version);
            assert_eq!(m.names(), ALL);
            let took = t.elapsed();
            assert!(
                took < Duration::from_secs(5),
                "{code:?} {version}: {took:?}"
            );
            if !code.is_empty() {
                let e = m.refused("inim_info", json!({}));
                assert_eq!((&e["code"], &e["retry_after_s"]), (&json!(code), &json!(5)));
            }
        }
    }
    // and when somebody comes, it goes on by itself
    let mut m = Mcp::start(nobody.command());
    assert_eq!(m.refused("inim_info", json!({}))["reason"], "not_sent");
    nobody.listen(|m, _, _| match m {
        "hello" => hello(&["read"]),
        _ => Good(json!({"state": "unlocked"})),
    });
    assert_eq!(m.ok("inim_info", json!({}))["state"], "unlocked");
    assert_eq!(m.names().len(), 6);
}

/// MC4: what a tool does not take is refused here, with the names of what it
/// does, and inimd hears nothing of it. A parameter that is null was left out.
#[test]
fn mc4_parameters() {
    let f = Fake::new(|m, p, _| match m {
        "hello" => hello(&["admin"]),
        _ => Good(json!({ "got": p })),
    });
    let mut m = Mcp::start(f.command());
    for (tool, args, says) in [
        ("inim_info", json!({"verbose": true}), "it takes: none"),
        (
            "inim_invite_create",
            json!({"auto_accept": true}),
            "it takes: name, ttl_s",
        ),
        (
            "inim_send",
            json!({"to": "a", "text": "b"}),
            "needs `idempotency_key`",
        ),
        (
            "inim_send",
            json!({"to": "a", "text": "b", "idempotency_key": null}),
            "needs",
        ),
        ("inim_read", json!({}), "needs `conv`"),
        (
            "inim_read",
            json!({"conv": "a", "service": true}),
            "`service`",
        ),
    ] {
        let e = m.refused(tool, args);
        assert_eq!(e["code"], "invalid_params");
        let said = e["message"].as_str().expect("message");
        assert!(said.contains(says), "{said}");
    }
    let long = m.refused("inim_info", json!({"x".repeat(100_000): 1}));
    assert!(long.to_string().len() < 400);
    assert_eq!(f.methods(), [""; 0]);

    for (tool, args, got) in [
        (
            "inim_read",
            json!({"conv": "a", "before": null}),
            json!({"conv": "a", "limit": 50}),
        ),
        (
            "inim_read",
            json!({"conv": "a", "limit": 9999}),
            json!({"conv": "a", "limit": 200}),
        ),
        (
            "inim_read",
            json!({"conv": "a", "limit": -1}),
            json!({"conv": "a", "limit": -1}),
        ),
        ("inim_contacts", json!({"limit": 7}), json!({"limit": 7})),
        (
            "inim_wait_events",
            json!({"last": 5000}),
            json!({"last": 100}),
        ),
        ("inim_wait_events", json!({}), json!({"last": 0})),
        (
            "inim_wait_events",
            json!({"timeout_ms": 600_000, "since": 1, "limit": 3}),
            json!({"limit": 3, "timeout_ms": 50_000, "since": 1}),
        ),
        (
            "inim_wait_events",
            json!({"timeout_ms": "soon", "run": "ab"}),
            json!({"limit": 100, "timeout_ms": "soon", "run": "ab"}),
        ),
        (
            "inim_wait_events",
            json!({"since": 0}),
            json!({"limit": 100, "timeout_ms": 25_000, "since": 0}),
        ),
        // without a place: from now on, and not the whole log
        (
            "inim_wait_events",
            json!({"timeout_ms": 5_000, "limit": 3}),
            json!({"last": 0, "timeout_ms": 5_000}),
        ),
        ("inim_info", json!({}), json!({})),
    ] {
        assert_eq!(m.ok(tool, args.clone())["got"], got, "{tool} {args}");
    }
    // `null` for all of them, as some programs write it
    let id = m.ask("tools/call", json!({"name": "inim_info"}));
    assert!(!Mcp::read(&m.answer(id)).0);
}

/// MC8: while one waits everything else goes on; whoever gives a wait up ends
/// its connection; there are four at most.
#[test]
fn mc8_waits() {
    let f = Fake::new(|m, p, _| match m {
        "hello" => hello(&["admin"]),
        "wait_events" if p["since"] == 7 => Good(json!({"events": []})),
        "wait_events" => Silence,
        _ => Good(json!({"state": "unlocked"})),
    });
    for version in [OLD, NEW] {
        let (mut m, _) = Mcp::begin(f.command(), version);
        let before = f.connections();
        let wait = |m: &mut Mcp| m.ask_tool("inim_wait_events", json!({}));
        let ids: Vec<u64> = (0..4).map(|_| wait(&mut m)).collect();
        f.until("four waits", |f| f.connections() == before + 4);
        for _ in 0..20 {
            m.ok("inim_info", json!({}));
        }
        // one connection more, for all that is answered at once
        assert_eq!(f.connections(), before + 5);
        let full = m.refused("inim_wait_events", json!({"since": 7}));
        assert_eq!(
            (&full["code"], &full["retry_after_s"]),
            (&json!("rate_limited"), &json!(5))
        );
        m.cancel(ids[1]);
        f.until("one is given up", |f| f.connections() == before + 4);
        assert_eq!(
            m.ok("inim_wait_events", json!({"since": 7}))["events"],
            json!([])
        );
        m.cancel(ids[0]);
        m.cancel(ids[3]);
        f.until("two more", |f| f.connections() == before + 2);
        // nothing is said to a request that was given up
        m.ok("inim_info", json!({}));
        let end = m.end();
        assert!(end.rest.iter().all(|v| v["id"] == ids[2]), "{:?}", end.rest);
        f.until("all are gone", |f| f.connections() == before);
    }
}

/// MC9: a call whose answer was lost is made once more if that does no harm,
/// and no more than once.
#[test]
fn mc9_once_more() {
    let key = json!({"to": "a", "text": "b", "idempotency_key": "c"});
    for (tool, args, method, twice) in [
        ("inim_info", json!({}), "info", true),
        ("inim_send", key, "send_message", true),
        (
            "inim_withdraw",
            json!({"conv": "a", "app_event_id": "b"}),
            "messages.withdraw",
            true,
        ),
        ("inim_invite_create", json!({}), "invite.create", false),
        ("inim_wait_events", json!({"last": 0}), "wait_events", false),
    ] {
        let f = Fake::new(|m, _, before| match m {
            "hello" => hello(&["admin"]),
            _ if before == 1 => Good(json!({"done": true})),
            _ => Gone,
        });
        let mut m = Mcp::start(f.command());
        if twice {
            assert_eq!(m.ok(tool, args.clone())["done"], true);
            // and with nobody who answers the second either
            assert_eq!(m.refused(tool, args)["reason"], "connection_lost");
            assert_eq!(f.methods(), [method; 4]);
        } else {
            let e = m.refused(tool, args);
            assert_eq!(
                (&e["code"], &e["reason"]),
                (&json!("unavailable"), &json!("connection_lost"))
            );
            assert_eq!(f.methods(), [method]);
        }
    }
    // one that has not left is made again, whatever it is
    let f = Fake::new(|m, _, _| match m {
        "hello" => hello(&["admin"]),
        "info" => Last(json!({})),
        _ => Good(json!({"done": true})),
    });
    let mut m = Mcp::start(f.command());
    m.ok("inim_info", json!({}));
    f.until("it hangs up", |f| f.connections() == 0);
    assert_eq!(m.ok("inim_invite_create", json!({}))["done"], true);
    assert_eq!(f.methods(), ["info", "invite.create"]);
}

/// MC9: a call that was given up while it waited for its turn is not made.
#[test]
fn mc9_given_up() {
    let f = Fake::new(|m, _, _| match m {
        "hello" => hello(&["admin"]),
        "info" => {
            std::thread::sleep(Duration::from_secs(3));
            Good(json!({}))
        }
        _ => Good(json!({"done": true})),
    });
    for version in [OLD, NEW] {
        let (mut m, _) = Mcp::begin(f.command(), version);
        let before = f.methods().len();
        let first = m.ask_tool("inim_info", json!({}));
        f.until("the first", |f| f.methods().len() == before + 1);
        let key = json!({"to": "a", "text": "b", "idempotency_key": "c"});
        let given_up = m.ask_tool("inim_send", key);
        std::thread::sleep(Duration::from_millis(300));
        m.cancel(given_up);
        assert!(!Mcp::read(&m.answer(first)).0);
        m.ok("inim_contacts", json!({}));
        assert_eq!(f.methods()[before..], ["info", "contacts.list"]);
        assert_eq!(m.end().rest, [""; 0], "and has no answer");
    }
}

/// MC10: it begins with an agent's token or not at all, and tells nobody any.
#[test]
fn mc10_which_token() {
    let f = Fake::new(|m, _, _| match m {
        "hello" => Bad(
            json!({"code": -31001, "message": "no valid token", "data": {
            "code": "unauthorized"}}),
        ),
        _ => Gone,
    });
    let owners = "ef".repeat(32);
    let run = |f: &Fake| {
        let o = f.command().stdin(std::process::Stdio::null()).output();
        let o = o.expect("inim-mcp");
        assert!(o.stdout.is_empty());
        (o.status.code(), String::from_utf8(o.stderr).expect("text"))
    };
    assert_eq!(run(&f), (Some(0), String::new()));
    f.token(&owners);
    let (status, said) = run(&f);
    assert_eq!(status, Some(2));
    assert!(
        said.contains("not an agent's token") && !said.contains(&owners),
        "{said}"
    );
    std::fs::remove_file(f.file()).expect("remove");
    assert_eq!(run(&f).0, Some(2));
    // the owner's own lies beside the socket: that is said, and it goes on
    f.token(&good_token());
    write_private(&f.tmp.path().join("ipc.token"), &owners);
    let (status, said) = run(&f);
    assert_eq!(status, Some(0));
    assert!(
        said.contains("docs/agent-guide.md") && !said.contains(&owners),
        "{said}"
    );

    let mut m = Mcp::start(f.command());
    let e = m.refused("inim_info", json!({}));
    assert_eq!(e["code"], "unauthorized");
    assert!(e["then"].as_str().expect("then").starts_with("Stop"));
    assert!(!m.end().stderr.contains(&good_token()));
}

/// MC11: it ends with its input, at once, whatever it still waits for; what
/// can be answered is.
#[test]
fn mc11_the_end() {
    let f = Fake::new(|m, _, _| match m {
        "hello" => hello(&["admin"]),
        "wait_events" | "contacts.list" => Silence,
        "info" => {
            std::thread::sleep(Duration::from_millis(300));
            Good(json!({"state": "unlocked"}))
        }
        _ => Gone,
    });
    // before it was greeted
    for m in [Mcp::new(f.command()), Mcp::start(f.command())] {
        let t = Instant::now();
        assert_eq!(m.end().status, Some(0));
        assert!(t.elapsed() < Duration::from_secs(4));
    }
    // with waits and a call
    let mut m = Mcp::start(f.command());
    let waits: Vec<u64> = (0..4)
        .map(|_| m.ask_tool("inim_wait_events", json!({})))
        .collect();
    f.until("four waits", |f| f.methods().len() == 4);
    let id = m.ask_tool("inim_info", json!({}));
    f.until("the call", |f| f.methods().len() == 5);
    let t = Instant::now();
    let end = m.end();
    assert!(t.elapsed() < Duration::from_secs(4), "{:?}", t.elapsed());
    assert_eq!((end.status, end.stderr.as_str()), (Some(0), ""));
    let answered = end.rest.iter().find(|v| v["id"] == id).expect("the answer");
    assert!(!Mcp::read(answered).0);
    assert!(
        end.rest
            .iter()
            .all(|v| v["id"] == id || waits.iter().any(|w| v["id"] == *w))
    );
    f.until("all are gone", |f| f.connections() == 0);
    // with a call that nobody answers
    let mut m = Mcp::start(f.command());
    m.ask_tool("inim_contacts", json!({}));
    f.until("the call", |f| f.methods().len() == 6);
    let t = Instant::now();
    assert_eq!(m.end().status, Some(0));
    assert!(t.elapsed() < Duration::from_secs(9), "{:?}", t.elapsed());
}

/// MC12: nothing of the network is in it.
#[test]
fn mc12_no_network() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["tree", "-p", "inim-mcp", "-e", "normal", "--prefix", "none"])
        .args(["-f", "{p} {f}", "--offline", "--locked"])
        .output()
        .expect("cargo tree");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let tree = String::from_utf8(out.stdout).expect("text");
    let names = || tree.lines().filter_map(|l| l.split(' ').next());
    assert!(names().any(|n| n == "rmcp") && names().any(|n| n == "tokio"));
    for name in names() {
        let bad = [
            "hyper",
            "reqwest",
            "ureq",
            "curl",
            "rustls",
            "native-tls",
            "openssl",
            "h2",
            "h3",
            "quinn",
            "axum",
            "tungstenite",
            "hickory",
            "webpki",
            "http",
        ];
        assert!(!bad.iter().any(|b| name.starts_with(b)), "{name}");
        assert!(
            !["inim-core", "inim-node", "inim-transport"].contains(&name),
            "{name}"
        );
    }
    let rmcp = tree.lines().find(|l| l.starts_with("rmcp ")).expect("rmcp");
    for feature in [
        "client",
        "transport-streamable",
        "transport-child",
        "auth",
        "ws",
    ] {
        assert!(!rmcp.contains(feature), "{rmcp}");
    }
}

/// MC15: whatever comes in, what goes out is JSON-RPC, and the next call is
/// answered.
#[test]
fn mc15_noise() {
    let f = Fake::new(|m, _, _| match m {
        "hello" => hello(&["admin"]),
        _ => Good(json!({"state": "unlocked"})),
    });
    for version in [OLD, NEW] {
        let (mut m, _) = Mcp::begin(f.command(), version);
        let long = format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":\"l\",\"method\":\"{}\"}}",
            "x".repeat(3 << 20)
        );
        for line in [
            &b""[..],
            b"{",
            b"null",
            b"[]",
            b"\xff\xfe",
            b"{\"jsonrpc\":\"2.0\",\"id\":null,\"method\":\"ping\"}",
            b"{\"jsonrpc\":\"2.0\",\"id\":\"n\",\"method\":\"tools/call\"}",
            b"{\"jsonrpc\":\"2.0\",\"id\":\"n\",\"method\":\"tools/call\",\"params\":{\"name\":7}}",
            b"{\"jsonrpc\":\"2.0\",\"id\":\"n\",\"method\":\"tools/call\",\"params\":{\"name\":\"inim_info\",\"arguments\":[1]}}",
            b"{\"jsonrpc\":\"2.0\",\"id\":\"n\",\"method\":\"resources/read\",\"params\":{\"uri\":\"file:///etc/passwd\"}}",
            b"{\"jsonrpc\":\"2.0\",\"id\":\"n\",\"method\":\"no/such\",\"params\":{}}",
            b"{\"jsonrpc\":\"2.0\",\"method\":\"tools/call\",\"params\":{\"name\":\"inim_info\"}}",
            b"{\"jsonrpc\":\"2.0\",\"id\":\"n\",\"result\":{}}",
            long.as_bytes(),
        ] {
            m.write_line(line);
            // `ok` passes over what else was said, and reads it as JSON-RPC
            assert_eq!(m.ok("inim_info", json!({}))["state"], "unlocked", "{line:?}");
        }
        let id = m.ask(
            "tools/call",
            json!({"name": "inim_nothing", "arguments": {}}),
        );
        assert_eq!(m.answer(id)["error"]["code"], -32602);
        let end = m.end();
        assert_eq!(end.status, Some(0));
        assert!(!end.stderr.contains("panicked"), "{}", end.stderr);
        assert!(
            end.rest.iter().all(|v| v["error"].is_object()),
            "{:?}",
            end.rest
        );
    }
}

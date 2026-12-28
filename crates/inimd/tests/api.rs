//! Rows SF1, SF2, SF6 (what the core answers), SF8, SF10 and SF15 … SF18 of
//! docs/plans/p6-test-matrix.md: the API line by line, at the socket and over
//! `inim agent`.

mod alice;

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use inim_ipc::api::ERRORS;
use inim_ipc::schema::{answer_fields, document, of_methods};
use inim_ipc::{Client, MAX_LINE, METHODS, NoCall, Request, list_of};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};

use crate::alice::*;

const S: Duration = Duration::from_secs(1);

// ---- a line ------------------------------------------------------------------------

/// A line, the code of its answer and the `id` that goes back.
const LINES: &[(&str, &str, &str)] = &[
    (r#"{"jsonrpc":"2.0","id":1,"method":"info"}"#, "", "1"),
    (
        r#"{"id":-7,"params":{},"method":"info","jsonrpc":"2.0"}"#,
        "",
        "-7",
    ),
    (
        r#" { "jsonrpc" : "2.0" , "id" : 1.50 , "method" : "info" } "#,
        "",
        "1.50",
    ),
    (
        "{\"jsonrpc\":\"2.0\",\"id\":1e2,\"method\":\"info\"}\r",
        "",
        "1e2",
    ),
    (
        r#"{"jsonrpc":"2.0","id":12345678901234567890123,"method":"info","params":null}"#,
        "",
        "12345678901234567890123",
    ),
    (r#"{"jsonrpc":"2.0","id":"","method":"info"}"#, "", r#""""#),
    (
        r#"{"jsonrpc":"2.0","id":"a \u00e9\"й","method":"info"}"#,
        "",
        r#""a \u00e9\"й""#,
    ),
    // an `id` that is none: nobody could tell what the answer is to
    (
        r#"{"jsonrpc":"2.0","id":null,"method":"info"}"#,
        "invalid_request",
        "null",
    ),
    (
        r#"{"jsonrpc":"2.0","id":true,"method":"info"}"#,
        "invalid_request",
        "null",
    ),
    (
        r#"{"jsonrpc":"2.0","id":{"a":1},"method":"info"}"#,
        "invalid_request",
        "null",
    ),
    (
        r#"{"jsonrpc":"2.0","id":[1],"method":"info"}"#,
        "invalid_request",
        "null",
    ),
    (
        r#"{"jsonrpc":"2.0","id":1,"id":2,"method":"info"}"#,
        "invalid_request",
        "null",
    ),
    // JSON, and no call
    (r#"{"id":2,"method":"info"}"#, "invalid_request", "2"),
    (
        r#"{"jsonrpc":"1.0","id":3,"method":"info"}"#,
        "invalid_request",
        "3",
    ),
    (
        r#"{"jsonrpc":2.0,"id":4,"method":"info"}"#,
        "invalid_request",
        "4",
    ),
    (r#"{"jsonrpc":"2.0","id":5}"#, "invalid_request", "5"),
    (
        r#"{"jsonrpc":"2.0","id":"6","method":7}"#,
        "invalid_request",
        r#""6""#,
    ),
    (
        r#"{"jsonrpc":"2.0","id":7,"method":"info","token":"x"}"#,
        "invalid_request",
        "7",
    ),
    ("5", "invalid_request", "null"),
    ("null", "invalid_request", "null"),
    (r#""info""#, "invalid_request", "null"),
    ("[]", "invalid_request", "null"),
    (
        r#"[{"jsonrpc":"2.0","id":8,"method":"info"}]"#,
        "invalid_request",
        "null",
    ),
    // no JSON
    ("", "parse_error", "null"),
    ("{", "parse_error", "null"),
    ("info", "parse_error", "null"),
    (
        r#"{"jsonrpc":"2.0","id":9,"method":"info"}}"#,
        "parse_error",
        "null",
    ),
    (
        r#"{'jsonrpc':'2.0','id':10,'method':'info'}"#,
        "parse_error",
        "null",
    ),
    // a call that cannot be made
    (
        r#"{"jsonrpc":"2.0","id":11,"method":"infos"}"#,
        "method_not_found",
        "11",
    ),
    (
        r#"{"jsonrpc":"2.0","id":12,"method":""}"#,
        "method_not_found",
        "12",
    ),
    (
        r#"{"jsonrpc":"2.0","id":13,"method":"contacts.list","params":[]}"#,
        "invalid_params",
        "13",
    ),
    (
        r#"{"jsonrpc":"2.0","id":14,"method":"contacts.list","params":"x"}"#,
        "invalid_params",
        "14",
    ),
    (
        r#"{"jsonrpc":"2.0","id":15,"method":"contacts.list","params":{"npub":1}}"#,
        "invalid_params",
        "15",
    ),
];

/// What JSON-RPC and INIM call an error by number.
fn number(code: &str) -> i64 {
    match code {
        "parse_error" => -32700,
        "invalid_request" => -32600,
        "method_not_found" => -32601,
        "invalid_params" => -32602,
        _ => panic!("{code}"),
    }
}

/// Whether `line` is the answer with this code to this `id`.
#[track_caller]
fn is_answer(line: &str, code: &str, id: &str) {
    assert!(line.contains(&format!("\"id\":{id},")), "{line}");
    let v: Value = serde_json::from_str(line).expect("json");
    assert_eq!(v["jsonrpc"], "2.0", "{line}");
    let keys = v.as_object().expect("object").len();
    assert_eq!(keys, 3, "{line}");
    if code.is_empty() {
        assert!(v["result"].is_object(), "{line}");
    } else {
        let e = &v["error"];
        assert_eq!(
            (&e["data"]["code"], &e["code"]),
            (&json!(code), &json!(number(code)))
        );
        assert!(
            e["message"].as_str().is_some_and(|m| m.len() < 1_100),
            "{line}"
        );
    }
}

/// SF1, SF2: what a line is by JSON-RPC 2.0, and that the answer to it is the
/// same, byte for byte, at the socket and over `inim agent`.
#[test]
fn sf1_sf2_lines() {
    let a = Alice::new(931);
    let d = a.inimd();
    let token = d.agent("a", json!([{"capability": "read", "conv": "all"}]));
    let mut owner = d.owner();
    let mut agent = Conn::open(&d.socket, &token);
    let mut pipe = Pipe::new(&a, &a.token_file("t", &token), &[]);
    // the longest `id`, one that is longer, and names that are repeated
    let long = |n: usize| format!("\"{}\"", "i".repeat(n - 2));
    let named = |id: &str, m: &str| format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"{m}"}}"#);
    let more = [
        (named(&long(256), "info"), "", long(256)),
        (
            named(&long(257), "info"),
            "invalid_request",
            "null".to_owned(),
        ),
        (
            named("1", &"m".repeat(100_000)),
            "method_not_found",
            "1".to_owned(),
        ),
    ];
    let more = more.iter().map(|(l, c, i)| (l.as_str(), *c, i.as_str()));
    for (line, code, id) in LINES.iter().copied().chain(more) {
        is_answer(&owner.said(line.as_bytes()).expect("the owner"), code, id);
        let at_socket = agent.said(line.as_bytes()).expect("an agent");
        is_answer(&at_socket, code, id);
        assert_eq!(pipe.said(line.as_bytes()), at_socket, "{line}");
    }
    // a call without an `id` gets no answer, and nothing is done
    let unasked = br#"{"jsonrpc":"2.0","method":"lock"}"#;
    let next = named("\"next\"", "info");
    let lines = [&unasked[..], b"\n", next.as_bytes()].concat();
    let at_socket = owner.said(&lines).expect("an answer");
    is_answer(&at_socket, "", "\"next\"");
    assert!(at_socket.contains(r#""state":"unlocked""#), "{at_socket}");
    let at_socket = agent.said(&lines).expect("an answer");
    assert_eq!(pipe.said(&lines), at_socket);
    // not UTF-8, in the text of a call and in place of one
    for line in [
        &b"\xff\xfe"[..],
        b"{\"jsonrpc\":\"2.0\",\"id\":\"\xff\",\"method\":\"info\"}",
    ] {
        let at_socket = agent.said(line).expect("an answer");
        is_answer(&at_socket, "parse_error", "null");
        assert_eq!(pipe.said(line), at_socket);
    }
    // every method there is, without what it needs or without the right
    let nobody = d.agent("nobody", json!([]));
    let mut agent = Conn::open(&d.socket, &nobody);
    let mut none = Pipe::new(&a, &a.token_file("n", &nobody), &[]);
    for m in METHODS.iter().filter(|m| m.name != "hello") {
        std::thread::sleep(S / 5);
        let line = named(&format!("\"{}\"", m.name), m.name);
        let at_socket = agent.said(line.as_bytes()).expect("an answer");
        assert_eq!(none.said(line.as_bytes()), at_socket);
    }
    // one that is too long is no call; at the socket it is the last one
    let line = format!("\"{}\"", "x".repeat(MAX_LINE));
    let at_socket = agent.said(line.as_bytes()).expect("an answer");
    is_answer(&at_socket, "invalid_request", "null");
    assert!(agent.said(b"{}").is_none(), "the connection has ended");
    is_answer(&pipe.said(line.as_bytes()), "invalid_request", "null");
    is_answer(&pipe.said(named("1", "info").as_bytes()), "", "1");
    let (status, said) = pipe.ends();
    assert_eq!(status, Some(0));
    assert_eq!(said.lines().count(), 1, "of the one without an id: {said}");
}

// ---- inim agent ----------------------------------------------------------------------

fn token_file(dir: &Path, name: &str, token: &str) -> PathBuf {
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    let mut f = std::fs::OpenOptions::new();
    let f = f.write(true).create_new(true).mode(0o600).open(&path);
    writeln!(f.expect("token file"), "{token}").expect("token");
    path
}

impl Alice {
    fn token_file(&self, name: &str, token: &str) -> PathBuf {
        token_file(self.tmp.path(), name, token)
    }
}

/// `inim agent`, and the lines it writes.
struct Pipe {
    child: Child,
    to: Option<ChildStdin>,
    lines: Receiver<String>,
}

impl Pipe {
    fn new(a: &Alice, token: &Path, args: &[&str]) -> Pipe {
        Pipe::on(&a.paths.dir, token, args)
    }

    fn on(profile: &Path, token: &Path, args: &[&str]) -> Pipe {
        let token = token.to_str().expect("path");
        let mut child = inim_with(profile, &[&["agent", "--token-file", token], args].concat())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("inim agent");
        let (tx, lines) = channel();
        let out = child.stdout.take().expect("stdout");
        std::thread::spawn(move || {
            let mut out = BufReader::new(out);
            let mut line = String::new();
            while out.read_line(&mut line).is_ok_and(|n| n > 0) {
                let _ = tx.send(std::mem::take(&mut line));
            }
        });
        let to = child.stdin.take();
        Pipe { child, to, lines }
    }

    fn write(&mut self, bytes: &[u8]) {
        let to = self.to.as_mut().expect("open");
        to.write_all(bytes)
            .and_then(|()| to.flush())
            .expect("write");
    }

    fn send(&mut self, id: &str, method: &str, params: Value) {
        let q = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.write(format!("{q}\n").as_bytes());
    }

    #[track_caller]
    fn next(&self) -> String {
        self.lines.recv_timeout(70 * S).expect("a line")
    }

    fn said(&mut self, line: &[u8]) -> String {
        self.write(&[line, b"\n"].concat());
        self.next()
    }

    fn answer(&self) -> Value {
        serde_json::from_str(&self.next()).expect("json")
    }

    #[track_caller]
    fn call(&mut self, method: &str, params: Value) -> Value {
        self.send(method, method, params);
        let v = self.answer();
        assert_eq!(v["id"], method, "{v}");
        v
    }

    /// Whether nothing comes for so long.
    fn is_quiet(&self, time: Duration) -> bool {
        matches!(
            self.lines.recv_timeout(time),
            Err(RecvTimeoutError::Timeout)
        )
    }

    /// Nothing more is said to it: its status, and what it said beside its
    /// answers.
    fn ends(mut self) -> (Option<i32>, String) {
        drop(self.to.take());
        let mut said = String::new();
        let mut err = self.child.stderr.take().expect("stderr");
        err.read_to_string(&mut said).expect("read");
        (self.child.wait().expect("wait").code(), said)
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// SF15: it needs no `hello`; it waits for events and does the rest
/// meanwhile, answers all it was asked before it ends, and `hello` says who
/// it is, without a token.
#[test]
fn sf15_waits_and_works() {
    let a = Alice::new(932);
    let d = a.inimd();
    let rights = json!([
        {"capability": "read", "conv": "all"},
        {"capability": "send", "conv": "all"},
    ]);
    let token = d.agent("bot", rights);
    let file = a.token_file("t", &token);
    let mut p = Pipe::new(&a, &file, &[]);
    let end = p.call("wait_events", json!({"last": 0}))["result"].clone();
    let after = json!({"since": end["next"], "run": end["run"], "timeout_ms": 50_000});
    p.send("w", "wait_events", after);
    let t = Instant::now();
    for k in 0..20 {
        let v = p.call("info", json!({}));
        assert_eq!(v["result"]["agent"]["name"], "bot", "{k}: {v}");
    }
    let text = json!({"to": a.bob, "text": "at the same time", "idempotency_key": "k"});
    let sent = p.call("send_message", text)["result"].clone();
    assert!(t.elapsed() < 20 * S, "{:?}", t.elapsed());
    assert!(p.is_quiet(S), "nothing has happened yet");
    // something for its log, by somebody else
    let take = json!({"conv": a.conv, "app_event_id": sent["app_event_id"]});
    let v = d.owner().ok("messages.withdraw", take);
    let w = p.answer();
    assert_eq!(w["id"], "w");
    let heard = &w["result"]["events"];
    let of_it = |e: &Value| e["app_event_id"] == sent["app_event_id"];
    assert!(
        v["gone"] == true || heard.as_array().is_some_and(|l| l.iter().any(of_it)),
        "{v}\n{w}"
    );
    assert!(t.elapsed() < 40 * S);

    // who it is; another version it does not know
    let h = p.call("hello", json!({"client": "bot/1", "api_version": 1}));
    assert_eq!(h["result"]["agent"]["name"], "bot");
    let code = |v: &Value| {
        v["error"]["data"]["code"]
            .as_str()
            .unwrap_or("-")
            .to_owned()
    };
    assert_eq!(
        code(&p.call("hello", json!({"api_version": 2}))),
        "unsupported"
    );
    assert_eq!(
        code(&p.call("hello", json!({"token": token}))),
        "invalid_params"
    );
    assert_eq!(
        code(&p.call("hello", json!({"name": "x"}))),
        "invalid_params"
    );
    assert!(
        p.call("info", json!({}))["error"].is_null(),
        "and it goes on"
    );
    assert_eq!(p.ends(), (Some(0), String::new()));

    // a script: all at once, the last line without its end
    let mut p = Pipe::new(&a, &file, &[]);
    let one = |id: u32, m: &str| json!({"jsonrpc": "2.0", "id": id, "method": m, "params": {}});
    let mut all = one(0, "wait_events");
    all["params"] = json!({"last": 0});
    let mut lines = format!("{all}\n");
    for id in 1..40 {
        lines += &format!("{}\n", one(id, "info"));
    }
    lines += &one(40, "contacts.list").to_string();
    p.write(lines.as_bytes());
    drop(p.to.take());
    let ids: Vec<u64> = (0..=40)
        .map(|_| p.answer()["id"].as_u64().expect("id"))
        .collect();
    let calls: Vec<u64> = ids.iter().copied().filter(|i| *i > 0).collect();
    assert_eq!(calls, (1..=40).collect::<Vec<_>>(), "in their order");
    assert!(ids.contains(&0));
    assert_eq!(p.ends(), (Some(0), String::new()));
    d.shutdown();
}

/// SF16: inimd is stopped, killed and locked under it. Meanwhile each call has
/// an answer that says whether it can be made again; then all goes on, and no
/// event is missed.
#[test]
fn sf16_while_inimd_comes_and_goes() {
    let a = Alice::new(933);
    let rights = json!([
        {"capability": "read", "conv": "all"},
        {"capability": "send", "conv": "all"},
    ]);
    let d = a.inimd();
    let token = d.agent("bot", rights);
    let file = a.token_file("t", &token);
    let mut p = Pipe::new(&a, &file, &[]);
    let end = p.call("wait_events", json!({"last": 0}))["result"].clone();
    let place =
        |v: &Value, wait: u64| json!({"since": v["next"], "run": v["run"], "timeout_ms": wait});
    p.send("w", "wait_events", place(&end, 50_000));
    std::thread::sleep(S);
    d.shutdown();
    // the one that waited changes nothing: it is asked again, and there is
    // nobody to ask
    let away = |v: &Value| {
        let d = &v["error"]["data"];
        assert_eq!(v["error"]["code"], -31025, "{v}");
        assert_eq!(
            (&d["code"], &d["reason"]),
            (&json!("unavailable"), &json!("not_sent"))
        );
        assert!(d["retry_after_s"].as_u64().is_some_and(|s| s > 0), "{v}");
    };
    let v = p.answer();
    let heard = match v["error"]["data"]["code"].as_str() {
        // it has heard of the end, or was told that the profile is locked
        None => v["result"].clone(),
        Some("locked") => end,
        Some(_) => {
            away(&v);
            end
        }
    };
    let text = |k: &str| json!({"to": a.bob, "text": k, "idempotency_key": k});
    away(&p.call("info", json!({})));
    away(&p.call("send_message", text("1")));

    let mut d = a.inimd();
    let v = p.call("send_message", text("1"));
    assert_eq!(v["result"]["repeated"], false, "it had not been sent: {v}");
    let v = p.call("wait_events", place(&heard, 0))["result"].clone();
    assert_eq!((&v["reset"], &v["gap"]), (&json!(false), &json!(false)));
    let kinds: Vec<&str> = v["events"]
        .as_array()
        .expect("events")
        .iter()
        .map(|e| e["type"].as_str().expect("type"))
        .collect();
    assert!(kinds.contains(&"node.started"), "{kinds:?}");
    // killed: the connection it has is dead, and it makes another
    d.child.kill().expect("kill");
    d.child.wait().expect("wait");
    away(&p.call("info", json!({})));
    let d = a.inimd();
    assert!(p.call("info", json!({}))["error"].is_null());
    // locked: as inimd says it
    d.owner().ok("lock", json!({}));
    let v = p.call("contacts.list", json!({}));
    assert_eq!(v["error"]["data"]["code"], "locked", "{v}");
    let mut late = Pipe::new(&a, &file, &[]);
    assert_eq!(
        late.call("info", json!({}))["error"]["data"]["code"],
        "locked"
    );
    d.owner().ok("unlock", json!({}));
    let good = |p: &mut Pipe| {
        let until = Instant::now() + 30 * S;
        while !p.call("contacts.list", json!({}))["error"].is_null() {
            assert!(Instant::now() < until, "it does not come back");
            std::thread::sleep(S / 5);
        }
    };
    good(&mut p);
    good(&mut late);
    assert_eq!(late.ends(), (Some(0), String::new()));
    // stopped and started while it was asked nothing: the next call, one that
    // changes something, goes the new way at once
    d.shutdown();
    let d = a.inimd();
    let v = p.call("send_message", text("2"));
    assert_eq!(v["result"]["repeated"], false, "{v}");
    assert_eq!(p.ends(), (Some(0), String::new()));
    d.shutdown();
}

/// SF16: an inimd that dies with a call. What may have been carried out is
/// not made again, and the answer says so; what only asks is asked again.
#[test]
fn sf16_a_call_nobody_answers() {
    let t = tempfile::tempdir().expect("tmp");
    let dir = t.path().join("p");
    inim_core::profile::ensure_private_dir(&dir).expect("dir");
    let paths = inim_core::ProfilePaths::new(&dir);
    let l = UnixListener::bind(paths.socket()).expect("socket");
    // greets, reads this many calls, answers all but the last, and goes
    let inimd = std::thread::spawn(move || {
        let mut got = Vec::new();
        for calls in [1, 1, 2, 1] {
            let (s, _) = l.accept().expect("accept");
            let mut r = BufReader::new(s);
            for k in 0..=calls {
                let mut q = String::new();
                r.read_line(&mut q).expect("read");
                let q: Value = serde_json::from_str(&q).expect("json");
                if k < calls {
                    let a = json!({"jsonrpc": "2.0", "id": q["id"], "result": {"k": k}});
                    writeln!(r.get_mut(), "{a}").expect("write");
                }
                got.push(q["method"].as_str().expect("method").to_owned());
            }
        }
        got
    });
    let token = format!("inim-agent-v1.{}.{}", "ab".repeat(8), "cd".repeat(32));
    let file = token_file(t.path(), "t", &token);
    let mut p = Pipe::on(&dir, &file, &[]);
    let v = p.call("send_message", json!({"to": "x", "text": "once"}));
    let e = &v["error"]["data"];
    assert_eq!(
        (&e["code"], &e["reason"]),
        (&json!("unavailable"), &json!("connection_lost"))
    );
    // asked twice; the second time it is answered
    let v = p.call("contacts.list", json!({}));
    assert_eq!(v["result"]["k"], 1, "{v}");
    let v = p.call("contacts.list", json!({}));
    let e = &v["error"]["data"];
    assert_eq!(
        (&e["code"], &e["reason"]),
        (&json!("unavailable"), &json!("connection_lost"))
    );
    drop(p);
    let got = inimd.join().expect("inimd");
    assert_eq!(
        got,
        [
            "hello",
            "send_message",
            "hello",
            "contacts.list",
            "hello",
            "contacts.list",
            "contacts.list",
            "hello",
            "contacts.list",
        ]
    );
}

/// SF3: a program says for which version it was written, and gets that one or
/// is told that there is none; nothing else is told before its token is known.
#[test]
fn sf3_the_version() {
    let a = Alice::new(938);
    let d = a.inimd();
    let owner = inim_ipc::read_token(&d.token).expect("token").to_string();
    let agent = d.agent("a", json!([]));
    let hello = |p: Value| {
        let mut s = std::os::unix::net::UnixStream::connect(&d.socket).expect("connect");
        let q = json!({"jsonrpc": "2.0", "id": 1, "method": "hello", "params": p});
        let info = json!({"jsonrpc": "2.0", "id": 2, "method": "info"});
        // in one piece: after the first line the connection may have ended
        let both = format!("{q}\n{info}\n");
        s.write_all(both.as_bytes()).expect("write");
        let _ = s.shutdown(std::net::Shutdown::Write);
        // what it has not read when it closes makes the end an error
        let lines = BufReader::new(s).lines().map_while(Result::ok);
        let all = lines.map(|l| serde_json::from_str(&l).expect("json"));
        all.collect::<Vec<Value>>()
    };
    for token in [&owner, &agent] {
        for p in [
            json!({"token": token}),
            json!({"token": token, "api_version": 1}),
        ] {
            let v = hello(p);
            assert_eq!(v[0]["result"]["api_version"], 1, "{v:?}");
            assert_eq!(v[1]["result"]["state"], "unlocked");
        }
        for version in [0, 2, 1_000_000_000_000_u64] {
            let v = hello(json!({"token": token, "api_version": version}));
            assert_eq!(v.len(), 1, "the connection has ended: {v:?}");
            assert_eq!(v[0]["error"]["data"]["code"], "unsupported");
        }
    }
    let v = hello(json!({"token": "x", "api_version": 1}));
    assert_eq!(v[0]["error"]["data"]["code"], "unauthorized");
    d.shutdown();
}

/// SF22: `inim`: a conversation piece by piece, a text that is sent again, and
/// what programs can call.
#[test]
fn sf22_cli() {
    let a = Alice::new(939);
    let d = a.inimd();
    let mut ids = Vec::new();
    for k in 0..5 {
        let p = json!({"to": a.bob, "text": format!("text {k}")});
        let v = d.owner().ok("send_message", p);
        ids.push(v["app_event_id"].as_str().expect("id").to_owned());
    }
    // the texts it prints, and the place it names for more
    let texts = |args: &[&str]| -> (Vec<String>, Option<String>) {
        let o = inim(&a.paths.dir, &[&["messages", &a.bob], args].concat());
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        let more = err.strip_prefix("inim: there are more: ");
        let more = more.map(|m| m.trim().to_owned());
        assert!(more.is_some() || err.is_empty(), "{err}");
        let out = said(o, 0);
        let its = out.lines().filter_map(|l| l.split_once("me: "));
        (its.map(|(_, t)| t.to_owned()).collect(), more)
    };
    let (last, more) = texts(&["--limit", "2"]);
    assert_eq!(last, ["text 3", "text 4"]);
    let more = more.expect("three more");
    let more: Vec<&str> = more.split(' ').collect();
    assert_eq!(more[0], "--before");
    let (l, _) = texts(&[&more[..], &["--limit", "2"]].concat());
    assert_eq!(l, ["text 1", "text 2"]);
    let (l, more) = texts(&["--after", more[1]]);
    assert_eq!((l, more), (vec!["text 4".to_owned()], None));
    let all = texts(&["--after", "0", "--limit", "3"]);
    assert!(all.1.is_some_and(|m| m.starts_with("--after ")));
    let both = inim(
        &a.paths.dir,
        &["messages", &a.bob, "--before", "1", "--after", "1"],
    );
    said(both, 2);

    let e = said(inim(&a.paths.dir, &["resend", &a.bob, &ids[0]]), 1);
    assert!(e.contains("nothing_failed"), "{e}");
    let e = said(inim(&a.paths.dir, &["resend", &a.bob, &"00".repeat(32)]), 1);
    assert!(e.contains("not_found"), "{e}");

    let l = said(inim(&a.paths.dir, &["describe"]), 0);
    assert!(
        METHODS
            .iter()
            .all(|m| l.contains(&format!("  {} ", m.name)))
    );
    let l = said(inim(&a.paths.dir, &["describe", "info", "send_message"]), 0);
    assert!(
        l.starts_with("info: ") && l.contains("\n\nsend_message: "),
        "{l}"
    );
    let l = said(inim(&a.paths.dir, &["--format", "json", "describe"]), 0);
    assert_eq!(
        serde_json::from_str::<Value>(&l).expect("json"),
        *document()
    );
    let e = said(inim(&a.paths.dir, &["describe", "infos"]), 1);
    assert!(e.contains("infos"), "{e}");
    d.shutdown();
}

/// SF17: a token that is none, the owner's among them, is said once, at the
/// start; one that ends later with every call, until there is another in its
/// file.
#[test]
fn sf17_tokens() {
    let a = Alice::new(934);
    let d = a.inimd();
    let rights = || json!([{"capability": "read", "conv": "all"}]);
    let token = d.agent("one", rights());
    let agents = |d: &Daemon| list_of(&d.owner().ok("agents.list", json!({}))).to_vec();
    let id = agents(&d)[0]["id"].clone();
    let file = a.token_file("t", &token);
    let start = |args: &[&str], status: i32| {
        let o = inim(&a.paths.dir, &[&["agent"], args].concat());
        assert!(o.stdout.is_empty(), "{o:?}");
        said(o, status)
    };
    let path = |p: &Path| p.to_str().expect("path").to_owned();
    assert!(start(&[], 2).contains("--token-file"));
    assert!(start(&["--token-file", "/nowhere"], 1).contains("/nowhere"));
    let owners = start(&["--token-file", &path(&d.token)], 1);
    assert!(owners.contains("not an agent's token"), "{owners}");
    let never = format!("inim-agent-v1.{}.{}", "ab".repeat(8), "cd".repeat(32));
    let e = start(&["--token-file", &path(&a.token_file("x", &never))], 1);
    assert!(e.contains("unauthorized"), "{e}");

    let mut p = Pipe::new(&a, &file, &[]);
    p.call("info", json!({}))["result"]["agent"]["name"]
        .as_str()
        .expect("it is let in");
    let end = p.call("wait_events", json!({"last": 0}))["result"].clone();
    let after = json!({"since": end["next"], "run": end["run"], "timeout_ms": 50_000});
    p.send("w", "wait_events", after);
    std::thread::sleep(S);
    let t = Instant::now();
    d.owner().ok("agents.revoke", json!({"id": id}));
    let code = |v: Value| {
        v["error"]["data"]["code"]
            .as_str()
            .unwrap_or("-")
            .to_owned()
    };
    assert_eq!(code(p.answer()), "unauthorized", "the one that waited");
    assert!(t.elapsed() < 10 * S, "{:?}", t.elapsed());
    for _ in 0..2 {
        assert_eq!(code(p.call("info", json!({}))), "unauthorized");
    }
    a.token_file("t", &inim_ipc::read_token(&d.token).expect("token"));
    let v = p.call("info", json!({}));
    assert_eq!(v["error"]["data"]["code"], "unavailable");
    let said = v["error"]["message"].as_str().expect("message");
    assert!(said.contains("not an agent's token"), "{said}");
    a.token_file("t", &d.agent("two", rights()));
    let v = p.call("info", json!({}));
    assert_eq!(v["result"]["agent"]["name"], "two");
    assert_eq!(p.ends(), (Some(0), String::new()));
    d.shutdown();
}

// ---- the whole of it -------------------------------------------------------------------

/// SF6, SF8: what the core answers, in the life of a profile: every method of
/// it, and between them every field in the table; and `describe`, whole for
/// everybody, or of some methods.
#[test]
fn sf6_sf8_the_life_of_a_profile() {
    let t = tempfile::tempdir().expect("tmp");
    let start = |name: &str| {
        let dir = t.path().join(name);
        inim_core::profile::ensure_private_dir(&dir).expect("dir");
        Daemon::start(t.path(), &inim_core::ProfilePaths::new(&dir))
    };
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut ok = |c: &mut Conn, m: &str, p: Value| -> Value {
        let v = c.ok(m, p);
        seen.append(&mut answer_fields(m, Some(&v)));
        v
    };
    let d = start("one");
    let token = inim_ipc::read_token(&d.token).expect("token");
    let mut o = Conn::open(&d.socket, &token);
    ok(&mut o, "info", json!({}));
    let key = t.path().join("key");
    ok(
        &mut o,
        "initialize",
        json!({"mode": "keyfile", "keyfile": key}),
    );
    ok(&mut o, "get_own_profile", json!({}));
    ok(&mut o, "import_identity", json!({"nsec": NSEC}));
    ok(&mut o, "get_own_profile", json!({}));
    ok(&mut o, "export_identity", json!({"confirm": true}));
    ok(&mut o, "lock", json!({}));
    ok(&mut o, "unlock", json!({}));
    d.shutdown();
    let d = start("two");
    let mut o = d.owner();
    let key = t.path().join("another");
    ok(
        &mut o,
        "initialize",
        json!({"mode": "keyfile", "keyfile": key}),
    );
    ok(&mut o, "generate_identity", json!({}));
    d.shutdown();

    // one with a conversation, and an inimd that knows two agents
    let a = Alice::new(935);
    let d = a.inimd();
    let mut o = d.owner();
    ok(&mut o, "info", json!({}));
    let rights = json!([
        {"capability": "read", "conv": a.bob, "ttl_s": 3_600},
        {"capability": "send", "conv": "own", "ask": true},
        {"capability": "search"},
    ]);
    let made = ok(
        &mut o,
        "agents.create",
        json!({"name": "one", "capabilities": rights}),
    );
    let id = made["id"].clone();
    let p = json!({"id": id, "capability": "read", "conv": "all", "ttl_s": 60});
    let g = ok(&mut o, "agents.grant", p);
    ok(&mut o, "agents.revoke", json!({"id": id, "right": g["id"]}));
    ok(&mut o, "agents.renew", json!({"id": id}));
    ok(&mut o, "agents.policy", json!({"auto_accept": false}));
    let two = ok(&mut o, "agents.create", json!({"name": "two"}));
    ok(&mut o, "agents.list", json!({"limit": 1}));
    let mut c = Conn::open(&d.socket, made["token"].as_str().expect("token"));
    ok(&mut c, "info", json!({}));
    ok(&mut o, "agents.revoke", json!({"id": two["id"]}));
    ok(&mut o, "agents.list", json!({}));
    ok(&mut o, "list_audit_log", json!({"limit": 2}));
    ok(&mut o, "list_audit_log", json!({}));
    ok(&mut o, "wait_events", json!({"last": 5}));

    // the same for the owner and for an agent, and the file in docs/api
    let whole = ok(&mut o, "describe", json!({}));
    assert_eq!(&whole, document());
    assert_eq!(c.ok("describe", json!({})), whole);
    // of some methods the same, with the shapes they use (row SF4)
    let some = json!({"methods": ["send_message", "info"]});
    let part = c.ok("describe", some);
    let named = ["send_message".to_owned(), "info".to_owned()];
    assert_eq!(part, of_methods(&named).expect("known"));
    let all = part["methods"].as_array().expect("methods");
    assert_eq!(all.len(), 2);
    for m in all {
        let l = whole["methods"].as_array().expect("methods");
        assert!(l.contains(m), "{}", m["name"]);
    }
    let v = c.call("describe", json!({"methods": ["info", "infos"]}));
    assert_eq!(v["error"]["data"]["code"], "invalid_params", "{v}");
    assert!(
        v["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("infos"))
    );

    // the greeting, of both
    let hello = |token: &str| {
        let mut c = Client::connect(&d.socket, 9 * S).expect("connect");
        c.hello(token, "test").expect("hello")
    };
    seen_too(
        &mut seen,
        "hello",
        &hello(made["token"].as_str().expect("token")),
    );
    let token = inim_ipc::read_token(&d.token).expect("token");
    seen_too(&mut seen, "hello", &hello(&token));
    let v = d.owner().ok("shutdown", json!({}));
    seen_too(&mut seen, "shutdown", &v);

    // of the node: `whole_api.rs`
    let of_node = |m: &str| {
        let core = [
            "agents.",
            "import_",
            "export_",
            "generate_",
            "get_",
            "list_",
        ];
        let named = [
            "hello",
            "describe",
            "info",
            "initialize",
            "unlock",
            "lock",
            "shutdown",
        ];
        !(core.iter().any(|c| m.starts_with(c)) || named.contains(&m) || m == "wait_events")
    };
    let known: BTreeSet<String> = METHODS
        .iter()
        .map(|m| m.name)
        .filter(|m| !of_node(m))
        .flat_map(|m| answer_fields(m, None))
        // what came of an agent takes somebody to come: `whole_api.rs`
        .filter(|f| !f.starts_with("CameOfIt."))
        .collect();
    let left: Vec<&String> = known.difference(&seen).collect();
    assert!(left.is_empty(), "nobody has seen {left:#?}");
}

fn seen_too(seen: &mut BTreeSet<String>, method: &str, v: &Value) {
    seen.append(&mut answer_fields(method, Some(v)));
}

/// NIP-19's example.
const NSEC: &str = "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5";

/// SF10: more rows than one answer has: whoever asks on has them all, once.
#[test]
fn sf10_more_than_a_page() {
    let a = Alice::new(936);
    {
        let core = open(&a.paths);
        let conn = core.for_agents().expect("db");
        conn.execute_batch(
            "WITH RECURSIVE k(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM k WHERE n < 2500)
             INSERT INTO blocklist (npub, blocked_at) SELECT randomblob(32), n FROM k;
             WITH RECURSIVE k(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM k WHERE n < 2500)
             INSERT INTO audit_log (at, actor, action, outcome) SELECT n, 'owner', 'a', 'ok' FROM k;",
        )
        .expect("rows");
    }
    let d = a.inimd();
    let v = d.owner().ok("blocklist.list", json!({}));
    assert_eq!((list_of(&v).len(), v["next"].is_null()), (1_000, false));
    let token = inim_ipc::read_token(&d.token).expect("token");
    let mut c = Client::connect(&d.socket, 60 * S).expect("connect");
    c.hello(&token, "test").expect("hello");
    let all = c
        .list("blocklist.list", &json!({}), usize::MAX)
        .expect("all");
    let once: BTreeSet<&str> = list_of(&all)
        .iter()
        .map(|n| n.as_str().expect("npub"))
        .collect();
    assert_eq!((list_of(&all).len(), once.len()), (2_500, 2_500));
    assert!(all["next"].is_null());
    // `inim` prints them all, and of the audit log as many as it was asked for
    let args = ["contacts", "blocked", "--format", "json"];
    let v: Value = serde_json::from_str(&said(inim(&a.paths.dir, &args), 0)).expect("json");
    assert_eq!(v, all);
    for n in [1, 999, 1_700] {
        let l = said(inim(&a.paths.dir, &["audit", "--limit", &n.to_string()]), 0);
        assert_eq!(l.lines().count(), n);
    }
    d.shutdown();
}

// ---- lines that are nonsense -------------------------------------------------------------

/// Numbers that look random and are the same in every run (splitmix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// What JSON is made of, and what it is not.
const SPICE: &[u8] = b"\"{}[],:0-e.\\ux\xff";

/// An answer. Its `id` is as it came: a number may be one that no reader can
/// hold.
#[derive(Deserialize)]
struct Answered {
    jsonrpc: String,
    id: Box<RawValue>,
    result: Option<Value>,
    error: Option<Value>,
}

/// SF18: whatever comes over a line, there is one answer to it, a good one or
/// an error everybody knows, and inimd goes on.
#[test]
fn sf18_any_line() {
    let a = Alice::new(937);
    let d = a.inimd();
    let mut o = d.owner();
    let sent = o.ok("send_message", json!({"to": a.bob, "text": "hello"}));
    let mut corpus: Vec<Vec<u8>> = [
        ("info", json!({})),
        ("describe", json!({"methods": ["info"]})),
        ("contacts.list", json!({"limit": 3, "after": a.bob})),
        (
            "messages.list",
            json!({"conv": a.bob, "limit": 2, "before": 7}),
        ),
        (
            "messages.get",
            json!({"conv": a.conv, "app_event_id": sent["app_event_id"]}),
        ),
        (
            "send_message",
            json!({"to": a.bob, "text": "\u{1f600} \"x\"", "idempotency_key": "k"}),
        ),
        (
            "invite.create",
            json!({"ttl_s": 600, "auto_accept": false, "name": "A"}),
        ),
        ("invite.list", json!({})),
        (
            "wait_events",
            json!({"since": 1, "timeout_ms": 0, "limit": 2}),
        ),
        ("approvals.list", json!({"settled": true})),
        (
            "agents.create",
            json!({"name": "x", "capabilities": [{"capability": "read", "conv": "all"}]}),
        ),
        ("contacts.rename", json!({"npub": a.bob, "petname": "B"})),
    ]
    .into_iter()
    .map(|(m, p)| {
        let q = json!({"jsonrpc": "2.0", "id": 7, "method": m, "params": p});
        q.to_string().into_bytes()
    })
    .collect();
    let calls = corpus.len();
    corpus.extend(LINES.iter().map(|(l, ..)| l.as_bytes().to_vec()));
    let mut r = Rng(937);
    let (mut good, mut codes) = (0, BTreeSet::new());
    for k in 0..6_000 {
        // most of them calls that were good
        let of = if r.below(4) == 0 { corpus.len() } else { calls };
        let mut line = corpus[r.below(of)].clone();
        match r.below(10) {
            0 => line = (0..r.below(80)).map(|_| r.next() as u8).collect(),
            // deep inside
            1 => {
                let (open, n) = (*b"[{".get(r.below(2)).expect("one"), r.below(3_000));
                line.truncate(r.below(line.len()));
                line.extend(vec![open; n]);
            }
            // the end of another one
            2 => {
                let other = &corpus[r.below(corpus.len())];
                line.truncate(r.below(line.len()));
                line.extend_from_slice(&other[r.below(other.len())..]);
            }
            _ => {
                for _ in 0..r.below(4) {
                    let at = r.below(line.len());
                    match r.below(4) {
                        0 if at < line.len() => line[at] ^= 1 << r.below(8),
                        1 if at < line.len() => drop(line.remove(at)),
                        2 => line.insert(at, SPICE[r.below(SPICE.len())]),
                        _ => {
                            let end = (at + r.below(9)).min(line.len());
                            let part = line[at..end].to_vec();
                            line.splice(at..at, part);
                        }
                    }
                }
            }
        }
        line.retain(|b| *b != b'\n');
        let shown = String::from_utf8_lossy(&line).into_owned();
        let id = match Request::read(&line) {
            Ok(r) => r.id,
            Err(NoCall::Wrong(id, _)) => id,
            // the one kind of line without an answer
            Err(NoCall::Notification(_)) => {
                line.extend_from_slice(b"\n[]");
                RawValue::NULL.to_owned()
            }
        };
        let answer = o
            .said(&line)
            .unwrap_or_else(|| panic!("{k}: no answer to {shown}"));
        let a: Answered = serde_json::from_str(&answer).expect("an answer");
        assert_eq!((&*a.jsonrpc, a.id.get()), ("2.0", id.get()), "{shown}");
        let Some(e) = a.error else {
            assert!(a.result.is_some(), "{answer}");
            good += 1;
            continue;
        };
        let code = e["data"]["code"].as_str().expect("code").to_owned();
        assert!(ERRORS.iter().any(|e| e.code == code), "{answer}");
        assert!(
            !["internal", "storage", "engine", "node_failed"].contains(&&*code),
            "{shown}\n{answer}"
        );
        codes.insert(code);
    }
    report(&format!(
        "SF18 of 6000 lines {good} were calls that did something, the others heard {} kinds of errors",
        codes.len()
    ));
    assert!(good > 500 && codes.len() > 5, "{good} {codes:?}");
    let v = o.ok("info", json!({}));
    assert_eq!(
        (&v["node"]["state"], &v["node"]["step_errors"]),
        (&json!("running"), &json!(0))
    );
    assert!(!d.log().contains("panicked"), "{}", d.log());
    d.shutdown();
}

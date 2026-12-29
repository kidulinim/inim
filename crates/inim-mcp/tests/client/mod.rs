//! A client of `inim-mcp`, as an AI program is one, without a library: what
//! goes over standard input and output is seen here as it is.

// each test file is a crate of its own and uses a part of this
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Longer than anything takes that comes at all.
const LONG: Duration = Duration::from_secs(90);

/// Which stream of events a message belongs to.
pub const SUBSCRIPTION: &str = "io.modelcontextprotocol/subscriptionId";

pub const NEW: &str = "2026-07-28";
pub const OLD: &str = "2025-06-18";

pub struct Mcp {
    child: Child,
    to: Option<ChildStdin>,
    from: Receiver<String>,
    errors: Option<JoinHandle<String>>,
    /// Answers that came while another was waited for.
    early: Vec<Value>,
    /// What each request says of its client since 2026-07-28.
    meta: Option<Value>,
    n: u64,
}

/// How a server ended: status, standard error, answers nobody had read.
pub struct Ended {
    pub status: Option<i32>,
    pub stderr: String,
    pub rest: Vec<Value>,
}

/// `inim-mcp`, not started yet, with none of what the environment says of
/// INIM.
pub fn command(bin: &Path, args: &[&str]) -> Command {
    assert!(bin.exists(), "run `cargo test --workspace`");
    let mut c = Command::new(bin);
    c.args(args)
        .env_remove("INIM_TOKEN_FILE")
        .env_remove("INIM_SOCKET")
        .env_remove("INIM_PROFILE");
    c
}

impl Mcp {
    /// Starts the server; nothing has been said to it yet.
    pub fn new(mut c: Command) -> Mcp {
        let c = c.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = c.stderr(Stdio::piped()).spawn().expect("inim-mcp");
        let lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
        let (say, from) = channel();
        std::thread::spawn(move || {
            for l in lines.map_while(Result::ok) {
                if say.send(l).is_err() {
                    break;
                }
            }
        });
        let mut stderr = child.stderr.take().expect("stderr");
        let errors = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = stderr.read_to_string(&mut s);
            s
        });
        Mcp {
            to: child.stdin.take(),
            child,
            from,
            errors: Some(errors),
            early: Vec::new(),
            meta: None,
            n: 0,
        }
    }

    /// Starts it and begins as clients of `version` do: the answer to
    /// `initialize` or `server/discover`.
    pub fn begin(c: Command, version: &str) -> (Mcp, Value) {
        let mut m = Mcp::new(c);
        let hello = m.hello(version);
        (m, hello)
    }

    pub fn start(c: Command) -> Mcp {
        Mcp::begin(c, NEW).0
    }

    pub fn hello(&mut self, version: &str) -> Value {
        let who = json!({"name": "a test", "version": "1"});
        if version < NEW {
            let p = json!({"protocolVersion": version, "capabilities": {}, "clientInfo": who});
            let hello = self.request("initialize", p);
            self.write(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
            return hello;
        }
        self.meta = Some(json!({
            "io.modelcontextprotocol/protocolVersion": version,
            "io.modelcontextprotocol/clientInfo": who,
            "io.modelcontextprotocol/clientCapabilities": {},
        }));
        self.request("server/discover", json!({}))
    }

    /// What a request says of this client, since 2026-07-28.
    pub fn meta(&self) -> Value {
        self.meta.clone().unwrap_or_default()
    }

    /// What came while something else was waited for.
    pub fn early(&mut self) -> &mut Vec<Value> {
        &mut self.early
    }

    pub fn write(&mut self, v: &Value) {
        self.write_line(v.to_string().as_bytes());
    }

    pub fn write_line(&mut self, line: &[u8]) {
        let to = self.to.as_mut().expect("its input is open");
        to.write_all(line).expect("write");
        to.write_all(b"\n").expect("write");
        to.flush().expect("write");
    }

    /// The next request.
    fn request_line(&mut self, method: &str, mut params: Value) -> Value {
        self.n += 1;
        if let Some(meta) = &self.meta {
            params["_meta"] = meta.clone();
        }
        json!({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params})
    }

    /// Asks and does not wait: the id of the request.
    pub fn ask(&mut self, method: &str, params: Value) -> u64 {
        let line = self.request_line(method, params);
        self.write(&line);
        self.n
    }

    pub fn ask_tool(&mut self, tool: &str, args: Value) -> u64 {
        self.ask("tools/call", json!({"name": tool, "arguments": args}))
    }

    /// The next line it says.
    pub fn next(&mut self, within: Duration) -> Option<Value> {
        match self.from.recv_timeout(within) {
            Ok(l) => Some(Mcp::message(&l)),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => panic!("it has ended"),
        }
    }

    fn message(line: &str) -> Value {
        let v: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}"));
        assert_eq!(v["jsonrpc"], "2.0", "{line}");
        v
    }

    /// The whole answer to a request.
    pub fn answer(&mut self, id: u64) -> Value {
        if let Some(i) = self.early.iter().position(|v| v["id"] == id) {
            return self.early.remove(i);
        }
        loop {
            let v = self.next(LONG).expect("an answer");
            if v["id"] == id {
                return v;
            }
            self.early.push(v);
        }
    }

    #[track_caller]
    pub fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.ask(method, params);
        let v = self.answer(id);
        assert!(v["error"].is_null(), "{method}: {v}");
        v["result"].clone()
    }

    /// The next thing it says of the stream that request `id` opened: what
    /// (`active`, `event`, …) and all that comes with it. The end of the stream
    /// is `answer`, or `refused` with the error. `None`: nothing for so long.
    pub fn hears(&mut self, id: u64, within: Duration) -> Option<(String, Value)> {
        let of = |v: &Value| v["id"] == id || v["params"]["_meta"][SUBSCRIPTION] == id;
        let end = Instant::now() + within;
        let mut v = match self.early.iter().position(of) {
            Some(i) => self.early.remove(i),
            None => loop {
                let v = self.next(end.saturating_duration_since(Instant::now()))?;
                if of(&v) {
                    break v;
                }
                self.early.push(v);
            },
        };
        let of_events = |m: &str| m.strip_prefix("notifications/events/").map(str::to_owned);
        if let Some(what) = v["method"].as_str().and_then(of_events) {
            return Some((what, v["params"].take()));
        }
        let (what, of) = match v["error"].is_null() {
            true => ("answer", "result"),
            false => ("refused", "error"),
        };
        Some((what.into(), v[of].take()))
    }

    /// The same, and it has to be `what`: what comes with it.
    #[track_caller]
    pub fn hears_of(&mut self, id: u64, what: &str) -> Value {
        let (is, v) = self.hears(id, LONG).expect("something");
        assert_eq!(is, what, "{v}");
        v
    }

    pub fn tools(&mut self) -> Vec<Value> {
        let v = self.request("tools/list", json!({}));
        assert!(v["nextCursor"].is_null());
        v["tools"].as_array().expect("tools").clone()
    }

    pub fn names(&mut self) -> Vec<String> {
        let tools = self.tools();
        let names = tools.iter().map(|t| t["name"].as_str().expect("name"));
        names.map(str::to_owned).collect()
    }

    /// What a model reads of a call, and whether it is an error. A program
    /// shows the one or the other of the two places, so both say the same.
    #[track_caller]
    pub fn read(answer: &Value) -> (bool, Value) {
        let r = &answer["result"];
        let content = r["content"].as_array().expect("content");
        assert_eq!(content.len(), 1, "{answer}");
        assert_eq!(content[0]["type"], "text");
        let text = content[0]["text"].as_str().expect("text");
        let v: Value = serde_json::from_str(text).expect("JSON");
        assert_eq!(v, r["structuredContent"]);
        (r["isError"] == true, v)
    }

    /// As [`Mcp::ask_tool`] and [`Mcp::read`] for whoever goes on when the
    /// server ends. `None`: it has, and what became of the call is not known.
    pub fn try_tool(&mut self, tool: &str, args: &Value) -> Option<(bool, Value)> {
        let line = self.request_line("tools/call", json!({"name": tool, "arguments": args}));
        let to = self.to.as_mut()?;
        writeln!(to, "{line}").and_then(|()| to.flush()).ok()?;
        loop {
            let l = match self.from.recv_timeout(LONG) {
                Err(RecvTimeoutError::Disconnected) => return None,
                l => l.expect("an answer"),
            };
            let v = Mcp::message(&l);
            if v["id"] == line["id"] {
                assert!(v["error"].is_null(), "{tool}: {v}");
                return Some(Mcp::read(&v));
            }
            self.early.push(v);
        }
    }

    #[track_caller]
    pub fn ok(&mut self, tool: &str, args: Value) -> Value {
        let id = self.ask_tool(tool, args);
        let (failed, v) = Mcp::read(&self.answer(id));
        assert!(!failed, "{tool}: {v}");
        v
    }

    /// The error a call ends with.
    #[track_caller]
    pub fn refused(&mut self, tool: &str, args: Value) -> Value {
        let id = self.ask_tool(tool, args);
        let (failed, v) = Mcp::read(&self.answer(id));
        assert!(failed, "{tool}: {v}");
        assert_eq!(v.as_object().map(serde_json::Map::len), Some(1), "{v}");
        v["error"].clone()
    }

    pub fn cancel(&mut self, id: u64) {
        let mut params = json!({"requestId": id, "reason": "a test"});
        if let Some(meta) = &self.meta {
            params["_meta"] = meta.clone();
        }
        self.write(
            &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": params}),
        );
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Kills it (SIGKILL).
    pub fn kill(&mut self) {
        self.child.kill().expect("kill");
        self.child.wait().expect("wait");
    }

    /// Ends its input.
    pub fn leave(&mut self) {
        self.to = None;
    }

    /// Ends its input and waits for its end.
    pub fn end(mut self) -> Ended {
        self.leave();
        let status = self.child.wait().expect("wait").code();
        let mut rest = std::mem::take(&mut self.early);
        while let Ok(l) = self.from.recv_timeout(LONG) {
            rest.push(serde_json::from_str(&l).expect("JSON"));
        }
        let errors = self.errors.take().expect("once");
        Ended {
            status,
            stderr: errors.join().expect("stderr"),
            rest,
        }
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        // a tracer that is root's cannot be killed: what it follows ends so
        self.leave();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

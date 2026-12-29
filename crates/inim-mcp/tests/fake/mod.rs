//! Somebody behind the socket who answers as a test wants it, or nobody.

// each test file is a crate of its own and uses a part of this
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::TempDir;

use crate::client::command;

pub const BIN: &str = env!("CARGO_BIN_EXE_inim-mcp");

/// What becomes of a call.
pub enum Reply {
    Good(Value),
    Bad(Value),
    /// A result, and the connection ends.
    Last(Value),
    /// Nothing, for ever.
    Silence,
    /// The connection ends.
    Gone,
}
pub use Reply::*;

/// The calls that came: which connection, method, parameters.
pub type Calls = Arc<Mutex<Vec<(usize, String, Value)>>>;

pub struct Fake {
    pub tmp: TempDir,
    pub calls: Calls,
    /// Connections there are.
    open: Arc<Mutex<Vec<usize>>>,
}

impl Fake {
    /// Nobody at all; the token is there.
    pub fn nobody() -> Fake {
        let f = Fake {
            tmp: tempfile::tempdir().expect("tmp"),
            calls: Calls::default(),
            open: Arc::default(),
        };
        f.token(&good_token());
        f
    }

    /// `reply` gets the method, the parameters and how many calls came before.
    pub fn new(reply: impl Fn(&str, &Value, usize) -> Reply + Send + Sync + 'static) -> Fake {
        let f = Fake::nobody();
        f.listen(reply);
        f
    }

    pub fn listen(&self, reply: impl Fn(&str, &Value, usize) -> Reply + Send + Sync + 'static) {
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

    pub fn socket(&self) -> PathBuf {
        self.tmp.path().join("inimd.sock")
    }

    pub fn file(&self) -> PathBuf {
        self.tmp.path().join("token")
    }

    pub fn token(&self, t: &str) {
        let _ = std::fs::remove_file(self.file());
        write_private(&self.file(), t);
    }

    pub fn command(&self) -> Command {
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
    pub fn methods(&self) -> Vec<String> {
        let calls = self.calls.lock().expect("lock");
        let m = calls.iter().filter(|c| c.1 != "hello").map(|c| c.1.clone());
        m.collect()
    }

    pub fn until(&self, what: &str, is: impl Fn(&Fake) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !is(self) {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn connections(&self) -> usize {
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

pub fn write_private(path: &Path, text: &str) {
    let mut o = std::fs::OpenOptions::new();
    let mut f = o.write(true).create_new(true).mode(0o600).open(path);
    let f = f.as_mut().expect("a new file");
    writeln!(f, "{text}").expect("write");
}

pub fn good_token() -> String {
    format!("inim-agent-v1.{}.{}", "ab".repeat(8), "cd".repeat(32))
}

/// `hello` for a token with these rights.
pub fn hello(rights: &[&str]) -> Reply {
    let rights: Vec<Value> = rights.iter().map(|r| json!({"capability": r})).collect();
    Good(json!({"api_version": 1, "state": "unlocked", "agent": {"rights": rights}}))
}

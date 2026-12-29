//! inimd as a process on a profile that has a conversation. Alice's profile is
//! a real one; its conversation with Bob is made on the simulated network;
//! then inimd runs on it, attached to socket paths where nothing listens. In
//! the end the simulated network carries what inimd left in the profile, and
//! Bob says what he got.

// each test file is a crate of its own and uses a part of this
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use inim_core::{Core, CoreConfig, InitRequest, InitUnlock, ProfilePaths, UnlockSecret};
pub use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_node::InviteOptions;
use inim_node::sim::SimNet;
use serde_json::{Value, json};
use tempfile::TempDir;

/// Calls that a kill has to leave without an answer, and at most how many
/// kills that may take.
const UNANSWERED: u32 = 24;
const KILLS: u32 = 120;

/// Prints a line and, when `INIM_P3_REPORT` names a file, appends it there
/// (CI keeps it as evidence: check C8 of `crates/ci/core-evidence.sh`).
pub fn report(line: &str) {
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

/// Unix milliseconds.
pub fn now_ms() -> u64 {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock");
    d.as_millis() as u64
}

// ---- a connection --------------------------------------------------------------

pub struct Conn(BufReader<UnixStream>);

impl Conn {
    pub fn open(socket: &Path, token: &str) -> Conn {
        Conn::try_open(socket, token).expect("an inimd that lets it in")
    }

    /// If there is an inimd that lets it in.
    pub fn try_open(socket: &Path, token: &str) -> Option<Conn> {
        let s = UnixStream::connect(socket).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(90)))
            .expect("timeout");
        let mut c = Conn(BufReader::new(s));
        let v = c.try_call("hello", &json!({ "token": token }))?;
        v["error"].is_null().then_some(c)
    }

    pub fn send(&mut self, method: &str, params: &Value) {
        assert!(self.sent(method, params), "write");
    }

    /// Says that it has nothing more to ask, and still listens.
    pub fn no_more(&self) {
        let end = self.0.get_ref().shutdown(Shutdown::Write);
        end.expect("shutdown");
    }

    fn sent(&mut self, method: &str, params: &Value) -> bool {
        let q = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let sent = self.0.get_mut().write_all(format!("{q}\n").as_bytes());
        sent.is_ok()
    }

    /// The whole answer; `None` when the connection ended before it.
    pub fn answer(&mut self) -> Option<Value> {
        self.line().map(|s| serde_json::from_str(&s).expect("json"))
    }

    /// The next line; `None` when the connection ended before its end.
    pub fn line(&mut self) -> Option<String> {
        let mut s = String::new();
        let _ = self.0.read_line(&mut s);
        s.ends_with('\n').then_some(s)
    }

    /// The answer to a line that is sent as it is. Of one that is too long the
    /// daemon does not take the end, so it may be gone before all is written;
    /// what it said is there all the same.
    pub fn said(&mut self, line: &[u8]) -> Option<String> {
        let w = self.0.get_mut();
        let _ = w.write_all(line).and_then(|()| w.write_all(b"\n"));
        self.line()
    }

    /// The answer; `None` when the connection ended.
    pub fn try_call(&mut self, method: &str, params: &Value) -> Option<Value> {
        self.sent(method, params).then(|| self.answer())?
    }

    pub fn call(&mut self, method: &str, params: Value) -> Value {
        self.send(method, &params);
        self.answer()
            .unwrap_or_else(|| panic!("{method}: no answer"))
    }

    #[track_caller]
    pub fn ok(&mut self, method: &str, params: Value) -> Value {
        let v = self.call(method, params);
        assert!(v["error"].is_null(), "{method}: {v}");
        v["result"].clone()
    }

    /// All rows of a list, page after page; `way`: the parameter that goes on
    /// with what an answer calls `next`.
    #[track_caller]
    pub fn rows(&mut self, method: &str, mut params: Value, way: &str) -> Vec<Value> {
        let mut all = Vec::new();
        loop {
            let v = self.ok(method, params.clone());
            all.extend_from_slice(inim_ipc::list_of(&v));
            if v["next"].is_null() {
                return all;
            }
            params[way] = v["next"].clone();
        }
    }
}

// ---- Alice ---------------------------------------------------------------------

pub struct Alice {
    pub net: SimNet,
    pub tmp: TempDir,
    pub paths: ProfilePaths,
    pub bob: String,
    /// The conversation with Bob.
    pub conv: String,
}

impl Alice {
    pub fn new(seed: u64) -> Alice {
        let tmp = tempfile::tempdir().expect("tmp");
        let paths = new_profile(tmp.path(), "p");
        let keys = open(&paths).node_keys().expect("keys");
        let mut net = SimNet::unpaired(&["alice", "bob"], seed).expect("net");
        net.crash(0);
        // what the node does here is not told: the log is inimd's
        net.nodes[0].keeps_all = false;
        let o = &mut net.nodes[0].opts;
        o.event_row = None;
        (o.inim_db, o.engine_db) = (paths.db(), paths.engine_db());
        (o.root, o.nostr_secret) = (keys.root.clone(), keys.nostr_secret.clone());
        net.nodes[0].npub = inim_wire::contact::npub_of(keys.nostr_secret.expose()).expect("npub");
        net.start(0).expect("alice");
        net.run_for(60_000).expect("run");
        let invitation = InviteOptions {
            lifetime_s: 600,
            auto_accept: true,
            name: None,
        };
        let (_, uri) = net
            .call("alice", |n, now| n.create_invitation(&invitation, now))
            .expect("invitation");
        net.call("bob", |n, now| n.use_invitation(&uri, None, None, now))
            .expect("request");
        net.run_for(120_000).expect("run");
        let conv = {
            let bob = net.npub("bob");
            let g = net.n("alice").conversation_with(&bob).expect("look");
            hex::encode(g.expect("a conversation"))
        };
        net.crash(0);
        let bob = inim_core::identity::npub_bech32(&net.npub("bob")).expect("npub");
        Alice {
            net,
            tmp,
            paths,
            bob,
            conv,
        }
    }

    /// A text of hers that left for Bob, who was away: its id.
    pub fn left(&mut self, text: &str) -> String {
        let g = hex::decode(&self.conv).expect("hex");
        self.net.crash(1);
        self.net.start(0).expect("alice");
        let id = self
            .net
            .call("alice", |n, now| n.send_text(&g, text, now / 1000, now))
            .expect("send");
        self.net.run_for(5_000).expect("run");
        self.net.crash(0);
        self.net.start(1).expect("bob");
        id
    }

    /// inimd on her profile; its node runs, and the log of events says so: that
    /// comes a moment after `info` does.
    pub fn inimd(&self) -> Daemon {
        self.runs(None)
    }

    /// The same with a router of its own, which is this program.
    pub fn inimd_with(&self, router: &Path) -> Daemon {
        self.runs(Some(router))
    }

    fn runs(&self, router: Option<&Path>) -> Daemon {
        let before = now_ms();
        let d = Daemon::start_with(self.tmp.path(), &self.paths, router);
        let mut o = d.owner();
        let deadline = Instant::now() + Duration::from_secs(60);
        let told = |o: &mut Conn| {
            let v = o.ok("wait_events", json!({"last": 20}));
            let mut all = v["events"].as_array().expect("events").iter();
            all.any(|e| e["type"] == "node.started" && e["at"].as_u64() >= Some(before))
        };
        while o.ok("info", json!({}))["node"]["state"] != "running" || !told(&mut o) {
            assert!(Instant::now() < deadline, "no node:\n{}", d.log());
            std::thread::sleep(Duration::from_millis(5));
        }
        d
    }

    /// inimd on her profile.
    pub fn starts(&self) -> Daemon {
        Daemon::start(self.tmp.path(), &self.paths)
    }

    /// Bob writes these while her node runs in the simulated network: the ids
    /// of the messages she has now.
    pub fn hears(&mut self, texts: &[String]) -> Vec<String> {
        let conv = hex::decode(&self.conv).expect("hex");
        self.net.start(0).expect("alice");
        for text in texts {
            self.net
                .call("bob", |n, now| {
                    let (by, at) = (hex::encode(n.npub()), now / 1_000);
                    let text = MarmotAppEvent::new(by, at, 9, vec![], text.clone());
                    n.send_app_event(&conv, &text, now).map(|_| ())
                })
                .expect("sent");
            self.net.run_for(60_000).expect("run");
        }
        self.net.crash(0);
        let core = open(&self.paths);
        let conn = core.for_agents().expect("db");
        let mut st = conn
            .prepare("SELECT app_event_id FROM messages WHERE direction = 'in' AND kind = 9 ORDER BY seq")
            .expect("prepare");
        let rows = st.query_map([], |r| r.get(0)).expect("rows");
        let ids: Vec<String> = rows.map(|r| r.expect("id")).collect();
        assert_eq!(ids.len(), texts.len());
        ids
    }

    /// What her inimd writes down when these messages come; none runs now.
    pub fn come<'a>(&self, ids: impl IntoIterator<Item = &'a String>) {
        let core = open(&self.paths);
        let conn = core.for_agents().expect("db");
        for id in ids {
            let e = json!({"group": self.conv, "author": self.bob, "app_event_id": id, "kind": 9});
            inim_core::events::write(conn, now_ms(), ("message", &e.to_string())).expect("event");
        }
    }

    pub fn token_file(&self, name: &str, token: &str) -> PathBuf {
        token_file(self.tmp.path(), name, token)
    }

    /// So many texts for Bob that those after them wait here.
    pub fn pile(&self, d: &Daemon) -> Vec<String> {
        let mut o = d.owner();
        (0..inim_node::ORDER_WINDOW + 6)
            .map(|k| {
                let text = format!("p{k:03}");
                o.ok("send_message", json!({"to": self.bob, "text": text}));
                text
            })
            .collect()
    }

    /// The texts Bob has once the network has carried everything.
    pub fn bobs(&mut self) -> Vec<String> {
        // not before what inimd did by the machine's clock
        self.net.run_until(now_ms()).expect("run");
        self.net.start(0).expect("alice");
        assert!(self.net.settle(7_200_000).expect("run"), "not settled");
        let g = hex::decode(&self.conv).expect("hex");
        let rows = self.net.n("bob").db().messages(&g).expect("messages");
        let mut got: Vec<String> = rows
            .iter()
            .filter(|m| m.kind == 9)
            .map(|m| MarmotAppEvent::decode(&m.payload).expect("event").content)
            .collect();
        got.sort();
        got
    }
}

/// A new file with a token, in place of the one there was.
pub fn token_file(dir: &Path, name: &str, token: &str) -> PathBuf {
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    let mut f = std::fs::OpenOptions::new();
    let f = f.write(true).create_new(true).mode(0o600).open(&path);
    writeln!(f.expect("token file"), "{token}").expect("token");
    path
}

/// A new profile `name` with a key file and an identity.
pub fn new_profile(tmp: &Path, name: &str) -> ProfilePaths {
    let dir = tmp.join(name);
    inim_core::profile::ensure_private_dir(&dir).expect("dir");
    let paths = ProfilePaths::new(&dir);
    let mut core = Core::open(paths.clone(), CoreConfig::default()).expect("open");
    core.initialize(InitRequest {
        unlock: InitUnlock::KeyFile(tmp.join(format!("{name}.key"))),
        lock_timeout_s: None,
    })
    .expect("initialize");
    core.generate_identity().expect("identity");
    paths
}

/// The core of a profile that no inimd runs on.
pub fn open(paths: &ProfilePaths) -> Core {
    let mut core = Core::open(paths.clone(), CoreConfig::default()).expect("open");
    core.unlock(UnlockSecret::KeyFileFromHeader)
        .expect("unlock");
    core
}

// ---- inimd ---------------------------------------------------------------------

pub struct Daemon {
    pub child: Child,
    pub socket: PathBuf,
    pub token: PathBuf,
    log: PathBuf,
}

impl Daemon {
    /// inimd on a profile, once it answers.
    pub fn start(tmp: &Path, paths: &ProfilePaths) -> Daemon {
        Daemon::start_with(tmp, paths, None)
    }

    /// `router`: the program it runs as its router; else there is none.
    fn start_with(tmp: &Path, paths: &ProfilePaths, router: Option<&Path>) -> Daemon {
        let log = tmp.join("log");
        let f = std::fs::File::create(&log).expect("log");
        let mut inimd = Command::new(env!("CARGO_BIN_EXE_inimd"));
        inimd.arg("--profile").arg(&paths.dir);
        match router {
            Some(r) => inimd.arg("--router").arg(r).args(["--test-net", "77"]),
            None => inimd
                .arg("--router-i2cp")
                .arg(tmp.join("none-i2cp.sock"))
                .arg("--router-control")
                .arg(tmp.join("none-ctl.sock")),
        };
        let child = inimd
            .stdin(Stdio::null())
            .stdout(f.try_clone().expect("dup"))
            .stderr(f)
            .spawn()
            .expect("spawn inimd");
        let d = Daemon {
            child,
            socket: paths.socket(),
            token: paths.token(),
            log,
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while !d.log().contains("inimd ready") {
            assert!(Instant::now() < deadline, "not ready:\n{}", d.log());
            std::thread::sleep(Duration::from_millis(5));
        }
        d
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    pub fn owner(&self) -> Conn {
        let t = inim_ipc::read_token(&self.token).expect("token");
        Conn::open(&self.socket, &t)
    }

    /// The token of a new agent.
    pub fn agent(&self, name: &str, rights: Value) -> String {
        let t = self.owner().ok(
            "agents.create",
            json!({"name": name, "sends_per_min": 600, "capabilities": rights}),
        );
        t["token"].as_str().expect("token").to_owned()
    }

    /// Makes the call as whoever `token` is of, or as the owner, and kills
    /// inimd (SIGKILL) `after` that long. The answer, if there was one.
    pub fn killed(
        mut self,
        token: Option<&str>,
        method: &str,
        params: &Value,
        after: Duration,
    ) -> Option<Value> {
        let mut c = match token {
            Some(t) => Conn::open(&self.socket, t),
            None => self.owner(),
        };
        c.send(method, params);
        std::thread::sleep(after);
        self.child.kill().expect("kill");
        self.child.wait().expect("wait");
        c.answer().map(|a| {
            assert!(a["error"].is_null(), "{method}: {a}");
            a["result"].clone()
        })
    }

    /// Ends it as its owner does.
    pub fn shutdown(mut self) {
        assert!(self.most_mb() < MOST_MB, "{} MB of memory", self.most_mb());
        self.owner().ok("shutdown", json!({}));
        assert!(self.child.wait().expect("wait").success(), "{}", self.log());
    }
}

/// The most memory an inimd of these tests may have had. It takes 30 MB, and 64
/// more when it makes a key of a passphrase.
const MOST_MB: u64 = 400;

impl Daemon {
    /// The most memory it has had; 0 when it has ended.
    fn most_mb(&self) -> u64 {
        let s = std::fs::read_to_string(format!("/proc/{}/status", self.child.id()));
        let kb = s.unwrap_or_default().lines().find_map(|l| {
            let l = l.strip_prefix("VmHWM:")?.trim().strip_suffix(" kB")?;
            l.parse::<u64>().ok()
        });
        kb.unwrap_or(0) / 1024
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let most = self.most_mb();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if !std::thread::panicking() {
            assert!(most < MOST_MB, "{most} MB of memory");
        }
    }
}

/// When inimd is killed: each time a bit later in the call, over the time it
/// takes and a bit. How long that is on a busy machine shows as it goes.
pub struct Kills {
    pub took: Duration,
    pub done: u32,
    pub unanswered: u32,
}

impl Kills {
    /// `took`: what some calls took.
    pub fn new(mut took: Vec<Duration>) -> Kills {
        took.sort();
        Kills {
            took: took[took.len() / 2],
            done: 0,
            unanswered: 0,
        }
    }

    /// The next one, until enough calls had no answer.
    pub fn next(&self) -> Option<Duration> {
        assert!(self.done < KILLS, "{} without an answer", self.unanswered);
        let step = self.done % UNANSWERED;
        (self.unanswered < UNANSWERED).then(|| self.took * step * 5 / 4 / UNANSWERED)
    }

    pub fn was(&mut self, answered: bool) {
        self.done += 1;
        if answered {
            self.took = self.took * 9 / 10;
        } else {
            self.unanswered += 1;
            self.took = self.took * 21 / 20;
        }
    }
}

// ---- inim ----------------------------------------------------------------------

/// A program of ours, beside `inimd`.
pub fn program(name: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_BIN_EXE_inimd")).with_file_name(name);
    assert!(p.exists(), "run `cargo test --workspace`");
    p
}

/// `inim` on a profile, not started yet.
pub fn inim_with(profile: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(program("inim"));
    c.arg("--profile")
        .arg(profile)
        .args(args)
        .env_remove("INIM_TOKEN_FILE")
        .env_remove("INIM_SOCKET")
        .stdin(Stdio::null());
    c
}

pub fn inim(profile: &Path, args: &[&str]) -> Output {
    inim_with(profile, args).output().expect("inim")
}

/// What it printed, if it ended with `status`.
#[track_caller]
pub fn said(o: Output, status: i32) -> String {
    let t = |b: &[u8]| String::from_utf8_lossy(b).trim().to_owned();
    let (out, err) = (t(&o.stdout), t(&o.stderr));
    assert_eq!(o.status.code(), Some(status), "{out}\n{err}");
    if status == 0 { out } else { err }
}

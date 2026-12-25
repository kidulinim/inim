//! Texts at inimd as a process (Phase 6 patch P6.2a, ADR-015 §11): rows ON3,
//! ON8 and ON12 of docs/plans/p6-test-matrix.md.
//!
//! Alice's profile is a real one. Its conversation with Bob is made on the
//! simulated network; then inimd runs on it, attached to socket paths where
//! nothing listens; in the end the simulated network carries what inimd left
//! in the profile, and Bob says what he got.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use inim_core::{Core, CoreConfig, InitRequest, InitUnlock, ProfilePaths};
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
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

struct Conn(BufReader<UnixStream>);

impl Conn {
    fn open(socket: &Path, token: &str) -> Conn {
        let s = UnixStream::connect(socket).expect("connect");
        s.set_read_timeout(Some(Duration::from_secs(90)))
            .expect("timeout");
        let mut c = Conn(BufReader::new(s));
        c.ok("hello", json!({ "token": token }));
        c
    }

    fn send(&mut self, method: &str, params: &Value) {
        let q = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let sent = self.0.get_mut().write_all(format!("{q}\n").as_bytes());
        sent.expect("write");
    }

    /// The whole answer; `None` when the connection ended before it.
    fn answer(&mut self) -> Option<Value> {
        let mut s = String::new();
        let _ = self.0.read_line(&mut s);
        s.ends_with('\n')
            .then(|| serde_json::from_str(&s).expect("json"))
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        self.send(method, &params);
        self.answer()
            .unwrap_or_else(|| panic!("{method}: no answer"))
    }

    fn ok(&mut self, method: &str, params: Value) -> Value {
        let v = self.call(method, params);
        assert!(v["error"].is_null(), "{method}: {v}");
        v["result"].clone()
    }
}

// ---- Alice ---------------------------------------------------------------------

struct Alice {
    net: SimNet,
    tmp: TempDir,
    paths: ProfilePaths,
    bob: String,
    /// The conversation with Bob.
    conv: String,
}

impl Alice {
    fn new(seed: u64) -> Alice {
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = tmp.path().join("p");
        inim_core::profile::ensure_private_dir(&dir).expect("dir");
        let paths = ProfilePaths::new(&dir);
        let keys = {
            let mut core = Core::open(paths.clone(), CoreConfig::default()).expect("open");
            core.initialize(InitRequest {
                unlock: InitUnlock::KeyFile(tmp.path().join("p.key")),
                lock_timeout_s: None,
            })
            .expect("initialize");
            core.generate_identity().expect("identity");
            core.node_keys().expect("keys")
        };
        let mut net = SimNet::unpaired(&["alice", "bob"], seed).expect("net");
        net.crash(0);
        let o = &mut net.nodes[0].opts;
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
        net.crash(0);
        let bob = inim_core::identity::npub_bech32(&net.npub("bob")).expect("npub");
        let mut a = Alice {
            net,
            tmp,
            paths,
            bob,
            conv: String::new(),
        };
        let l = a.inimd().owner().ok("contacts.list", json!({}));
        a.conv = l[0]["conversations"][0].as_str().expect("one").to_owned();
        a
    }

    /// inimd on her profile; its node runs.
    fn inimd(&self) -> Daemon {
        let tmp = self.tmp.path();
        let log = tmp.join("log");
        let f = std::fs::File::create(&log).expect("log");
        let child = Command::new(env!("CARGO_BIN_EXE_inimd"))
            .arg("--profile")
            .arg(&self.paths.dir)
            .arg("--router-i2cp")
            .arg(tmp.join("none-i2cp.sock"))
            .arg("--router-control")
            .arg(tmp.join("none-ctl.sock"))
            .stdin(Stdio::null())
            .stdout(f.try_clone().expect("dup"))
            .stderr(f)
            .spawn()
            .expect("spawn inimd");
        let d = Daemon {
            child,
            socket: self.paths.socket(),
            token: self.paths.token(),
        };
        let read = || std::fs::read_to_string(&log).unwrap_or_default();
        let wait = |what: &str, mut there: Box<dyn FnMut() -> bool + '_>| {
            let deadline = Instant::now() + Duration::from_secs(60);
            while !there() {
                assert!(Instant::now() < deadline, "{what}:\n{}", read());
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait("not ready", Box::new(|| read().contains("inimd ready")));
        let mut o = d.owner();
        wait(
            "no node",
            Box::new(|| o.ok("info", json!({}))["node"]["state"] == "running"),
        );
        d
    }

    /// So many texts for Bob that those after them wait here.
    fn pile(&self, d: &Daemon) -> Vec<String> {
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
    fn bobs(&mut self) -> Vec<String> {
        // not before what inimd did by the machine's clock
        let d = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock");
        self.net.run_until(d.as_millis() as u64).expect("run");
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

// ---- inimd ---------------------------------------------------------------------

struct Daemon {
    child: Child,
    socket: PathBuf,
    token: PathBuf,
}

impl Daemon {
    fn owner(&self) -> Conn {
        let t = inim_ipc::read_token(&self.token).expect("token");
        Conn::open(&self.socket, &t)
    }

    /// Makes the call as whoever `token` is of, or as the owner, and kills
    /// inimd (SIGKILL) `after` that long. The answer, if there was one.
    fn killed(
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
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// When inimd is killed: each time a bit later in the call, over the time it
/// takes and a bit. How long that is on a busy machine shows as it goes.
struct Kills {
    took: Duration,
    done: u32,
    unanswered: u32,
}

impl Kills {
    /// `took`: what some calls took.
    fn new(mut took: Vec<Duration>) -> Kills {
        took.sort();
        Kills {
            took: took[took.len() / 2],
            done: 0,
            unanswered: 0,
        }
    }

    /// The next one, until enough calls had no answer.
    fn next(&self) -> Option<Duration> {
        assert!(self.done < KILLS, "{} without an answer", self.unanswered);
        let step = self.done % UNANSWERED;
        (self.unanswered < UNANSWERED).then(|| self.took * step * 5 / 4 / UNANSWERED)
    }

    fn was(&mut self, answered: bool) {
        self.done += 1;
        if answered {
            self.took = self.took * 9 / 10;
        } else {
            self.unanswered += 1;
            self.took = self.took * 21 / 20;
        }
    }
}

/// ON3: inimd is killed while it sends, each time a bit later; the call is
/// made again until it is answered. Nothing is lost, and nothing is there
/// twice, at neither end.
#[test]
fn on3_killed_while_sending() {
    let mut a = Alice::new(631);
    let agent = {
        let d = a.inimd();
        let t = d.owner().ok(
            "agents.create",
            json!({"name": "a", "sends_per_min": 600,
                   "capabilities": [{"capability": "send", "conv": a.bob}]}),
        );
        t["token"].as_str().expect("token").to_owned()
    };
    let call = |k: u32| json!({"to": a.bob, "text": format!("t{k:03}"), "idempotency_key": format!("k{k}")});
    let mut d = a.inimd();
    let took: Vec<Duration> = (1_000..1_007)
        .map(|k| {
            let mut o = d.owner();
            let began = Instant::now();
            o.ok("send_message", call(k));
            began.elapsed()
        })
        .collect();
    let mut kills = Kills::new(took);
    let mut stored = 0;
    let mut ids = BTreeSet::new();
    let mut agents = BTreeSet::new();
    let mut withdrawn = Vec::new();
    while let Some(after) = kills.next() {
        let k = kills.done;
        let by = (k % 2 == 1).then_some(agent.as_str());
        let first = d.killed(by, "send_message", &call(k), after);
        d = a.inimd();
        let mut c = match by {
            Some(t) => Conn::open(&d.socket, t),
            None => d.owner(),
        };
        let r = c.ok("send_message", call(k));
        match &first {
            Some(f) => {
                assert_eq!(f["repeated"], false);
                assert_eq!(f["app_event_id"], r["app_event_id"]);
                assert_eq!(r["repeated"], true);
            }
            None => stored += u32::from(r["repeated"] == true),
        }
        kills.was(first.is_some());
        let id = r["app_event_id"].as_str().expect("id").to_owned();
        if by.is_some() {
            agents.insert(id.clone());
        }
        assert!(ids.insert(id));
        // whose text it is was not lost either
        if k % 8 == 7 {
            let p = json!({"conv": a.bob, "app_event_id": r["app_event_id"]});
            let w = c.ok("messages.withdraw", p);
            assert_eq!(w["state"], "withdrawn", "{w}");
            withdrawn.push((k, w["gone"] == true));
        }
    }
    let texts = |without: &dyn Fn(u32) -> bool| -> Vec<String> {
        let mut t: Vec<String> = (0..kills.done)
            .filter(|k| !without(*k))
            .chain(1_000..1_007)
            .map(|k| format!("t{k:03}"))
            .collect();
        t.sort();
        t
    };
    let p = json!({"conv": a.bob, "limit": 1000, "service": false});
    let l = d.owner().ok("messages.list", p);
    let mut hers: Vec<String> = l["messages"]
        .as_array()
        .expect("list")
        .iter()
        .map(|m| m["text"].as_str().expect("text").to_owned())
        .collect();
    hers.sort();
    // whatever was cut off, the audit log names each text of the agent
    let l = d.owner().ok("list_audit_log", json!({"limit": 1000}));
    let named: BTreeSet<String> = l
        .as_array()
        .expect("list")
        .iter()
        .filter(|r| r["action"] == "send_message" && r["outcome"] == "ok")
        .map(|r| serde_json::from_str(r["detail"].as_str().expect("detail")).expect("json"))
        .map(|d: Value| d["message"].as_str().expect("message").to_owned())
        .collect();
    assert_eq!(named, agents);
    // what may have left stays in her list, as withdrawn
    let gone = texts(&|k| withdrawn.contains(&(k, true)));
    assert_eq!(hers, gone, "Alice");
    drop(d);
    let bobs = texts(&|k| k % 8 == 7);
    assert_eq!(a.bobs(), bobs, "Bob");
    report(&format!(
        "ON3 inimd killed {} times while it sent (a call takes about {} ms): {} calls \
         without an answer, {stored} of these texts were stored; at both ends each text is \
         there once",
        kills.done,
        kills.took.as_millis(),
        kills.unanswered
    ));
}

/// ON8: inimd is killed while it takes back a text that has not left.
/// Whatever it got to, the key of the text sends nothing any more, and Bob
/// gets none of them.
#[test]
fn on8_killed_while_taking_back() {
    let mut a = Alice::new(681);
    let send = |k: u32| json!({"to": a.bob, "text": format!("t{k:03}"), "idempotency_key": format!("k{k}")});
    let back = |id: &Value| json!({"conv": a.bob, "app_event_id": id});
    let mut d = a.inimd();
    let mut want = a.pile(&d);
    let took: Vec<Duration> = (1_000..1_007)
        .map(|k| {
            let mut o = d.owner();
            let s = o.ok("send_message", send(k));
            let began = Instant::now();
            assert_eq!(
                o.ok("messages.withdraw", back(&s["app_event_id"]))["gone"],
                true
            );
            began.elapsed()
        })
        .collect();
    let mut kills = Kills::new(took);
    let mut gone = 0;
    while let Some(after) = kills.next() {
        let k = kills.done;
        let id = d.owner().ok("send_message", send(k))["app_event_id"].clone();
        let first = d.killed(None, "messages.withdraw", &back(&id), after);
        d = a.inimd();
        let mut o = d.owner();
        let r = o.ok("send_message", send(k));
        assert_eq!((&r["app_event_id"], &r["repeated"]), (&id, &json!(true)));
        let state = r["state"].as_str().expect("state");
        match &first {
            Some(f) => assert_eq!((&f["gone"], state), (&json!(true), "withdrawn")),
            None => gone += u32::from(state == "withdrawn"),
        }
        kills.was(first.is_some());
        if state != "withdrawn" {
            assert_eq!(state, "queued");
            let w = o.ok("messages.withdraw", back(&id));
            assert_eq!(w["gone"], true, "{w}");
        }
        let w = o.call("messages.withdraw", back(&id));
        assert_eq!(w["error"]["data"]["code"], "not_found", "{w}");
    }
    d.owner().ok("send_message", send(2_000));
    drop(d);
    want.push("t2000".to_owned());
    assert_eq!(a.bobs(), want);
    report(&format!(
        "ON8 inimd killed {} times while it took a text back (a call takes about {} ms): \
         {} calls without an answer, {gone} of these texts were gone; none was sent",
        kills.done,
        kills.took.as_millis(),
        kills.unanswered
    ));
}

// ---- inim ----------------------------------------------------------------------

fn inim(profile: &Path, args: &[&str]) -> Output {
    let inim = Path::new(env!("CARGO_BIN_EXE_inimd")).with_file_name("inim");
    assert!(inim.exists(), "run `cargo test --workspace`");
    Command::new(inim)
        .arg("--profile")
        .arg(profile)
        .args(args)
        .env_remove("INIM_TOKEN_FILE")
        .env_remove("INIM_SOCKET")
        .stdin(Stdio::null())
        .output()
        .expect("inim")
}

/// What it printed, if it ended with `status`.
#[track_caller]
fn said(o: Output, status: i32) -> String {
    let t = |b: &[u8]| String::from_utf8_lossy(b).trim().to_owned();
    let (out, err) = (t(&o.stdout), t(&o.stderr));
    assert_eq!(o.status.code(), Some(status), "{out}\n{err}");
    if status == 0 { out } else { err }
}

/// ON12: `inim send` with a key and without, `inim messages --ids`,
/// `inim withdraw`.
#[test]
fn on12_cli() {
    let a = Alice::new(121);
    let d = a.inimd();
    let (dir, bob) = (a.paths.dir.as_path(), a.bob.as_str());
    let ok = |args: &[&str]| said(inim(dir, args), 0);
    let send = ["send", "--to", bob, "--text", "hello"];
    let keyed = [&send[..], &["--idempotency-key", "k 1"]].concat();
    let id = |s: &str| s.split(' ').next().expect("id").to_owned();
    let (one, two) = (ok(&send), ok(&send));
    assert!(one.ends_with("(queued)") && two.ends_with("(queued)"));
    assert_ne!(id(&one), id(&two), "two commands are two messages");
    let (three, again) = (ok(&keyed), ok(&keyed));
    assert!(three.ends_with("(queued)"), "{three}");
    assert_eq!(id(&again), id(&three));
    assert!(again.contains(" (sent before, "), "{again}");
    let json: Value =
        serde_json::from_str(&ok(&[&keyed[..], &["--format", "json"]].concat())).expect("json");
    assert_eq!(
        (&json["app_event_id"], &json["repeated"]),
        (&json!(id(&three)), &json!(true))
    );
    let other = ["send", "--to", &a.conv, "--text", "x"];
    let e = said(inim(dir, &[&other[..], &keyed[5..]].concat()), 1);
    assert!(e.contains("another text"), "{e}");

    let l = ok(&["messages", bob, "--ids"]);
    for m in [&one, &two, &three] {
        assert_eq!(l.matches(&id(m)).count(), 1, "{l}");
    }
    assert!(!ok(&["messages", bob]).contains(&id(&one)));

    // the first one went out at once: inimd cannot know that nobody took it
    let w = ok(&["withdraw", bob, &id(&one)]);
    assert_eq!(w, format!("it goes to nobody any more\nmay have it: {bob}"));
    // and these wait
    a.pile(&d);
    for conv in [bob, &a.conv] {
        let late = id(&ok(&send));
        let args = ["withdraw", conv, &late];
        if conv == bob {
            assert_eq!(ok(&args), "taken back: nobody has it, and nobody will");
        } else {
            let w = ok(&[&args[..], &["--format", "json"]].concat());
            let w: Value = serde_json::from_str(&w).expect("json");
            assert_eq!(
                (&w["gone"], &w["app_event_id"]),
                (&json!(true), &json!(late))
            );
        }
        let e = said(inim(dir, &args), 1);
        assert!(e.contains("no such message"), "{e}");
        let l = ok(&["messages", bob, "--ids", "--limit", "500"]);
        assert!(!l.contains(&late), "{l}");
    }
}

/// ON12: `inim send` names the key it used when the text may have gone, and
/// only then.
#[test]
fn on12_no_answer() {
    let t = tempfile::tempdir().expect("tmp");
    let dir = t.path().join("p");
    inim_core::profile::ensure_private_dir(&dir).expect("dir");
    let paths = ProfilePaths::new(&dir);
    inim_ipc::write_token(&paths.token()).expect("token");
    let l = UnixListener::bind(paths.socket()).expect("socket");
    // an inimd that answers a text with this error, or dies when it has it
    let errors = [None, Some("node_failed"), Some("storage"), Some("refused")];
    let inimd = std::thread::spawn(move || {
        errors.map(|error| {
            let (s, _) = l.accept().expect("accept");
            let mut r = BufReader::new(s);
            let mut next = |answer: Option<Value>| {
                let mut q = String::new();
                r.read_line(&mut q).expect("read");
                let q: Value = serde_json::from_str(&q).expect("json");
                if let Some(mut a) = answer {
                    a["jsonrpc"] = json!("2.0");
                    a["id"] = q["id"].clone();
                    writeln!(r.get_mut(), "{a}").expect("write");
                }
                q
            };
            next(Some(json!({"result": {}})));
            let e = |c| json!({"error": {"code": 1, "message": c, "data": {"code": c}}});
            next(error.map(e))
        })
    });
    let said: Vec<String> = errors
        .iter()
        .map(|_| said(inim(&dir, &["send", "--to", "x", "--text", "hello"]), 1))
        .collect();
    let asked = inimd.join().expect("asked");
    for ((error, said), q) in errors.iter().zip(said).zip(asked) {
        let key = q["params"]["idempotency_key"].as_str().expect("key");
        assert_eq!(key.len(), 32);
        assert_eq!(
            said.contains(&format!("--idempotency-key {key}")),
            *error != Some("refused"),
            "{error:?}: {said}"
        );
        assert!(said.contains(error.unwrap_or("closed the connection")));
    }
}

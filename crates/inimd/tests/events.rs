//! Events at inimd as a process (Phase 6 patch P6.2b, ADR-015 §10): rows EL1,
//! EL2, EL8, EL10, EL12 and EL14 of docs/plans/p6-test-matrix.md, on the
//! profile of `alice`.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread::{JoinHandle, sleep};
use std::time::{Duration, Instant};

use inim_core::ProfilePaths;
use serde_json::{Value, json};

mod alice;
use alice::*;

const S: Duration = Duration::from_secs(1);

/// Somebody Alice never met.
fn nobody(k: u8) -> String {
    let npub = inim_wire::contact::npub_of(&[k; 32]).expect("npub");
    inim_core::identity::npub_bech32(&npub).expect("npub")
}

/// Alice looks for somebody and gives up: one event.
fn gives_up(o: &mut Conn, k: u8) {
    let s = o.ok("search.start", json!({"npub": nobody(k)}));
    o.ok("search.withdraw", json!({"id": s["id"]}));
}

fn kinds(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .map(|e| e["type"].as_str().expect("type"))
        .collect()
}

fn events(v: &Value) -> &[Value] {
    v["events"].as_array().expect("events")
}

#[track_caller]
fn code(v: &Value) -> &str {
    v["error"]["data"]["code"]
        .as_str()
        .unwrap_or_else(|| panic!("no error: {v}"))
}

/// The log from its first event on.
fn all(c: &mut Conn) -> Vec<Value> {
    let mut p = Program::default();
    p.goes_on(c);
    p.heard
}

fn end(c: &mut Conn) -> u64 {
    let v = c.ok("wait_events", json!({"last": 0}));
    assert_eq!(events(&v).len(), 0);
    v["next"].as_u64().expect("next")
}

/// A program: all it keeps is `run` and `next` of its last answer.
#[derive(Default)]
struct Program {
    run: Value,
    next: u64,
    heard: Vec<Value>,
}

impl Program {
    fn asks(&self, timeout_ms: u64) -> Value {
        json!({"run": self.run, "since": self.next, "timeout_ms": timeout_ms})
    }

    /// Keeps what an answer says.
    fn takes(&mut self, v: &Value) {
        assert_eq!(
            (&v["reset"], &v["gap"]),
            (&json!(false), &json!(false)),
            "{v}"
        );
        assert!(self.run.is_null() || self.run == v["run"], "{v}");
        self.run = v["run"].clone();
        for e in events(v) {
            let id = e["id"].as_u64().expect("id");
            assert!(id > self.next, "{id} after {}", self.next);
            self.next = id;
            self.heard.push(e.clone());
        }
        let next = v["next"].as_u64().expect("next");
        assert!(next >= self.next);
        self.next = next;
    }

    /// Hears whatever there is now. What is new.
    fn goes_on(&mut self, c: &mut Conn) -> &[Value] {
        let from = self.heard.len();
        loop {
            let v = c.ok("wait_events", self.asks(0));
            self.takes(&v);
            if events(&v).is_empty() {
                return &self.heard[from..];
            }
        }
    }

    /// The same, and waits for one of `kind`.
    fn until(&mut self, c: &mut Conn, kind: &str) -> &[Value] {
        let (from, t) = (self.heard.len(), Instant::now());
        while !self.heard[from..].iter().any(|e| e["type"] == kind) {
            assert!(t.elapsed() < 60 * S, "no {kind}: {:?}", &self.heard[from..]);
            let v = c.ok("wait_events", self.asks(5_000));
            self.takes(&v);
        }
        &self.heard[from..]
    }

    /// Goes on by itself whatever becomes of inimd, until it has come to
    /// `stop`. Without a token it is the owner's.
    fn alone(
        paths: ProfilePaths,
        token: Option<String>,
        stop: Arc<AtomicU64>,
    ) -> JoinHandle<Program> {
        std::thread::spawn(move || {
            let mut p = Program::default();
            let over = |p: &Program| p.next >= stop.load(Ordering::SeqCst);
            while !over(&p) {
                let t = token.clone().or_else(|| {
                    // each inimd writes one of its own
                    let t = inim_ipc::read_token(&paths.token()).ok()?;
                    Some(t.to_string())
                });
                let c = t.and_then(|t| Conn::try_open(&paths.socket(), &t));
                let Some(mut c) = c else {
                    sleep(S / 200);
                    continue;
                };
                while !over(&p) {
                    let Some(v) = c.try_call("wait_events", &p.asks(1_000)) else {
                        break;
                    };
                    assert!(v["error"].is_null(), "{v}");
                    p.takes(&v["result"]);
                }
            }
            p
        })
    }
}

/// EL1: a program goes on where it was, over a lock, a stop and a kill.
#[test]
fn el1_the_numbers_go_on() {
    let a = Alice::new(811);
    let mut d = a.inimd();
    let mut o = d.owner();
    let mut p = Program::default();
    assert_eq!(kinds(p.until(&mut o, "node.started")), ["node.started"]);
    let run = p.run.as_str().expect("run").to_owned();
    assert!(run.len() == 16 && run.bytes().all(|b| b.is_ascii_hexdigit()));

    let from = now_ms();
    gives_up(&mut o, 1);
    let new = p.goes_on(&mut o);
    assert_eq!(kinds(new), ["search.changed"]);
    let at = new[0]["at"].as_u64().expect("at");
    assert!((from..=now_ms()).contains(&at), "{at} from {from}");

    o.ok("lock", json!({}));
    o.ok("unlock", json!({}));
    let new = p.until(&mut o, "node.started");
    assert_eq!(kinds(new), ["node.stopped", "node.started"]);
    assert_eq!(new[0]["reason"], "lock");
    gives_up(&mut o, 2);

    d.shutdown();
    d = a.inimd();
    let new = p.until(&mut d.owner(), "node.started");
    let want = ["search.changed", "node.stopped", "node.started"];
    assert_eq!(kinds(new), want);
    assert_eq!(new[1]["reason"], "shutdown");

    d.child.kill().expect("kill");
    d.child.wait().expect("wait");
    d = a.inimd();
    let mut o = d.owner();
    let new = p.until(&mut o, "node.started");
    assert_eq!(kinds(new), ["resync", "node.started"]);
    assert_eq!(new[0]["reason"], "unclean_stop");
    assert_eq!(all(&mut o), p.heard);
    let place = &o.ok("info", json!({}))["node"]["events"];
    assert_eq!(*place, json!({"run": run, "last": p.next}));
    d.shutdown();

    let other = Daemon::start(a.tmp.path(), &new_profile(a.tmp.path(), "q"));
    let v = other.owner().ok("wait_events", json!({"last": 0}));
    assert!(v["run"].is_string() && v["run"] != run.as_str(), "{v}");
}

/// EL2: inimd is killed while it takes texts back and gives up searches, each
/// time a bit later, and two programs go on all the while.
#[test]
fn el2_killed() {
    let a = Alice::new(812);
    let mut d = a.inimd();
    let agent = d.agent("a", json!([{"capability": "send", "conv": a.bob}]));
    // Texts: that one was taken back is an event, written with it.
    let text = |n: usize| json!({"to": a.bob, "text": format!("t{n:03}"), "idempotency_key": format!("k{n}")});
    let texts: Vec<Value> = (0..inim_node::ORDER_WINDOW as usize)
        .map(|n| d.owner().ok("send_message", text(n))["app_event_id"].clone())
        .collect();
    // as it should be, there is nothing to be unsure of
    d.owner().ok("lock", json!({}));
    d.owner().ok("unlock", json!({}));
    d.shutdown();
    d = a.inimd();
    assert!(!kinds(&all(&mut d.owner())).contains(&"resync"));

    let stop = Arc::new(AtomicU64::new(u64::MAX));
    let programs = [None, Some(agent.clone())]
        .map(|token| Program::alone(a.paths.clone(), token, stop.clone()));
    // a call that takes something back, made ready
    let ready = |d: &Daemon, k: usize| {
        if k.is_multiple_of(2) {
            let p = json!({"conv": a.bob, "app_event_id": texts[k / 2]});
            ("messages.withdraw", p)
        } else {
            let who = json!({"npub": nobody(k as u8 + 1)});
            let s = d.owner().ok("search.start", who);
            ("search.withdraw", json!({"id": s["id"]}))
        }
    };
    let all_calls = 2 * texts.len();
    let took = (all_calls - 7..all_calls).map(|k| {
        let (method, p) = ready(&d, k);
        let mut o = d.owner();
        let began = Instant::now();
        o.ok(method, p);
        began.elapsed()
    });
    let mut kills = Kills::new(took.collect());
    let mut done = 0;
    while let Some(after) = kills.next() {
        let k = kills.done as usize;
        let (method, p) = ready(&d, k);
        let first = d.killed(None, method, &p, after);
        d = a.inimd();
        let mut o = d.owner();
        let state = if method == "messages.withdraw" {
            o.ok("send_message", text(k / 2))["state"].clone()
        } else {
            let l = o.rows("search.list", json!({}), "after");
            let s = l.iter().find(|s| s["id"] == p["id"]).expect("the search");
            s["state"].clone()
        };
        let is_done = state == "withdrawn";
        assert!(is_done || first.is_none(), "{method} was answered: {state}");
        done += u32::from(is_done && first.is_none());
        kills.was(first.is_some());
    }

    let mut o = d.owner();
    stop.store(end(&mut o), Ordering::SeqCst);
    let [owner, agents] = programs.map(|p| p.join().expect("a program").heard);
    let log = all(&mut o);
    assert_eq!(owner, log);
    let may_see = |e: &&Value| {
        let t = e["type"].as_str().expect("type");
        // (that a text of one's own waits, or is taken back, agents are not
        // told yet)
        let own = ["message.queued", "message.withdrawn"].contains(&t);
        t.starts_with("node.") || (t.starts_with("message.") && !own) || t == "resync"
    };
    let its: Vec<Value> = log.iter().filter(may_see).cloned().collect();
    assert_eq!(agents, its);
    assert_eq!(all(&mut Conn::open(&d.socket, &agent)), its);

    // the last word on each text
    let mut taken_back = 0;
    for (n, id) in texts.iter().enumerate() {
        let is = o.ok("send_message", text(n))["state"] == "withdrawn";
        let of = log.iter().filter(|e| e["app_event_id"] == *id);
        let said: Vec<Value> = of
            .map(|e| json!([e["type"], e["state"], e["reason"], e["gone"]]))
            .collect();
        let mut want = vec![json!(["message.queued", null, null, null])];
        if is {
            want.push(json!(["message.delivery", "failed", "cancelled", null]));
            // (there is no router here, so none has left)
            want.push(json!(["message.withdrawn", null, null, true]));
        }
        assert_eq!(said, want, "{n}");
        taken_back += u32::from(is);
    }
    assert!(taken_back > kills.done / 4, "{taken_back}");

    // what the node does while it opens may have its events in between
    let runs: Vec<&str> = kinds(&log)
        .into_iter()
        .filter(|k| k.starts_with("node.") || *k == "resync")
        .collect();
    let mut want = ["node.started", "node.stopped"].repeat(2);
    want.push("node.started");
    want.extend(["resync", "node.started"].repeat(kills.done as usize));
    assert_eq!(runs, want);
    report(&format!(
        "EL2 inimd killed {} times while it took something back (a call takes about {} ms): \
         {} calls without an answer, {done} of them had been carried out; the owner's program \
         has all {} events once, an agent's the {} it may see",
        kills.done,
        kills.took.as_millis(),
        kills.unanswered,
        log.len(),
        its.len()
    ));
}

/// EL8: what is told while the profile is locked.
#[test]
fn el8_while_locked() {
    let a = Alice::new(818);
    let d = a.inimd();
    let agent = d.agent("a", json!([{"capability": "send", "conv": a.bob}]));
    let mut o = d.owner();
    gives_up(&mut o, 1);
    let mut p = Program::default();
    p.goes_on(&mut o);
    let (mut waits, mut its) = (d.owner(), Conn::open(&d.socket, &agent));
    waits.send("wait_events", &p.asks(60_000));
    sleep(S / 3);
    o.ok("lock", json!({}));
    let t = Instant::now();
    let v = waits.answer().expect("an answer");
    assert!(t.elapsed() < 2 * S, "{:?}", t.elapsed());
    let last = p.next;
    p.takes(&v["result"]);
    let heard = p.heard.last().expect("one");
    assert_eq!(
        (&heard["type"], &heard["reason"]),
        (&json!("node.stopped"), &json!("lock"))
    );
    assert_eq!((&heard["id"], p.next), (&json!(last + 1), last + 1));

    // it has heard everything: nothing, and it waits for that
    let t = Instant::now();
    let v = waits.ok("wait_events", p.asks(1_500));
    assert!(t.elapsed() >= Duration::from_millis(1_400));
    let next = p.next;
    p.takes(&v);
    assert_eq!((events(&v).len(), p.next), (0, next));
    // who has not is told so
    let run = &p.run;
    for q in [
        json!({"run": run, "since": last - 1}),
        json!({"run": run, "since": 0}),
        json!({}),
        json!({"run": "00".repeat(8), "since": next}),
        json!({"run": run, "since": next + 1}),
        json!({"since": next + 1}),
        json!({"last": 5}),
    ] {
        assert_eq!(code(&o.call("wait_events", q.clone())), "locked", "{q}");
    }
    let v = o.ok("wait_events", json!({"last": 0}));
    assert_eq!(
        (&v["run"], &v["next"], events(&v).len()),
        (run, &json!(next), 0)
    );
    for q in [p.asks(60_000), json!({"since": last}), json!({"last": 0})] {
        assert_eq!(code(&its.call("wait_events", q)), "locked");
    }

    waits.send("wait_events", &p.asks(60_000));
    sleep(S / 3);
    o.ok("unlock", json!({}));
    p.takes(&waits.answer().expect("an answer")["result"]);
    assert_eq!(p.heard.last().expect("one")["type"], "node.started");
    let mut agents = Program {
        run: p.run.clone(),
        next: last,
        ..Program::default()
    };
    let new = agents.goes_on(&mut its);
    assert_eq!(kinds(new), ["node.stopped", "node.started"]);
    let end = p.next;
    d.shutdown();

    // one that starts locked knows nothing of the log
    let key = a.tmp.path().join("p.key");
    let away = a.tmp.path().join("away");
    std::fs::rename(&key, &away).expect("no key");
    let d = a.starts();
    let mut o = d.owner();
    assert_eq!(o.ok("info", json!({}))["state"], "locked");
    for q in [p.asks(0), json!({"last": 0}), json!({"since": end})] {
        assert_eq!(code(&o.call("wait_events", q)), "locked");
    }
    assert!(Conn::try_open(&d.socket, &agent).is_none());
    std::fs::rename(&away, &key).expect("the key");
    o.ok("unlock", json!({}));
    let new = p.until(&mut o, "node.started");
    assert_eq!(kinds(new), ["node.stopped", "node.started"]);
}

/// EL10: an event that cannot be written, and a step of the node that failed
/// for that: whoever listens is told to read the lists again.
#[test]
fn el10_read_the_lists_again() {
    let a = Alice::new(820);
    let trigger = "CREATE TRIGGER lost BEFORE INSERT ON events
         WHEN new.type IN ('search.changed', 'message.delivery')
         BEGIN SELECT raise(ABORT, 'no'); END";
    let core = open(&a.paths);
    let conn = core.for_agents().expect("db");
    conn.execute_batch(trigger).expect("trigger");
    drop(core);
    for (step, reason) in ["not_written", "node_error"].into_iter().enumerate() {
        let d = a.inimd();
        let mut o = d.owner();
        let mut p = Program::default();
        // it may have left: what becomes of it is an event
        let sent = o.ok("send_message", json!({"to": a.bob, "text": "hello"}));
        p.until(&mut o, "node.started");
        let t = Instant::now();
        let mut loses = |k: u8| {
            if step == 0 {
                // the call answers as ever
                gives_up(&mut o, k);
            } else {
                let back = json!({"conv": a.bob, "app_event_id": sent["app_event_id"]});
                assert_eq!(code(&o.call("messages.withdraw", back)), "storage");
            }
        };
        loses(1);
        let new = p.until(&mut d.owner(), "resync");
        assert!(t.elapsed() < 5 * S, "{:?}", t.elapsed());
        assert_eq!(
            (kinds(new), &new[0]["reason"]),
            (vec!["resync"], &json!(reason))
        );
        // no more of it for a minute
        loses(2);
        loses(3);
        sleep(3 * S);
        assert_eq!(p.goes_on(&mut d.owner()).len(), 0);
        // it is not forgotten: the run ends with it
        d.shutdown();
        let core = open(&a.paths);
        let conn = core.for_agents().expect("db");
        let new = inim_core::events::after(conn, p.next, 10).expect("events");
        let new: Vec<&str> = new.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(new, ["resync", "node.stopped"]);
    }

    // not even that the node stopped can be written: then nobody is told that
    // he has heard everything, and the next run begins with `resync`
    let core = open(&a.paths);
    let conn = core.for_agents().expect("db");
    conn.execute_batch(
        "DROP TRIGGER lost;
         CREATE TRIGGER lost BEFORE INSERT ON events WHEN new.type = 'node.stopped'
         BEGIN SELECT raise(ABORT, 'no'); END",
    )
    .expect("trigger");
    drop(core);
    let d = a.inimd();
    let mut o = d.owner();
    let mut p = Program::default();
    p.until(&mut o, "node.started");
    gives_up(&mut o, 9);
    o.ok("lock", json!({}));
    for since in [p.next, p.next + 1] {
        let q = json!({"run": p.run, "since": since});
        assert_eq!(code(&o.call("wait_events", q)), "locked");
    }
    assert_eq!(code(&o.call("wait_events", json!({"last": 0}))), "locked");
    o.ok("unlock", json!({}));
    let new = p.until(&mut o, "node.started");
    assert_eq!(kinds(new), ["search.changed", "resync", "node.started"]);
}

/// EL14: a node that cannot run is started with every call that needs it. It
/// does not push out of the log what happened before.
#[test]
fn el14_a_node_that_cannot_run() {
    let a = Alice::new(824);
    let (engine, away) = (a.paths.engine_db(), a.tmp.path().join("engine"));
    let mut p = Program::default();
    let d = a.inimd();
    p.until(&mut d.owner(), "node.started");
    d.shutdown();
    std::fs::rename(&engine, &away).expect("away");
    std::fs::write(&engine, "no database").expect("something else");
    let d = a.starts();
    let mut o = d.owner();
    for _ in 0..30 {
        assert_eq!(code(&o.call("contacts.list", json!({}))), "node_failed");
    }
    let want = ["node.stopped", "node.failed", "resync", "node.failed"];
    assert_eq!(kinds(p.goes_on(&mut o)), want);
    // and when it can again, that is said
    std::fs::remove_file(&engine).expect("remove");
    std::fs::rename(&away, &engine).expect("back");
    o.ok("contacts.list", json!({}));
    assert_eq!(kinds(p.until(&mut o, "node.started")), ["node.started"]);
}

// ---- inim ----------------------------------------------------------------------

/// `inim events --follow`, and what it prints.
struct Follows {
    child: Child,
    lines: Receiver<String>,
    said: Arc<Mutex<String>>,
    hears: JoinHandle<()>,
}

impl Follows {
    fn new(a: &Alice, args: &[&str]) -> Follows {
        let mut child = inim_with(&a.paths.dir, &[&["events", "--follow"], args].concat())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("inim");
        let (tx, lines) = channel();
        let out = child.stdout.take().expect("stdout");
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(l);
            }
        });
        let said = Arc::new(Mutex::new(String::new()));
        let (err, keep) = (child.stderr.take().expect("stderr"), said.clone());
        let hears = std::thread::spawn(move || {
            for l in BufReader::new(err).lines().map_while(Result::ok) {
                *keep.lock().expect("said") += &(l + "\n");
            }
        });
        Follows {
            child,
            lines,
            said,
            hears,
        }
    }

    /// Lines until one has `what` in it.
    fn until(&self, what: &str) -> Vec<String> {
        let mut l = Vec::new();
        while !l.last().is_some_and(|l: &String| l.contains(what)) {
            let next = self.lines.recv_timeout(60 * S);
            l.push(next.unwrap_or_else(|e| {
                let said = self.said.lock().expect("said");
                panic!("no {what} after {l:?}: {e}; it said: {said}")
            }));
        }
        l
    }

    /// What it said beside that; it is interrupted.
    fn ends(mut self) -> String {
        self.child.kill().expect("kill");
        self.child.wait().expect("wait");
        self.hears.join().expect("stderr");
        self.said.lock().expect("said").clone()
    }
}

/// EL12: `inim events`: the last ones, those after a number, the next one,
/// and each as it comes.
#[test]
fn el12_cli() {
    let a = Alice::new(822);
    {
        let core = open(&a.paths);
        let conn = core.for_agents().expect("db");
        for k in 0..60 {
            let body = format!("{{\"waiting\":{k}}}");
            inim_core::events::write(conn, 1_800_000_000_123, ("box.requests", &body))
                .expect("write");
        }
    }
    let mut d = a.inimd();
    let dir = a.paths.dir.as_path();
    let ok = |args: &[&str]| said(inim(dir, &[&["events"], args].concat()), 0);
    let json = |args: &[&str]| -> Value {
        serde_json::from_str(&ok(&[args, &["--format", "json"]].concat())).expect("json")
    };
    let words = |l: &str| -> Vec<String> { l.split_whitespace().map(str::to_owned).collect() };

    // the last ones
    let l: Vec<Vec<String>> = ok(&[]).lines().map(words).collect();
    let numbers: Vec<u64> = l.iter().map(|w| w[0].parse().expect("a number")).collect();
    assert_eq!(numbers, (12..=61).collect::<Vec<_>>());
    assert_eq!(l[0][1..], ["1800000000", "box.requests", "waiting=11"]);
    let lines = |s: String| s.lines().count();
    assert_eq!(lines(ok(&["--last", "2"])), 2);
    assert_eq!(ok(&["--last", "0"]), "no events");
    assert_eq!(lines(ok(&["--since", "58"])), 3);
    assert_eq!(ok(&["--since", "61"]), "no events");
    let v = json(&["--last", "2"]);
    let run = v["run"].as_str().expect("run").to_owned();
    assert_eq!((&v["next"], events(&v).len()), (&json!(61), 2));
    let v = json(&["--since", "59", "--run", &run]);
    assert_eq!((&v["reset"], events(&v).len()), (&json!(false), 2));
    let v = json(&["--since", "59", "--run", "0011223344556677"]);
    assert_eq!((&v["reset"], events(&v).len()), (&json!(true), 61));
    for wrong in [
        &["--last", "1001"][..],
        &["--last", "1", "--since", "1"],
        &["--run", &run],
        &["--wait", "1", "--last", "1"],
        &["--wait", "1", "--follow"],
    ] {
        let args = [&["events"], wrong].concat();
        assert_eq!(inim(dir, &args).status.code(), Some(2), "{wrong:?}");
    }

    // the next one
    assert_eq!(ok(&["--wait", "1"]), "no events");
    let t = Instant::now();
    std::thread::scope(|s| {
        let waits = s.spawn(|| ok(&["--wait", "50"]));
        sleep(S);
        gives_up(&mut d.owner(), 1);
        let l = waits.join().expect("one");
        assert!(
            l.contains("search.changed") && l.lines().count() == 1,
            "{l}"
        );
    });
    assert!(t.elapsed() < 20 * S, "{:?}", t.elapsed());

    // each as it comes, whatever becomes of inimd
    let token = a.tmp.path().join("token");
    let keep = |t: &str| {
        let _ = std::fs::remove_file(&token);
        let mut f = std::fs::OpenOptions::new();
        let f = f.write(true).create_new(true).mode(0o600).open(&token);
        writeln!(f.expect("token"), "{t}").expect("token");
    };
    keep(&d.agent("a", json!([{"capability": "send", "conv": a.bob}])));
    let from = end(&mut d.owner()).to_string();
    let as_agent = ["--token-file", token.to_str().expect("path")];
    let owner = Follows::new(&a, &["--last", "1"]);
    let agent = Follows::new(
        &a,
        &[&as_agent[..], &["--since", &from, "--format", "json"]].concat(),
    );
    let mut heard = [owner.until("search.changed"), vec![]];
    let mut both = |what: &str| {
        for (f, heard) in [&owner, &agent].into_iter().zip(&mut heard) {
            heard.extend(f.until(what));
        }
    };
    d.owner().ok("lock", json!({}));
    sleep(3 * S);
    d.owner().ok("unlock", json!({}));
    both("node.started");
    d.child.kill().expect("kill");
    d.child.wait().expect("wait");
    sleep(3 * S);
    d = a.inimd();
    both("node.started");
    d.shutdown();
    sleep(S);
    d = a.inimd();
    both("node.started");
    let log = all(&mut d.owner());
    let after: Vec<&Value> = log.iter().skip(from.parse().expect("number")).collect();
    let want = [
        "node.stopped",
        "node.started",
        "resync",
        "node.started",
        "node.stopped",
        "node.started",
    ];
    assert_eq!(after.iter().map(|e| &e["type"]).collect::<Vec<_>>(), want);
    let numbers: Vec<String> = heard[0].iter().map(|l| words(l)[0].clone()).collect();
    let all: Vec<String> = log[log.len() - 7..]
        .iter()
        .map(|e| e["id"].to_string())
        .collect();
    assert_eq!(numbers, all);
    let its: Vec<Value> = heard[1]
        .iter()
        .map(|l| serde_json::from_str(l).expect("json"))
        .collect();
    assert_eq!(its.iter().collect::<Vec<_>>(), after);
    let said = [owner, agent].map(Follows::ends);
    assert!(
        said.iter().all(|s| s.contains("no inimd runs: waiting")),
        "{said:?}"
    );
    assert!(
        said[1].contains("the profile is locked: waiting"),
        "{said:?}"
    );

    // a token nobody knows
    keep(&["inim-agent-v1", &"ab".repeat(8), &"cd".repeat(32)].join("."));
    let o = inim(dir, &[&["events", "--follow"], &as_agent[..]].concat());
    assert!(alice::said(o, 1).contains("unauthorized"));
}

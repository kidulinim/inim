//! Phase 5 patch P5.5: many clients of one inimd at once, and an inimd on a
//! damaged database (AC-T-24, AC-MVP-08). Rows CC1, CC2 and DS6 of
//! docs/plans/p5-test-matrix.md, on the profile of `alice`.

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

use inim_core::keystore::{DB_LABEL_CORE, DB_LABEL_ENGINE, derive_db_key};
use inim_core::{ProfilePaths, storage};
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use serde_json::{Value, json};

mod alice;
use alice::*;

const CLIENTS: usize = 12;
const TEXTS: usize = 40;

/// Alice with Bob, and a group of the two beside their conversation.
fn with_a_group(seed: u64) -> (Alice, [String; 2]) {
    let mut a = Alice::new(seed);
    a.net.start(0).expect("alice");
    let bob = a.net.npub("bob");
    a.net
        .call("alice", |n, now| {
            n.create_group("two of us", &[bob], &[], now)
        })
        .expect("group");
    a.net.run_for(120_000).expect("run");
    let conv = hex::decode(&a.conv).expect("hex");
    let all = {
        let n = a.net.n("bob");
        use inim_mls::cgka_traits::storage::GroupStorage;
        n.host().storage.list_groups().expect("groups")
    };
    a.net.crash(0);
    let g = all
        .iter()
        .find(|g| g.as_slice() != conv)
        .map(|g| hex::encode(g.as_slice()))
        .expect("the group");
    let convs = [a.conv.clone(), g];
    (a, convs)
}

/// What a client was told: its texts in its order, each with the
/// conversation, and whether it was taken back.
#[derive(Default)]
struct Told {
    texts: Vec<(usize, String, Option<bool>)>,
    petnames: Vec<String>,
    /// Calls refused because the profile was locked just then.
    locked: u64,
    calls: u64,
}

/// One client: texts, some taken back, lists, what was read, a petname.
struct Client {
    no: usize,
    d: (std::path::PathBuf, String),
    owner: bool,
    convs: [String; 2],
    bob: String,
    c: Option<Conn>,
    told: Told,
}

impl Client {
    /// The answer to a call, asked for again while the profile is locked.
    fn ask(&mut self, method: &str, p: &Value) -> Value {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            assert!(Instant::now() < until, "{method}: no answer");
            if self.c.is_none() {
                self.c = Conn::try_open(&self.d.0, &self.d.1);
            }
            let r = self.c.as_mut().and_then(|c| c.try_call(method, p));
            self.told.calls += 1;
            match r {
                // the connection ended with the lock
                None => {
                    self.c = None;
                    self.told.locked += 1;
                }
                Some(v) if v["error"].is_null() => return v["result"].clone(),
                Some(v) => {
                    let code = v["error"]["data"]["code"].clone();
                    assert_eq!(code, "locked", "{method}: {v}");
                    self.told.locked += 1;
                }
            }
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    fn run(&mut self) {
        for k in 0..TEXTS {
            let to = (self.no + k) % 2;
            let text = format!("c{:02} {k:03}", self.no);
            let r = self.ask(
                "send_message",
                &json!({"to": self.convs[to], "text": text, "idempotency_key": text}),
            );
            let mut back = None;
            if k % 5 == 4 {
                let p = json!({"conv": self.convs[to], "app_event_id": r["app_event_id"]});
                back = Some(self.ask("messages.withdraw", &p)["gone"] == true);
            }
            self.told.texts.push((to, text, back));
            if k % 4 == 1 {
                let p = json!({"conv": self.convs[to], "limit": 20});
                let l = self.ask("messages.list", &p);
                assert!(l["messages"].as_array().is_some_and(|m| !m.is_empty()));
            }
            if self.owner && k % 6 == 3 {
                self.ask("messages.read", &json!({"conv": self.convs[to]}));
                let name = format!("Bob {:02} {k:03}", self.no);
                self.ask(
                    "contacts.rename",
                    &json!({"npub": self.bob, "petname": name}),
                );
                self.told.petnames.push(name);
            }
        }
    }
}

/// Twelve clients at once; `beside` goes on while they run. What each was
/// told.
fn all_at_once(
    a: &Alice,
    d: &Daemon,
    convs: &[String; 2],
    beside: impl FnOnce(&AtomicBool),
) -> Vec<Told> {
    let rights = json!([
        {"capability": "send", "conv": "all"},
        {"capability": "read", "conv": "all"},
    ]);
    let owner = inim_ipc::read_token(&d.token).expect("token");
    let mut clients: Vec<Client> = (0..CLIENTS)
        .map(|no| Client {
            no,
            d: (
                d.socket.clone(),
                if no % 2 == 0 {
                    owner.to_string()
                } else {
                    d.agent(&format!("a{no}"), rights.clone())
                },
            ),
            owner: no % 2 == 0,
            convs: convs.clone(),
            bob: a.bob.clone(),
            c: None,
            told: Told::default(),
        })
        .collect();
    let done = Arc::new(AtomicBool::new(false));
    let start = Arc::new(Barrier::new(CLIENTS));
    std::thread::scope(|s| {
        let threads: Vec<_> = clients
            .iter_mut()
            .map(|c| {
                let start = start.clone();
                s.spawn(move || {
                    start.wait();
                    c.run();
                })
            })
            .collect();
        let end = done.clone();
        let waits = s.spawn(move || {
            let all = threads.into_iter().map(|t| t.join()).collect::<Vec<_>>();
            end.store(true, Ordering::SeqCst);
            assert!(all.iter().all(Result::is_ok), "a client failed");
        });
        beside(&done);
        waits.join().expect("the clients");
    });
    clients.into_iter().map(|c| c.told).collect()
}

/// Everything that was answered is so: at Alice, in her events, at Bob.
fn holds(a: &mut Alice, d: Daemon, convs: &[String; 2], told: &[Told]) -> String {
    let mut o = d.owner();
    let mut gone = 0;
    for (k, conv) in convs.iter().enumerate() {
        let p = json!({"conv": conv, "limit": 200, "service": false, "after": 0});
        let l = o.rows("messages.list", p, "after");
        let hers: Vec<String> = l
            .iter()
            .filter(|m| m["direction"] == "out")
            .map(|m| m["text"].as_str().expect("text").to_owned())
            .collect();
        for (no, t) in told.iter().enumerate() {
            let its: Vec<&String> = (t.texts.iter())
                .filter(|(to, _, back)| *to == k && *back != Some(true))
                .map(|(_, t, _)| t)
                .collect();
            let there: Vec<&String> = hers
                .iter()
                .filter(|t| t.starts_with(&format!("c{no:02} ")))
                .collect();
            assert_eq!(there, its, "client {no}, conversation {k}");
            gone += t
                .texts
                .iter()
                .filter(|x| x.0 == k && x.2 == Some(true))
                .count();
        }
    }
    // the petname somebody set last, and nobody's half
    let names: BTreeSet<&String> = told.iter().flat_map(|t| &t.petnames).collect();
    let l = o.ok("contacts.list", json!({}));
    let now = &l["contacts"][0]["petname"];
    let now = now.as_str().expect("petname").to_owned();
    assert!(names.contains(&now), "{now}");
    // her events: each text once, in order
    let mut since = 0;
    let mut run = Value::Null;
    let mut last = 0;
    let mut events: BTreeMap<(String, String), u32> = BTreeMap::new();
    loop {
        let mut p = json!({"since": since, "limit": 1000});
        if !run.is_null() {
            p["run"] = run.clone();
        }
        let v = o.ok("wait_events", p);
        let list = v["events"].as_array().expect("events").clone();
        for e in &list {
            let id = e["id"].as_u64().expect("id");
            assert!(id > last, "in order");
            last = id;
            if let Some(m) = e["app_event_id"].as_str() {
                let kind = e["type"].as_str().expect("type").to_owned();
                *events.entry((kind, m.to_owned())).or_default() += 1;
            }
        }
        run = v["run"].clone();
        since = v["next"].as_u64().expect("next");
        if list.len() < 1000 {
            break;
        }
    }
    let of = |kind: &str| -> Vec<u32> {
        (events.iter())
            .filter(|((k, _), _)| k == kind)
            .map(|(_, n)| *n)
            .collect()
    };
    let (queued, back) = (of("message.queued"), of("message.withdrawn"));
    assert!(queued.iter().chain(&back).all(|n| *n == 1), "each once");
    let texts: usize = told.iter().map(|t| t.texts.len()).sum();
    assert_eq!((queued.len(), back.len()), (texts, texts / 5));
    d.shutdown();
    // both databases whole
    whole(&a.paths);
    // and at Bob: what was not taken back, once
    a.net.run_until(now_ms()).expect("run");
    a.net.start(0).expect("alice");
    assert!(a.net.settle(7_200_000).expect("run"), "not settled");
    for (k, conv) in convs.iter().enumerate() {
        let g = hex::decode(conv).expect("hex");
        let rows = a.net.n("bob").db().messages(&g).expect("messages");
        let mut got: Vec<String> = rows
            .iter()
            .filter(|m| m.kind == 9)
            .map(|m| MarmotAppEvent::decode(&m.payload).expect("event").content)
            .collect();
        got.sort();
        let mut want: Vec<String> = (told.iter().flat_map(|t| &t.texts))
            .filter(|(to, _, back)| *to == k && back.is_none())
            .map(|(_, t, _)| t.clone())
            .collect();
        want.sort();
        // (one that was taken back and may have left: he may have it)
        got.retain(|t| {
            want.contains(t)
                || !told
                    .iter()
                    .flat_map(|t| &t.texts)
                    .any(|x| x.1 == *t && x.2 == Some(false))
        });
        assert_eq!(got, want, "Bob, conversation {k}");
    }
    let bob = inim_node::sim::check_events(a.net.n("bob"));
    assert_eq!(bob, Vec::<String>::new());
    format!("{texts} texts, {gone} of them gone")
}

fn whole(paths: &ProfilePaths) {
    let root = open(paths).node_keys().expect("keys").root;
    for (p, label) in [
        (paths.db(), DB_LABEL_CORE),
        (paths.engine_db(), DB_LABEL_ENGINE),
    ] {
        storage::verify(&p, &derive_db_key(&root, label)).expect("whole");
    }
}

/// CC1 (AC-T-24): twelve clients at once, then inimd is killed.
#[test]
fn cc1_many_clients() {
    let (mut a, convs) = with_a_group(5_801);
    let mut d = a.inimd();
    let began = Instant::now();
    let told = all_at_once(&a, &d, &convs, |_| {});
    let took = began.elapsed().as_secs_f64();
    d.child.kill().expect("kill");
    d.child.wait().expect("wait");
    drop(d);
    let calls: u64 = told.iter().map(|t| t.calls).sum();
    let d = a.inimd();
    let what = holds(&mut a, d, &convs, &told);
    report(&format!(
        "CC1 twelve clients of one inimd, six of them agents, {calls} calls in {took:.1} s, then a kill: {what}; each answered call holds, every text once at both ends and in its client's order, each event once, both databases whole"
    ));
}

/// CC2 (AC-T-24): the same while the owner locks and unlocks.
#[test]
fn cc2_locked_in_between() {
    let (mut a, convs) = with_a_group(5_802);
    let d = a.inimd();
    let locks = Mutex::new(0);
    let told = all_at_once(&a, &d, &convs, |done| {
        let mut o = d.owner();
        while !done.load(Ordering::SeqCst) && *locks.lock().expect("locks") < 10 {
            std::thread::sleep(Duration::from_millis(150));
            o.ok("lock", json!({}));
            std::thread::sleep(Duration::from_millis(20));
            o.ok("unlock", json!({}));
            *locks.lock().expect("locks") += 1;
        }
    });
    let locks = locks.into_inner().expect("locks");
    assert!(locks >= 5, "{locks}");
    let refused: u64 = told.iter().map(|t| t.locked).sum();
    assert!(refused > 0, "nobody met a locked profile");
    // the node runs again before the end
    let what = holds(&mut a, d, &convs, &told);
    report(&format!(
        "CC2 the same while the owner locked and unlocked {locks} times: {refused} calls were refused with `locked` and made again; {what}; the end as in CC1"
    ));
}

/// DS6 (AC-MVP-08): inimd on a damaged database of the engine.
#[test]
fn ds6_the_daemon_says_so() {
    let a = Alice::new(5_806);
    let d = a.inimd();
    let run = d.owner().ok("wait_events", json!({"last": 0}));
    d.shutdown();
    whole(&a.paths);
    let p = a.paths.engine_db();
    let bytes = std::fs::read(&p).expect("read");
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(&p)
        .expect("open");
    let at = (bytes.len() / 2) as u64;
    f.write_all_at(&[bytes[at as usize] ^ 0x55], at)
        .expect("write");
    let says = |v: &Value| {
        let t = v.as_str().unwrap_or_default().to_owned();
        assert!(t.contains("engine") && t.contains("damaged"), "{v}");
    };
    let d = a.starts();
    let mut o = d.owner();
    let deadline = Instant::now() + Duration::from_secs(60);
    let info = loop {
        let i = o.ok("info", json!({}));
        if i["node"]["state"] == "failed" {
            break i;
        }
        assert_ne!(i["node"]["state"], "running");
        assert!(Instant::now() < deadline, "{i}");
        std::thread::sleep(Duration::from_millis(5));
    };
    says(&info["node"]["detail"]);
    for (m, p) in [
        ("send_message", json!({"to": a.bob, "text": "x"})),
        ("messages.list", json!({"conv": a.bob})),
        ("contacts.list", json!({})),
    ] {
        let r = o.call(m, p);
        assert_eq!(r["error"]["data"]["code"], "node_failed", "{m}: {r}");
        says(&r["error"]["message"]);
    }
    let v = o.ok(
        "wait_events",
        json!({"since": run["next"], "run": run["run"], "limit": 100}),
    );
    let failed: Vec<&Value> = v["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|e| e["type"] == "node.failed")
        .collect();
    // (a call to a node that has failed tries to start it once more)
    assert!(!failed.is_empty(), "{v}");
    failed.iter().for_each(|e| says(&e["detail"]));
    // locked and unlocked: the same
    o.ok("lock", json!({}));
    o.ok("unlock", json!({}));
    let deadline = Instant::now() + Duration::from_secs(60);
    while o.ok("info", json!({}))["node"]["state"] != "failed" {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    // as it was: all is well
    f.write_all_at(&[bytes[at as usize]], at).expect("write");
    drop(o);
    drop(d);
    let d = a.inimd();
    d.owner()
        .ok("send_message", json!({"to": a.bob, "text": "fine"}));
    d.shutdown();
    report(
        "DS6 one byte of the engine's database is another: `info`, `node.failed` and every call name the damage, also after another unlock; whole again, it runs",
    );
}

/// GF4: the profile does not open since its own database is damaged. There is no
/// log then to tell it in: `info` and whatever is asked say why it is locked.
#[test]
fn gf4_a_profile_that_does_not_open() {
    let a = Alice::new(5_807);
    whole(&a.paths);
    let p = a.paths.db();
    let good = std::fs::read(&p).expect("read");
    let mut bad = good.clone();
    let at = bad.len() / 2;
    bad[at] ^= 0x55;
    std::fs::write(&p, &bad).expect("write");
    let d = a.starts();
    let mut o = d.owner();
    let asks = [
        ("contacts.list", json!({})),
        ("send_message", json!({"to": a.bob, "text": "x"})),
        ("wait_events", json!({"last": 5})),
        ("get_own_profile", json!({})),
    ];
    // as it starts, and after somebody tried once more
    for _ in 0..2 {
        let i = o.ok("info", json!({}));
        assert_eq!(i["state"], "locked");
        let why = i["unlock"]["failed"].clone();
        assert_eq!(why["code"], "storage_integrity", "{i:#}");
        assert!(why["detail"].as_str().expect("why").contains("inim.db"));
        for (m, p) in &asks {
            let e = o.call(m, p.clone())["error"].clone();
            assert_eq!(e["data"]["code"], "locked", "{m}: {e}");
            let says = e["message"].as_str().expect("message");
            assert!(says.contains("inim.db"), "{m}: {says}");
        }
        let e = o.call("unlock", json!({}))["error"].clone();
        assert_eq!(e["data"]["code"], "storage_integrity", "{e}");
    }
    // whole again, it opens, and there is nothing to say
    std::fs::write(&p, &good).expect("write");
    o.ok("unlock", json!({}));
    let i = o.ok("info", json!({}));
    assert_eq!(
        (&i["state"], &i["unlock"]["failed"]),
        (&json!("unlocked"), &json!(null))
    );
    // locked because somebody wants it so: no reason
    o.ok("lock", json!({}));
    let e = o.call("contacts.list", json!({}))["error"].clone();
    assert_eq!(e["message"], "the profile is locked");
    drop(o);
    d.shutdown();
}

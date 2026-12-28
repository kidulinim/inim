//! Rows EL3 … EL7, EL9 and EL11 of docs/plans/p6-test-matrix.md, in the world
//! of `world.rs`, and the part of EL10 that needs no node. What outlives
//! inimd: `tests/events.rs`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};

use inim_core::{LockReason, UnlockSecret};
use inim_ipc::parse_params;
use inim_node::CrashPoint;

use super::*;
use crate::server::node_call;
use crate::world::*;

/// Who asks: the owner of Alice's profile, or an agent.
type By = Option<AgentId>;

/// `wait_events`, as it comes over a socket.
async fn ask(w: &World, by: By, p: Value) -> Answer {
    let r = wait(&w.d, by.as_ref(), parse_params(Some(&raw(&p)))?).await;
    as_described("wait_events", r)
}

fn events(answer: &Value) -> &Vec<Value> {
    answer["events"].as_array().expect("events")
}

/// Whether the answer says that something was missed: `reset`, `gap`.
fn missed(answer: &Value) -> (bool, bool) {
    let b = |k: &str| answer[k].as_bool().expect("bool");
    (b("reset"), b("gap"))
}

/// All that `by` may see, in pages.
async fn all(w: &World, by: By) -> Vec<Value> {
    let mut p = Program::from(by, 0);
    p.goes_on(w).await;
    p.heard
}

impl World {
    /// The id of Alice's log.
    fn run_id(&self) -> String {
        let c = self.d.core.lock().expect("core");
        hex::encode(kept::log(c.for_agents().expect("db")).expect("log").id)
    }

    /// What everybody hears.
    fn started(&self) -> bool {
        let started = json!({"type": "node.started", "npub": self.npub("alice")});
        self.d.events.push(started)
    }

    /// `n` messages in `group`, as the node would write them.
    fn many(&self, n: u32, group: &str) {
        let who = self.npub("alice");
        self.change(&format!(
            "WITH RECURSIVE k(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM k WHERE n < {n})
             INSERT INTO events (at, type, conversation, body)
             SELECT 1, 'message', x'{group}',
                    json_object('group', '{group}', 'author', '{who}', 'kind', 9,
                                'app_event_id', lower(hex(randomblob(32))))
             FROM k"
        ));
    }
}

/// A program: all it keeps is `run` and `next` of its last answer.
struct Program {
    by: By,
    run: Value,
    next: u64,
    heard: Vec<Value>,
}

impl Program {
    fn from(by: By, next: u64) -> Program {
        Program {
            by,
            run: Value::Null,
            next,
            heard: Vec::new(),
        }
    }

    /// Hears whatever there is from its place on.
    async fn goes_on(&mut self, w: &World) {
        loop {
            let p = json!({"run": self.run, "since": self.next, "limit": 7});
            let v = ask(w, self.by, p).await.expect("events");
            assert_eq!(missed(&v), (false, false));
            assert!(self.run.is_null() || self.run == v["run"]);
            self.run = v["run"].clone();
            for e in events(&v) {
                let id = e["id"].as_u64().expect("id");
                assert!(id > self.next, "{id} after {}", self.next);
                self.next = id;
                self.heard.push(e.clone());
            }
            let next = v["next"].as_u64().expect("next");
            assert!(next >= self.next);
            self.next = next;
            if events(&v).is_empty() {
                return;
            }
        }
    }
}

// ---- what is in it -----------------------------------------------------------------

/// Whether `heard` says of each message in `groups` what the node has stored:
/// one event for each that came, and the last word on each of hers. How many
/// messages there are.
fn as_stored(w: &mut World, groups: &[String], heard: &[Value]) -> usize {
    let s = |v: &Value| v.as_str().expect("text").to_owned();
    let mut came: BTreeMap<(String, String), u32> = BTreeMap::new();
    let mut said: BTreeMap<(String, String, String), String> = BTreeMap::new();
    for e in heard {
        let of = || (s(&e["group"]), s(&e["app_event_id"]));
        match e["type"].as_str().expect("type") {
            "message" => *came.entry(of()).or_default() += 1,
            "message.delivery" => {
                let (g, id) = of();
                said.insert((g, id, s(&e["npub"])), s(&e["state"]));
            }
            _ => {}
        }
    }
    let mut n = 0;
    for g in groups {
        for m in w.messages("alice", g) {
            if m["kind"] == inim_node::profile::INIM_APP_KIND {
                continue;
            }
            n += 1;
            let id = s(&m["app_event_id"]);
            if m["direction"] == "in" {
                assert_eq!(came.remove(&(g.clone(), id)), Some(1), "{m}");
                continue;
            }
            for d in m["delivery"].as_array().expect("delivery") {
                let last = said.get(&(g.clone(), id.clone(), s(&d["npub"])));
                match d["state"].as_str().expect("state") {
                    is @ ("delivered" | "failed" | "received") => {
                        assert_eq!(last.map(String::as_str), Some(is), "{m}");
                    }
                    _ => assert_ne!(last.map(String::as_str), Some("delivered"), "{m}"),
                }
            }
        }
    }
    assert!(came.is_empty(), "events of what is not there: {came:?}");
    n
}

/// EL3: whatever moment Alice's node dies at, those who go on hear of every
/// message once, and of each of hers what became of it.
#[tokio::test]
async fn el3_after_any_crash() {
    let mut w = World::with_contacts(&["bob", "carol"], 33);
    let i = w.of("bob", "invite.create", json!({"auto_accept": true}));
    let uri = i.expect("invitation")["uri"].clone();
    w.of("carol", "invite.accept", json!({"uri": uri}))
        .expect("request");
    w.run(2 * MIN);
    let mut groups = vec![w.group_run_by(&["bob", "carol"], &["bob"])];
    groups.extend(["bob", "carol"].map(|p| w.conversations("alice", p).remove(0)));
    let agent = w.token("a", &[("read", "all"), ("send", "all")], 600);
    let mut a = AliceDies {
        programs: [None, Some(agent)].map(|by| Program::from(by, w.last_event())),
        w,
        groups,
        crashes: 0,
        messages: 0,
    };
    a.w.net.faults.loss = 0.1;
    let carol = a.w.net.idx("carol");
    for point in [
        CrashPoint::MessageAfterStored,
        CrashPoint::AfterSendBeforeFreeze,
        CrashPoint::AfterFreezeBeforeTransmit,
        CrashPoint::BetweenFragments,
        CrashPoint::AfterIngestBeforeAck,
        CrashPoint::AfterIngestBeforeStored,
        CrashPoint::AfterDeliveredBeforeConfirm,
        CrashPoint::ChangeAfterStored,
        CrashPoint::MessageAfterUnreadable,
    ] {
        let before = a.crashes;
        for round in 0..6 {
            if point == CrashPoint::MessageAfterUnreadable {
                // what she wrote does not get to Carol until it is too old,
                // nor does Bob pass it on
                a.w.net.without_sync();
                a.w.net.drop_filter = Some(Box::new(move |s| s.from == 0 && s.to == Some(carol)));
                a.writes("alice", 0).await;
                for k in 0..7 {
                    a.changes("bob", k).await;
                }
                a.w.net.n("alice").arm_crash(point);
                a.w.net.drop_filter = None;
                a.runs(30 * MIN).await;
            } else {
                a.w.net.n("alice").arm_crash(point);
                a.writes("alice", round % 3).await;
                a.writes("bob", round % 2).await;
                a.changes("alice", round).await;
            }
            if a.crashes > before {
                break;
            }
        }
        assert!(a.crashes > before, "{point:?} was not reached");
    }
    a.w.net.faults.loss = 0.0;
    assert!(a.w.net.settle(6 * HOUR).expect("run"), "not settled");
    a.go_on().await;
    println!(
        "EL3: {} crashes, {} messages; the owner heard {} events, the agent {}",
        a.crashes,
        a.messages,
        a.programs[0].heard.len(),
        a.programs[1].heard.len()
    );
}

/// Alice's node, which dies now and then, and programs that go on.
struct AliceDies {
    w: World,
    programs: [Program; 2],
    /// One of three, that with Bob, that with Carol.
    groups: Vec<String>,
    crashes: u32,
    messages: usize,
}

impl AliceDies {
    /// More than one datagram of text.
    async fn writes(&mut self, who: &str, group: usize) {
        let to = &self.groups[group];
        let text = format!("{} {}", self.messages, "long ".repeat(4_000));
        let r = self
            .w
            .of(who, "send_message", json!({"to": to, "text": text}));
        if r.is_err_and(|e| e.app_code() == Some("node_failed")) {
            self.w.net.crash(0);
        }
        self.runs(20_000).await;
    }

    async fn changes(&mut self, who: &str, k: usize) {
        let g = hex::decode(&self.groups[0]).expect("hex");
        let name = format!("{who} {k}");
        let _ = self.w.net.call(who, |n, now| n.rename(&g, &name, now));
        self.runs(MIN).await;
    }

    async fn runs(&mut self, ms: u64) {
        self.w.run(ms);
        if !self.w.net.is_up(0) {
            self.crashes += 1;
            self.w.net.start(0).expect("start");
            self.go_on().await;
        }
    }

    /// The programs go on, and have heard what the node has stored.
    async fn go_on(&mut self) {
        for p in &mut self.programs {
            p.goes_on(&self.w).await;
            self.messages = as_stored(&mut self.w, &self.groups, &p.heard);
        }
    }
}

/// EL4: what the node tells is what is in the log, in the same order.
#[test]
fn el4_as_it_was_told() {
    let mut w = World::before_much(34);
    let by = ["invite.create", "invite.accept", "search"].map(|c| w.token(c, &[(c, "")], 20));
    w.net.events("alice");
    let (before, mut at) = (w.last_event(), w.net.now);
    w.much(by);
    let told: Vec<Value> = w.net.events("alice").iter().map(event_json).collect();
    let kept = w.events_after(before);
    assert_eq!(kept.len(), told.len());
    let mut types = BTreeSet::new();
    let mut id = before;
    for (mut e, told) in kept.into_iter().zip(told) {
        let o = e.as_object_mut().expect("object");
        let [i, a] = ["id", "at"].map(|k| o.remove(k).and_then(|v| v.as_u64()).expect(k));
        assert!(i > id && a >= at && a <= w.net.now, "{i} at {a}: {e}");
        (id, at) = (i, a);
        assert_eq!(e, told);
        types.insert(told["type"].as_str().expect("type").to_owned());
    }
    println!("EL4: {} types: {types:?}", types.len());
    assert!(types.len() >= 12, "{types:?}");
    let column = "lower(hex(conversation)) IS NOT ifnull(json_extract(body, '$.group'), '')";
    let bad = format!("SELECT count(*) FROM events WHERE {column}");
    assert_eq!(w.number(&bad), 0);
    let named = "SELECT count(*) FROM events WHERE conversation IS NOT NULL";
    assert!(w.number(named) > 10);
}

// ---- where a program goes on -----------------------------------------------------------

/// EL5, what is told of events that were dropped.
#[tokio::test]
async fn el5_gap() {
    let mut w = World::with_contacts(&["bob"], 35);
    // sees nothing but what everybody may
    let agent = w.token("a", &[], 20);
    for _ in 0..10 {
        assert!(w.started());
    }
    let end = w.last_event();
    let old = end - 4;
    w.change(&format!("UPDATE events SET at = 0 WHERE seq <= {old}"));
    assert!(!w.d.events.drop_old(), "no more of them");
    let asks = |since: u64| json!({"run": w.run_id(), "since": since, "timeout_ms": 60_000});
    for by in [None, Some(agent)] {
        for since in [0, 1, old - 1] {
            let v = ask(&w, by, asks(since)).await.expect("events");
            assert_eq!(missed(&v), (false, true), "after {since}");
            let ids: Vec<_> = events(&v).iter().map(|e| e["id"].as_u64()).collect();
            assert_eq!(ids, (old + 1..=end).map(Some).collect::<Vec<_>>());
            assert_eq!(v["next"], end);
        }
        for since in [old, old + 1, end - 1] {
            let v = ask(&w, by, asks(since)).await.expect("events");
            assert_eq!(missed(&v), (false, false), "after {since}");
            assert_eq!(events(&v).len() as u64, end - since);
        }
    }

    // all of them are gone: that is told at once, and once
    w.change("UPDATE events SET at = 0");
    assert!(!w.d.events.drop_old());
    for by in [None, Some(agent)] {
        for since in [0, old, end - 1] {
            let t = Instant::now();
            let v = ask(&w, by, asks(since)).await.expect("events");
            assert!(t.elapsed() < Duration::from_secs(10));
            assert_eq!((missed(&v), events(&v).len()), ((false, true), 0));
            assert_eq!(v["next"], end);
        }
        let p = json!({"run": w.run_id(), "since": end});
        let v = ask(&w, by, p).await.expect("events");
        assert_eq!((missed(&v), events(&v).len()), ((false, false), 0));
    }
    assert!(w.started());
    assert_eq!(w.last_event(), end + 1, "no number is given twice");
}

/// NU4 of Phase 4, amended with this patch: the window of the log. 100 000
/// events are kept, none that is 30 days old; `gap` says when some after the
/// place are gone, and not otherwise.
#[tokio::test]
async fn event_log_window() {
    let w = World::new(&[], 41);
    let from = |since: u64| ask(&w, None, json!({"since": since, "limit": 2}));
    let heard = async |since: u64| {
        let v = from(since).await.expect("events");
        let ids = events(&v).iter().map(|e| e["id"].as_u64().expect("id"));
        (missed(&v), ids.collect::<Vec<_>>())
    };
    w.many(100_005 - w.last_event() as u32, &"ab".repeat(32));
    let now = now_ms();
    w.change(&format!("UPDATE events SET at = {now}"));
    assert_eq!(heard(0).await, ((false, false), vec![1, 2]));

    // five are too many
    while w.d.events.drop_old() {}
    assert_eq!(heard(0).await, ((false, true), vec![6, 7]));
    assert_eq!(heard(4).await, ((false, true), vec![6, 7]));
    assert_eq!(heard(5).await, ((false, false), vec![6, 7]));
    assert_eq!(heard(100_004).await, ((false, false), vec![100_005]));
    assert_eq!(heard(100_005).await, ((false, false), vec![]));

    // and one is too old
    let old = now - kept::KEPT_MS;
    w.change(&format!("UPDATE events SET at = {old} WHERE seq = 6"));
    assert!(!w.d.events.drop_old());
    assert_eq!(heard(5).await, ((false, true), vec![7, 8]));
    assert_eq!(heard(6).await, ((false, false), vec![7, 8]));
}

/// EL6: a request that is refused takes its event along (AC-T-30), and nobody
/// is told that something is missing.
#[tokio::test]
async fn el6_a_refused_request() {
    let mut w = World::new(&["bob", "carol", "dave"], 36);
    let agent = w.token("a", &[("approvals.resolve", "")], 20);
    let i = w.owner("invite.create", json!({})).expect("invitation");
    for who in ["bob", "carol"] {
        w.of(who, "invite.accept", json!({"uri": i["uri"]}))
            .expect("request");
        w.run(2 * MIN);
    }
    let (bob, carol) = (w.npub("bob"), w.npub("carol"));
    let mut programs = Vec::new();
    for by in [None, Some(agent)] {
        let heard = all(&w, by).await;
        let of = |who: &str| -> Vec<u64> {
            let asks = heard
                .iter()
                .filter(|e| e["type"] == "enrollment.request" && e["npub"] == who);
            asks.map(|e| e["id"].as_u64().expect("id")).collect()
        };
        let ([bobs], [carols]) = (&of(&bob)[..], &of(&carol)[..]) else {
            panic!("one each: {heard:?}");
        };
        assert!(bobs < carols);
        // one that had just heard of Bob, and one that had not
        programs.extend([Program::from(by, *bobs), Program::from(by, bobs - 1)]);
    }

    let of = |who: &str| json!({"id": i["id"], "npub": who});
    w.owner("requests.reject", of(&bob)).expect("refused");
    let key = hex::encode(w.net.npub("bob"));
    let naming = format!(
        "SELECT count(*) FROM events WHERE instr(body, '{bob}') OR instr(lower(hex(subject)), '{key}')"
    );
    assert_eq!(w.number(&naming), 0, "a row names him");
    for by in [None, Some(agent)] {
        for p in [json!({}), json!({"last": 1000})] {
            let v = ask(&w, by, p).await.expect("events");
            assert!(!v.to_string().contains(&bob), "{v}");
            assert!(v.to_string().contains(&carol), "{v}");
        }
    }
    w.owner("requests.accept", of(&carol)).expect("accepted");
    w.run(2 * MIN);
    for p in &mut programs {
        p.run = json!(w.run_id());
        // neither `reset` nor `gap`
        p.goes_on(&w).await;
        let first = &p.heard[0];
        assert_eq!(first["type"], "enrollment.request");
        assert_eq!(first["npub"], carol.as_str());
        assert!(p.by.is_some() || p.heard.len() > 1, "what came of it");
    }

    // nor when the profile is locked right after a refusal: who had heard all
    // there is hears that the node stopped, one that is behind that it is
    // locked
    let i = w.owner("invite.create", json!({})).expect("invitation");
    let dave = w.npub("dave");
    w.of("dave", "invite.accept", json!({"uri": i["uri"]}))
        .expect("request");
    let (last, run) = (w.last_event(), w.run_id());
    w.run(2 * MIN);
    assert_eq!(w.events_after(last)[0]["npub"], dave.as_str());
    let p = json!({"id": i["id"], "npub": dave});
    w.owner("requests.reject", p).expect("refused");
    assert_eq!(w.events_after(last).len(), 0, "nothing is left of it");
    {
        let mut c = w.d.core.lock().expect("core");
        let (reason, clean) = ("lock", true);
        w.d.events.stopped(&c, &Stop { reason, clean });
        c.lock(LockReason::Explicit).expect("locked");
    }
    let from = |since: u64| ask(&w, None, json!({"since": since, "run": run}));
    let v = from(last).await.expect("the end");
    assert_eq!(events(&v).len(), 1, "{v}");
    assert_eq!(events(&v)[0]["type"], "node.stopped");
    let e = from(last - 1).await.expect_err("behind");
    assert_eq!(e.app_code(), Some("locked"));
}

/// EL6, the other way an event goes: a conversation is deleted, and its
/// events with it. That is no `gap` for anybody, wherever they lay.
#[tokio::test]
async fn el6_a_deleted_conversation() {
    let mut w = World::new(&[], 40);
    let agent = w.token("a", &[("read", "all")], 600);
    let [goes, stays] = ["ab", "cd"].map(|g| g.repeat(32));
    let (before, run) = (w.last_event(), w.run_id());
    for (n, group) in [(3, &goes), (2, &stays), (3, &goes), (2, &stays), (3, &goes)] {
        w.many(n, group);
    }
    let now = now_ms();
    w.change(&format!("UPDATE events SET at = {now}"));
    let end = w.last_event();
    assert_eq!(end, before + 13);
    w.change(&format!(
        "DELETE FROM events WHERE conversation = x'{goes}'"
    ));
    let left = [4, 5, 9, 10].map(|n| before + n);
    let heard = async |by: By, since: u64| {
        let p = json!({"run": run, "since": since, "timeout_ms": 1});
        let v = ask(&w, by, p).await.expect("events");
        let ids = events(&v).iter().map(|e| e["id"].as_u64().expect("id"));
        (missed(&v), ids.collect::<Vec<_>>())
    };
    let after = |since: u64, left: &[u64]| -> Vec<u64> {
        left.iter().copied().filter(|id| *id > since).collect()
    };
    for by in [None, Some(agent)] {
        for since in before..=end {
            let want = ((false, false), after(since, &left));
            assert_eq!(heard(by, since).await, want, "after {since}");
        }
    }

    // what is dropped for its age is one, for who is before it alone
    let old = now - kept::KEPT_MS;
    w.change(&format!(
        "UPDATE events SET at = {old} WHERE seq <= {}",
        left[1]
    ));
    assert!(!w.d.events.drop_old());
    for by in [None, Some(agent)] {
        for since in before..=end {
            let want = ((false, since < left[1]), after(since, &left[2..]));
            assert_eq!(heard(by, since).await, want, "after {since}");
        }
    }
}

/// EL8, the order: whoever hears that the node stopped finds the profile
/// locked. At no time does the log of an open profile end with that, however
/// often one looks.
#[tokio::test(flavor = "multi_thread")]
async fn el8_locked_when_it_is_told() {
    let t = tempfile::tempdir().expect("tmp");
    let d = Daemon::for_tests(t.path(), None, true);
    d.core
        .lock()
        .expect("core")
        .generate_identity()
        .expect("identity");
    let last = |c: &Core| -> Option<String> {
        let mut e = kept::up_to(c.for_agents().ok()?, u64::MAX, 1).expect("events");
        e.pop().map(|e| e.kind)
    };
    for _ in 0..12 {
        let secret = UnlockSecret::KeyFileFromHeader;
        d.core.lock().expect("core").unlock(secret).expect("open");
        node_call(&d, Box::new(|_, _| Ok(Value::Null)))
            .await
            .expect("the node runs");
        let began = last(&d.core.lock().expect("core"));
        assert_eq!(began.as_deref(), Some("node.started"));
        let (core, done) = (d.core.clone(), Arc::new(AtomicBool::new(false)));
        let over = done.clone();
        let looks = std::thread::spawn(move || {
            let mut told_too_soon = 0;
            while !over.load(Ordering::SeqCst) {
                let kind = last(&core.lock().expect("core"));
                told_too_soon += u32::from(kind.as_deref() == Some("node.stopped"));
                std::thread::sleep(Duration::from_micros(20));
            }
            told_too_soon
        });
        d.lock_with_node(LockReason::Explicit)
            .await
            .expect("locked");
        done.store(true, Ordering::SeqCst);
        assert_eq!(looks.join().expect("thread"), 0);
    }
}

/// EL7: a place in another log, or one this log never had.
#[tokio::test]
async fn el7_another_log() {
    let mut w = World::with_contacts(&["bob"], 37);
    let (alice, bob) = (w.npub("alice"), w.npub("bob"));
    let agent = w.token("a", &[("read", &bob)], 20);
    w.of("bob", "send_message", json!({"to": alice, "text": "hello"}))
        .expect("send");
    w.run(2 * MIN);
    let (run, end) = (w.run_id(), w.last_event());
    assert_eq!(run.len(), 16);
    for by in [None, Some(agent)] {
        let all = all(&w, by).await;
        assert!(!all.is_empty());
        for p in [
            json!({"run": "00".repeat(8), "since": end}),
            json!({"run": "00".repeat(8), "since": 0}),
            json!({"run": "", "since": 3}),
            json!({"run": run, "since": end + 1}),
            json!({"since": end + 1}),
            json!({"since": 1_u64 << 63}),
            json!({"since": u64::MAX}),
        ] {
            let mut waits = p.clone();
            waits["timeout_ms"] = json!(60_000);
            let v = ask(&w, by, waits).await.expect("events");
            assert_eq!(missed(&v), (true, false), "{p}");
            assert_eq!((events(&v), &v["next"]), (&all, &json!(end)), "{p}");
            assert_eq!(v["run"], run.as_str());
        }
        for p in [
            json!({"run": run, "since": end}),
            json!({"since": end}),
            json!({"run": run, "since": 0}),
            json!({"run": run.to_owned()}),
            json!({}),
        ] {
            let v = ask(&w, by, p.clone()).await.expect("events");
            assert_eq!(missed(&v), (false, false), "{p}");
            let want = if p["since"] == end { &[][..] } else { &all };
            assert_eq!(events(&v), want, "{p}");
        }
    }
}

/// EL9: where a program begins.
#[tokio::test]
async fn el9_the_last() {
    let mut w = World::with_contacts(&["bob", "carol"], 39);
    let (alice, bob) = (w.npub("alice"), w.npub("bob"));
    let gb = w.conversations("alice", "bob").remove(0);
    let gc = w.conversations("alice", "carol").remove(0);
    let agent = w.token("a", &[("read", &bob)], 20);
    for k in 0..5 {
        w.of(
            "bob",
            "send_message",
            json!({"to": alice, "text": format!("{k}")}),
        )
        .expect("send");
    }
    w.run(2 * MIN);
    w.many(600, &gc);
    for by in [None, Some(agent)] {
        let (all, end) = (all(&w, by).await, w.last_event());
        assert!(all.len() > 5);
        for n in [0, 3, 1000] {
            let v = ask(&w, by, json!({"last": n})).await.expect("events");
            assert_eq!(missed(&v), (false, false));
            assert_eq!(events(&v), &all[all.len().saturating_sub(n)..], "{n}");
            assert_eq!((&v["next"], &v["run"]), (&json!(end), &json!(w.run_id())));
        }
        // what comes after that answer is the first it gets
        w.many(3, &gc);
        w.many(1, &gb);
        let mut p = Program::from(by, end);
        p.goes_on(&w).await;
        let heard: Vec<_> = p.heard.iter().map(|e| e["id"].as_u64()).collect();
        let want = if by.is_none() { end + 1 } else { end + 4 };
        assert_eq!(heard, (want..=end + 4).map(Some).collect::<Vec<_>>());

        for p in [
            json!({"last": 1001}),
            json!({"last": -1}),
            json!({"last": 1, "since": 1}),
            json!({"last": 1, "run": w.run_id()}),
            json!({"last": 1, "limit": 1}),
        ] {
            let e = ask(&w, by, p.clone()).await.expect_err("refused");
            assert_eq!(e.app_code(), Some("invalid_params"), "{p}");
        }
    }
}

/// EL11: an agent that is far behind, and may see nothing on the way.
#[tokio::test(flavor = "multi_thread")]
async fn el11_a_long_way_back() {
    let mut w = World::with_contacts(&["bob", "carol"], 311);
    let bob = w.npub("bob");
    let gb = w.conversations("alice", "bob").remove(0);
    let gc = w.conversations("alice", "carol").remove(0);
    let agent = w.token("a", &[("read", &bob)], 20);
    let from = json!({"since": w.last_event()});
    w.many(100_000, &gc);
    w.many(1, &gb);
    // somebody else wants the core
    let (d, done) = (w.d.clone(), Arc::new(AtomicBool::new(false)));
    let over = done.clone();
    let other = std::thread::spawn(move || {
        let (mut times, mut was_free) = (0, true);
        while !over.load(Ordering::SeqCst) {
            let free = d.core.try_lock().is_ok();
            times += u32::from(free && !was_free);
            was_free = free;
            std::thread::sleep(Duration::from_micros(100));
        }
        times
    });
    let t = Instant::now();
    let v = ask(&w, Some(agent), from.clone()).await.expect("events");
    let took = t.elapsed();
    done.store(true, Ordering::SeqCst);
    let times = other.join().expect("thread");
    println!("EL11: 100 000 events in {took:?}, the core was free again {times} times");
    assert_eq!(events(&v).len(), 1);
    assert_eq!(events(&v)[0]["group"], gb.as_str());
    assert_eq!(v["next"], w.last_event());
    assert!(took < Duration::from_secs(30), "{took:?}");
    assert!(times >= 100, "{times}");

    // that was its time; how much of it was counted depends on who else wants
    // the processor
    let left = w.d.agents.node_time_left(&agent);
    assert!(left < 4.99, "{left} s of 5");
    let (used, now) = (Duration::from_secs(6), w.d.agents.clock());
    w.d.agents.used_node(&agent, used, now);
    let e = ask(&w, Some(agent), from.clone()).await;
    assert_eq!(e.expect_err("used up").app_code(), Some("rate_limited"));
    let last = json!({"last": 0});
    let e = ask(&w, Some(agent), last.clone())
        .await
        .expect_err("nor this");
    assert_eq!(e.app_code(), Some("rate_limited"));
    ask(&w, None, last).await.expect("the owner");
    ask(&w, None, from).await.expect("the owner");
}

/// EL10, when it is written: at once, then no more than one a minute.
#[test]
fn el10_once_a_minute() {
    let t = Instant::now();
    let s = |n: u64| t + Duration::from_secs(n);
    let mut owed = Owed::default();
    let mut wrote = Vec::new();
    let mut pay = |owed: &mut Owed, at: u64, works: bool| {
        owed.pay(s(at), |why| {
            wrote.push((at, why.to_owned(), works));
            works
        });
    };
    pay(&mut owed, 0, true);
    assert_eq!(owed.when(s(0)), None);
    owed.note("a");
    assert_eq!(owed.when(s(5)), Some(s(5)));
    pay(&mut owed, 5, true);
    pay(&mut owed, 6, true);
    // two within the minute: one for both, when it is over
    owed.note("b");
    owed.note("c");
    assert_eq!(owed.when(s(7)), Some(s(65)));
    for at in [7, 30, 64, 65, 66] {
        pay(&mut owed, at, true);
    }
    // it could not be written: again in a minute
    owed.note("d");
    pay(&mut owed, 200, false);
    assert_eq!(owed.when(s(201)), Some(s(260)));
    for at in [201, 259, 260, 400] {
        pay(&mut owed, at, true);
    }
    // the node stops: now or never
    owed.note("e");
    assert!(!owed.settle(|_| false));
    assert!(owed.settle(|why| why == "e"));
    assert!(owed.settle(|_| panic!("nothing is owed")));
    let want = [
        (5, "a", true),
        (65, "b", true),
        (200, "d", false),
        (260, "d", true),
    ];
    assert_eq!(
        wrote,
        want.map(|(at, why, works)| (at, why.to_owned(), works))
    );
}

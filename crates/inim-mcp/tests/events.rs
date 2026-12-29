//! Rows ME1 … of docs/plans/p6-test-matrix.md that need no inimd: the extension
//! Events of MCP over the log of somebody who answers as inimd does. What needs
//! one is in crates/inimd/tests/mcp.rs.

mod client;
mod fake;

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use inim_ipc::api::EVENTS;
use inim_ipc::schema::{self, Ty};
use serde_json::{Value, json};

use crate::client::{Mcp, NEW, OLD};
use crate::fake::*;

const S: Duration = Duration::from_secs(1);
const EVENTS_OF_MCP: &str = "io.modelcontextprotocol/events";

const KINDS: [&str; 11] = [
    "message",
    "message.queued",
    "message.withdrawn",
    "message.delivery",
    "message.not_delivered",
    "enrollment.request",
    "enrollment.established",
    "enrollment.failed",
    "enrollment.met",
    "invitation.expired",
    "approval.resolved",
];

// ---- a log as inimd has one -------------------------------------------------------

struct Rows {
    run: String,
    dropped: u64,
    last: u64,
    events: Vec<Value>,
    /// How calls end while it is not there.
    trouble: Option<fn() -> Reply>,
}

#[derive(Clone)]
struct Log(Arc<(Mutex<Rows>, Condvar)>);

fn now() -> u64 {
    let t = SystemTime::now().duration_since(UNIX_EPOCH).expect("time");
    u64::try_from(t.as_millis()).expect("milliseconds")
}

impl Log {
    fn new() -> Log {
        let rows = Rows {
            run: "ab".repeat(8),
            dropped: 0,
            last: 0,
            events: Vec::new(),
            trouble: None,
        };
        Log(Arc::new((Mutex::new(rows), Condvar::new())))
    }

    fn change<T>(&self, f: impl FnOnce(&mut Rows) -> T) -> T {
        let t = f(&mut self.0.0.lock().expect("lock"));
        self.0.1.notify_all();
        t
    }

    fn push_at(&self, at: u64, kind: &str, more: Value) -> u64 {
        self.change(|r| {
            r.last += 1;
            let mut e = more;
            (e["id"], e["at"], e["type"]) = (json!(r.last), json!(at), json!(kind));
            r.events.push(e);
            r.last
        })
    }

    fn push(&self, kind: &str, more: Value) -> u64 {
        self.push_at(now(), kind, more)
    }

    /// Bob wrote in conversation `group`.
    fn message(&self, group: &str) -> u64 {
        let text = "0f".repeat(32);
        self.push(
            "message",
            json!({"group": group, "author": bob(), "app_event_id": text, "kind": 9}),
        )
    }

    fn drop_up_to(&self, n: u64) {
        self.change(|r| {
            r.events.retain(|e| e["id"].as_u64().expect("id") > n);
            r.dropped = n;
        });
    }

    /// The cursor after event `n`, as `inim-mcp` writes it.
    fn cursor(&self, n: u64) -> Value {
        json!(format!("{}:{n}", self.0.0.lock().expect("lock").run))
    }

    fn trouble(&self) -> Option<Reply> {
        self.0.0.lock().expect("lock").trouble.map(|t| t())
    }

    /// The answer to `wait_events`.
    fn wait(&self, p: &Value) -> Reply {
        let mut r = self.0.0.lock().expect("lock");
        let page = |r: &Rows, events: Vec<Value>, next: u64, reset: bool, gap: bool| {
            Good(json!({"run": r.run, "reset": reset, "gap": gap, "events": events, "next": next}))
        };
        if p["last"] == 0 {
            return page(&r, Vec::new(), r.last, false, false);
        }
        let limit = p["limit"].as_u64().unwrap_or(500) as usize;
        let until = Instant::now() + Duration::from_millis(p["timeout_ms"].as_u64().unwrap_or(0));
        loop {
            if let Some(t) = r.trouble {
                return t();
            }
            let mut since = p["since"].as_u64().unwrap_or(0);
            let reset = (!p["run"].is_null() && p["run"] != r.run) || since > r.last;
            if reset {
                since = 0;
            }
            let gap = since < r.dropped;
            let after = |e: &&Value| e["id"].as_u64().expect("id") > since;
            let events: Vec<Value> = r.events.iter().filter(after).take(limit).cloned().collect();
            let left = until.saturating_duration_since(Instant::now());
            if !events.is_empty() || reset || gap || left.is_zero() {
                let end = if events.len() == limit {
                    None
                } else {
                    Some(r.last)
                };
                let next = end.or_else(|| events.last().and_then(|e| e["id"].as_u64()));
                return page(&r, events, next.expect("a number"), reset, gap);
            }
            r = self.0.1.wait_timeout(r, left).expect("lock").0;
        }
    }
}

fn info(rights: &[Value]) -> Value {
    json!({"api_version": 1, "state": "unlocked", "agent": {"rights": rights}})
}

/// Somebody with this log, for a token with these rights.
fn inimd(log: &Log, rights: &[&str]) -> Fake {
    let rights: Vec<Value> = rights.iter().map(|r| json!({"capability": r})).collect();
    with_rights(log, rights)
}

fn with_rights(log: &Log, rights: Vec<Value>) -> Fake {
    let log = log.clone();
    Fake::new(move |m, p, _| match (log.trouble(), m) {
        (Some(t), _) => t,
        (_, "hello" | "info") => Good(info(&rights)),
        (_, "wait_events") => log.wait(p),
        _ => Gone,
    })
}

/// Somebody, by a letter of the alphabet of npubs.
fn npub(letter: &str) -> String {
    format!("npub1{}", letter.repeat(58))
}

fn bob() -> String {
    npub("q")
}

/// The streams of one program, as it hears them.
struct Stream {
    id: u64,
    /// The last cursor it was told.
    cursor: Value,
}

impl Stream {
    /// Begins and hears that it has: whether something is missing.
    #[track_caller]
    fn begins(m: &mut Mcp, params: Value) -> (Stream, bool) {
        let id = m.ask("events/stream", params);
        let mut s = Stream {
            id,
            cursor: Value::Null,
        };
        let v = s.hears(m, "active");
        (s, v["truncated"].as_bool().expect("truncated"))
    }

    #[track_caller]
    fn hears(&mut self, m: &mut Mcp, what: &str) -> Value {
        let v = m.hears_of(self.id, what);
        if !v["cursor"].is_null() {
            self.cursor = v["cursor"].clone();
        }
        v
    }

    /// The numbers of the next `n` events.
    #[track_caller]
    fn numbers(&mut self, m: &mut Mcp, n: usize) -> Vec<u64> {
        (0..n).map(|_| number(&self.hears(m, "event"))).collect()
    }

    /// Nothing comes for a moment.
    #[track_caller]
    fn silent(&self, m: &mut Mcp) {
        assert_eq!(m.hears(self.id, S / 2), None);
    }
}

/// The number of an event in the log.
#[track_caller]
fn number(e: &Value) -> u64 {
    let id = e["eventId"].as_str().expect("eventId");
    let n = id.split_once(':').expect("a place").1;
    n.parse().expect("a number")
}

#[track_caller]
fn refused(m: &mut Mcp, method: &str, params: Value) -> Value {
    let id = m.ask(method, params);
    let v = m.answer(id);
    assert!(v["result"].is_null(), "{method}: {v}");
    v["error"].clone()
}

fn events(v: &Value) -> &[Value] {
    v["events"].as_array().expect("events")
}

// ---- the rows ------------------------------------------------------------------------

/// ME1: a program of the age that has extensions is told of this one, and one
/// of before is not: to it these methods are not there, and nothing else is
/// different.
#[test]
fn me1_who_is_told_of_it() {
    let f = inimd(&Log::new(), &["read"]);
    let (mut new, is) = Mcp::begin(f.command(), NEW);
    let offered = json!({ EVENTS_OF_MCP: {} });
    assert_eq!(is["capabilities"]["extensions"], offered);
    for method in ["events/subscribe", "events/unsubscribe"] {
        let e = refused(&mut new, method, json!({"name": "message"}));
        assert_eq!(e["code"], -32026, "{method}");
        let which = json!({"feature": "deliveryMode", "value": "webhook"});
        assert_eq!(e["data"], which, "{method}");
    }
    let none = |m: &mut Mcp, method: &str| {
        let e = refused(m, method, json!({"name": "message", "cursor": null}));
        assert_eq!(
            (&e["code"], &e["message"]),
            (&json!(-32601), &json!(method))
        );
    };
    none(&mut new, "events/what");
    for version in [OLD, "2025-11-25"] {
        let (mut old, was) = Mcp::begin(f.command(), version);
        let tools = json!({"tools": {}});
        assert_eq!(was["capabilities"], tools, "{version}");
        for method in [
            "events/list",
            "events/poll",
            "events/stream",
            "events/subscribe",
        ] {
            none(&mut old, method);
        }
        assert_eq!(old.names(), new.names());
    }
}

/// Whether something of this type can be any text.
fn is_text(t: &Ty) -> bool {
    match t {
        Ty::Str | Ty::Free => true,
        Ty::Or(t) | Ty::List(t) => is_text(t),
        Ty::Any(all) => all.iter().any(is_text),
        Ty::Obj(f) | Ty::Open(f) => f.iter().any(|f| is_text(&f.ty)),
        Ty::Shape(s) => is_text(&s.ty),
        Ty::Hex(_) | Ty::Npub | Ty::Bool | Ty::Num | Ty::Word(_) => false,
    }
}

/// ME2: which events there are is said with the words of the API's table, and
/// each token is shown those it can be told of.
#[test]
fn me2_the_types() {
    let log = Log::new();
    let f = inimd(
        &log,
        &["read", "send", "invite.create", "approvals.resolve"],
    );
    let mut m = Mcp::start(f.command());
    let list = m.request("events/list", json!({}));
    assert_eq!(list["resultType"], "complete");
    assert!(list["nextCursor"].is_null());
    for t in events(&list) {
        let name = t["name"].as_str().expect("name");
        let spec = EVENTS.iter().find(|e| e.name == name).expect("of the API");
        let says = t["description"].as_str().expect("description");
        assert!(says.starts_with(spec.summary), "{name}");
        assert!(says.len() <= 400, "{name}: {} bytes", says.len());
        assert!(t["title"].as_str().expect("title").starts_with("INIM: "));
        assert_eq!(t["delivery"], json!(["push", "poll"]));
        assert_eq!(t["payloadSchema"], schema::fields(spec.fields), "{name}");
        // what one can ask for is what the event says
        let input = &t["inputSchema"];
        assert_eq!(input["additionalProperties"], false, "{name}");
        assert!(
            input["required"].is_null(),
            "{name}: nothing has to be given"
        );
        for by in input["properties"].as_object().expect("properties").keys() {
            assert!(spec.fields.iter().any(|f| f.name == by), "{name}: {by}");
        }
        // An event wakes a model: nothing that others wrote is in it, not even
        // the name somebody has given himself. These are INIM's own words.
        for f in spec.fields {
            let ours = ["approval", "method", "error", "reason"].contains(&f.name);
            assert!(
                ours || !is_text(&f.ty),
                "{name}: {} may be anything",
                f.name
            );
        }
    }
    let of_texts = &events(&list)[3];
    assert_eq!(of_texts["name"], "message.delivery");
    let state = &of_texts["inputSchema"]["properties"]["state"];
    assert_eq!(state["default"], "failed");
    let names = |m: &mut Mcp| -> Vec<String> {
        let list = m.request("events/list", json!({}));
        let names = events(&list).iter().map(|t| t["name"].as_str());
        names.map(|n| n.expect("name").to_owned()).collect()
    };
    assert_eq!(names(&mut m), KINDS);
    let mine = ["approval.resolved"];
    for (right, more) in [
        (
            "read",
            &["message", "message.queued", "message.withdrawn"][..],
        ),
        ("send", &["message.delivery", "message.not_delivered"]),
        (
            "invite.create",
            &[
                "enrollment.request",
                "enrollment.established",
                "enrollment.failed",
                "enrollment.met",
                "invitation.expired",
            ],
        ),
        (
            "invite.accept",
            &[
                "enrollment.established",
                "enrollment.failed",
                "enrollment.met",
            ],
        ),
        (
            "search",
            &[
                "enrollment.established",
                "enrollment.failed",
                "enrollment.met",
            ],
        ),
        (
            "contacts.manage",
            &["enrollment.established", "enrollment.failed"],
        ),
        ("approvals.resolve", &["enrollment.request"]),
        ("admin", &["enrollment.established", "enrollment.failed"]),
    ] {
        let f = inimd(&log, &[right]);
        let shown = names(&mut Mcp::start(f.command()));
        assert_eq!(shown, [more, &mine].concat(), "{right}");
    }
    let f = inimd(&log, &[]);
    assert_eq!(names(&mut Mcp::start(f.command())), mine);
    // nobody to ask, or nobody who answers: all of them, and soon
    for f in [Fake::nobody(), Fake::new(|_, _, _| Silence)] {
        let mut m = Mcp::start(f.command());
        let t = Instant::now();
        assert_eq!(names(&mut m), KINDS);
        // (a call that nobody answers waits a minute)
        assert!(t.elapsed() < 15 * S, "{:?}", t.elapsed());
    }
    assert_eq!(
        refused(&mut m, "events/list", json!({"cursor": "x"}))["code"],
        -32602
    );
}

/// ME3: a stream says first that it is there, and then of each event that was
/// asked for what the API says of it, and of no other.
#[test]
fn me3_a_stream() {
    let log = Log::new();
    let f = inimd(&log, &["read", "send"]);
    let mut m = Mcp::start(f.command());
    log.message("aa");
    let id = m.ask("events/stream", json!({"name": "message"}));
    let v = m.hears_of(id, "active");
    let whose = json!({ crate::client::SUBSCRIPTION: id });
    let begins = json!({"cursor": log.cursor(1), "truncated": false, "heartbeatMs": 30_000,
        "_meta": whose});
    assert_eq!(v, begins);
    let before = now();
    log.push("message.delivery", json!({"group": "aa", "state": "sent"}));
    let n = log.message("aa");
    let e = m.hears_of(id, "event");
    let data = json!({"group": "aa", "author": bob(), "app_event_id": "0f".repeat(32), "kind": 9});
    let place = log.cursor(n);
    let when = e["timestamp"].as_str().expect("timestamp").to_owned();
    let is = json!({"eventId": place, "name": "message", "timestamp": when, "data": data,
        "cursor": place, "_meta": whose});
    assert_eq!(e, is);
    let at = date_ms(&when);
    assert!((before..=now()).contains(&at), "{when}");

    // each stream hears its own, by its id, which may be a word
    let named = |by: Value| json!({"name": "message", "arguments": by});
    let (mut in_bb, _) = Stream::begins(&mut m, named(json!({"group": "bb"})));
    let (mut of_carol, _) = Stream::begins(&mut m, named(json!({"author": npub("p")})));
    // of its own texts only those that did not arrive, unless it wants more
    let (mut failed, _) = Stream::begins(&mut m, json!({"name": "message.delivery"}));
    let sent = json!({"name": "message.delivery", "arguments": {"state": "sent"}});
    let (mut sent, _) = Stream::begins(&mut m, sent);
    let word = json!({"jsonrpc": "2.0", "id": "a word", "method": "events/stream", "params": {
        "name": "message.not_delivered", "arguments": {}, "_meta": m.meta()}});
    m.write(&word);
    let v = m.next(60 * S).expect("something");
    assert_eq!(
        v["params"]["_meta"][crate::client::SUBSCRIPTION],
        "a word",
        "{v}"
    );
    let in_aa = log.message("aa");
    let other = log.message("bb");
    let left = log.push("message.delivery", json!({"group": "aa", "state": "sent"}));
    let lost = log.push(
        "message.delivery",
        json!({"group": "aa", "state": "failed"}),
    );
    let carols = json!({"group": "bb", "author": npub("p"), "app_event_id": "ee", "kind": 9});
    let carols = log.push("message", carols);
    let nobody = log.push("message.not_delivered", json!({"group": "aa"}));
    assert_eq!(in_bb.numbers(&mut m, 2), [other, carols]);
    assert_eq!(of_carol.numbers(&mut m, 1), [carols]);
    assert_eq!(failed.numbers(&mut m, 1), [lost]);
    assert_eq!(sent.numbers(&mut m, 1), [left]);
    let mut all = Stream {
        id,
        cursor: Value::Null,
    };
    assert_eq!(all.numbers(&mut m, 3), [in_aa, other, carols]);
    for s in [&all, &in_bb, &of_carol, &failed, &sent] {
        s.silent(&mut m);
    }
    let v = m.early().pop().expect("the last stream's");
    assert_eq!(v["params"]["_meta"][crate::client::SUBSCRIPTION], "a word");
    assert_eq!(number(&v["params"]), nobody);
}

/// Unix milliseconds of an RFC 3339 time in UTC with milliseconds; the days
/// are counted one by one.
#[track_caller]
fn date_ms(s: &str) -> u64 {
    let n = |r: std::ops::Range<usize>| s[r].parse::<u64>().expect("a number");
    let marks: String = s.chars().filter(|c| !c.is_ascii_digit()).collect();
    assert_eq!((s.len(), marks.as_str()), (24, "--T::.Z"), "{s}");
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let (year, month) = (n(0..4), n(5..7));
    let mut days: u64 = (1970..year).map(|y| 365 + u64::from(leap(y))).sum();
    let long = [
        31,
        28 + u64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    days += long.iter().take(month as usize - 1).sum::<u64>() + n(8..10) - 1;
    (((days * 24 + n(11..13)) * 60 + n(14..16)) * 60 + n(17..19)) * 1000 + n(20..23)
}

/// ME5: a program that asks again and again hears the same as one that is
/// told, piece by piece, and what is not for it does not hold it up.
#[test]
fn me5_poll() {
    let log = Log::new();
    let f = inimd(&log, &["read"]);
    let mut m = Mcp::start(f.command());
    log.message("aa");
    let poll = |cursor: &Value, most: Value| json!({"name": "message", "cursor": cursor, "maxEvents": most});
    let from_now = m.request("events/poll", json!({"name": "message"}));
    let is = json!({"resultType": "complete", "events": [], "cursor": log.cursor(1),
        "truncated": false, "hasMore": false, "nextPollMs": 10_000});
    assert_eq!(from_now, is);
    let start = json!({"name": "message", "cursor": from_now["cursor"]});
    let (mut told, _) = Stream::begins(&mut m, start);
    for k in 0..7 {
        log.message("aa");
        log.push("message.delivery", json!({"group": "aa", "k": k}));
    }
    // two at a time
    let (mut at, mut got, mut more) = (from_now["cursor"].clone(), Vec::new(), true);
    while more {
        let v = m.request("events/poll", poll(&at, json!(2)));
        assert!(events(&v).len() == 2 || v["hasMore"] == false, "{v}");
        assert_eq!(v["truncated"], false);
        got.extend_from_slice(events(&v));
        (at, more) = (v["cursor"].clone(), v["hasMore"] == true);
    }
    assert_eq!((got.len(), &at), (7, &log.cursor(15)));
    for e in got {
        let mut same = told.hears(&mut m, "event");
        let o = same.as_object_mut().expect("object");
        o.remove("cursor");
        o.remove("_meta");
        assert_eq!(same, e);
    }
    let v = m.request("events/poll", poll(&at, Value::Null));
    assert_eq!((events(&v).len(), &v["cursor"]), (0, &at));
    m.cancel(told.id);

    // 5 000 that are not for it: no poll takes long, and each goes on
    for _ in 0..5_000 {
        log.push("message.delivery", json!({"group": "aa"}));
    }
    let last = log.message("aa");
    f.until("the bell is gone", |f| f.connections() < 3);
    let mut polls = 0;
    let v = loop {
        let before = f.methods().len();
        let v = m.request("events/poll", poll(&at, Value::Null));
        assert!(f.methods().len() - before <= 5, "calls of one poll");
        at = v["cursor"].clone();
        polls += 1;
        if v["hasMore"] == false {
            break v;
        }
        assert_eq!(events(&v).len(), 0);
    };
    assert_eq!((polls, number(&events(&v)[0])), (3, last));
    // no more than 500 at once, whatever is asked for, and 100 if nothing is
    let from = at.clone();
    for _ in 0..600 {
        log.message("aa");
    }
    for (most, is) in [(json!(100_000), 500), (json!(1), 1), (Value::Null, 100)] {
        let v = m.request("events/poll", poll(&from, most));
        assert_eq!((events(&v).len(), &v["hasMore"]), (is, &json!(true)));
    }
}

/// ME6: where it begins: from now on, at a cursor, or no further back than was
/// asked for. Whenever something may be missing it says so and goes on.
#[test]
fn me6_where_it_begins() {
    let log = Log::new();
    let f = inimd(&log, &["read"]);
    let mut m = Mcp::start(f.command());
    let hour = 3_600_000;
    let message = |at| log.push_at(at, "message", json!({"group": "aa"}));
    let old: Vec<u64> = (0..3).map(|_| message(now() - 2 * hour)).collect();
    let new: Vec<u64> = (0..2).map(|_| message(now() - 1_000)).collect();
    let poll = |m: &mut Mcp, more: Value| {
        let mut p = json!({"name": "message"});
        for (k, v) in more.as_object().expect("object") {
            p[k] = v.clone();
        }
        let v = m.request("events/poll", p.clone());
        let polled: Vec<u64> = events(&v).iter().map(number).collect();
        // the same by push
        let (s, truncated) = Stream::begins(m, p);
        assert_eq!(v["truncated"], truncated);
        let mut told = Vec::new();
        while let Some((what, v)) = m.hears(s.id, S / 2) {
            // (it may say once more that something is missing)
            match what.as_str() {
                "event" => told.push(number(&v)),
                what => assert_eq!((what, &v["truncated"]), ("active", &json!(true))),
            }
        }
        assert_eq!(told, polled);
        m.cancel(s.id);
        (polled, truncated)
    };
    let from = log.cursor(0);
    // from now on: nothing of before, however old it may be
    for more in [
        json!({}),
        json!({"cursor": null}),
        json!({"cursor": null, "maxAgeMs": hour}),
    ] {
        assert_eq!(poll(&mut m, more), (vec![], false));
    }
    let all = [old.clone(), new.clone()].concat();
    assert_eq!(
        poll(&mut m, json!({ "cursor": from })),
        (all.clone(), false)
    );
    let week = json!({"cursor": from, "maxAgeMs": 168 * hour});
    assert_eq!(poll(&mut m, week), (all, false));
    let an_hour = json!({"cursor": from, "maxAgeMs": hour});
    assert_eq!(poll(&mut m, an_hour), (new.clone(), true));
    // nothing is left out of what comes after the cursor
    let later = json!({"cursor": log.cursor(3), "maxAgeMs": hour});
    assert_eq!(poll(&mut m, later), (new.clone(), false));
    let nothing = json!({"cursor": from, "maxAgeMs": 0});
    assert_eq!(poll(&mut m, nothing), (vec![], true));

    // inimd says that something may be missing
    let (mut s, _) = Stream::begins(&mut m, json!({"name": "message"}));
    let here = s.cursor.clone();
    let resync = log.push("resync", json!({"reason": "unclean_stop"}));
    let after = log.message("aa");
    let v = s.hears(&mut m, "active");
    assert_eq!(
        (&v["truncated"], &v["cursor"]),
        (&json!(true), &log.cursor(resync))
    );
    assert_eq!(v["heartbeatMs"], 30_000);
    assert_eq!(s.numbers(&mut m, 1), [after]);
    let v = m.request("events/poll", json!({"name": "message", "cursor": here}));
    assert_eq!((events(&v).len(), &v["truncated"]), (1, &json!(true)));

    // what came after the cursor has been dropped
    log.drop_up_to(4);
    assert_eq!(
        poll(&mut m, json!({ "cursor": from })),
        (vec![5, after], true)
    );
    // the log is another one: a stream hears of that and goes on
    log.change(|r| {
        (r.run, r.last, r.dropped) = ("cd".repeat(8), 2, 0);
        r.events.clear();
    });
    let v = s.hears(&mut m, "active");
    assert_eq!(
        (&v["truncated"], &v["cursor"]),
        (&json!(true), &log.cursor(2))
    );
    assert_eq!(poll(&mut m, json!({ "cursor": from })), (vec![], true));
    let first = log.message("aa");
    assert_eq!(s.numbers(&mut m, 1), [first]);
}

fn locked() -> Reply {
    Bad(
        json!({"code": -31010, "message": "the profile is locked", "data": {
        "code": "locked", "retry_after_s": 1}}),
    )
}

/// ME7: when inimd goes or says no, a stream tells it once and stays, and
/// loses nothing. One that has not begun yet waits a moment for an inimd that
/// was started together with its program, and then says what is the matter.
#[test]
fn me7_trouble() {
    let log = Log::new();
    let f = inimd(&log, &["read"]);
    let mut m = Mcp::start(f.command());
    let (mut s, _) = Stream::begins(&mut m, json!({"name": "message"}));
    let error = |e: &Value, code: &str| {
        assert_eq!(
            (&e["code"], &e["data"]["code"]),
            (&json!(-32603), &json!(code))
        );
        assert_eq!(e["data"]["message"], e["message"]);
        assert!(!e.to_string().contains("-310"), "a number of INIM's: {e}");
    };
    for (trouble, code) in [
        ((|| Gone) as fn() -> Reply, "unavailable"),
        (locked, "locked"),
    ] {
        log.change(|r| r.trouble = Some(trouble));
        let e = s.hears(&mut m, "error")["error"].take();
        error(&e, code);
        assert!(e["data"]["then"].is_null(), "there is nothing to do: {e}");
        // it says so once, however often it tries
        assert_eq!(m.hears(s.id, 7 * S), None);
        let missed = [log.message("aa"), log.message("aa")];
        log.change(|r| r.trouble = None);
        let t = Instant::now();
        assert_eq!(s.numbers(&mut m, 2), missed);
        assert!(t.elapsed() < 20 * S, "{:?}", t.elapsed());
        s.silent(&mut m);
    }

    // it has not begun
    let (from, name) = (s.cursor.clone(), json!("message"));
    log.change(|r| r.trouble = Some(locked));
    for method in ["events/poll", "events/stream"] {
        let e = refused(&mut m, method, json!({"name": name, "cursor": from}));
        error(&e, "locked");
        assert!(e["data"]["then"].is_string(), "{e}");
    }
    log.change(|r| r.trouble = Some(|| Gone));
    let e = refused(&mut m, "events/poll", json!({ "name": name }));
    error(&e, "unavailable");
    let t = Instant::now();
    let e = refused(&mut m, "events/stream", json!({ "name": name }));
    error(&e, "unavailable");
    assert!((5 * S..20 * S).contains(&t.elapsed()), "{:?}", t.elapsed());
    let id = m.ask("events/stream", json!({"name": name, "cursor": from}));
    let missed = log.message("aa");
    std::thread::sleep(S);
    log.change(|r| r.trouble = None);
    assert_eq!(m.hears_of(id, "active")["cursor"], from);
    assert_eq!(number(&m.hears_of(id, "event")), missed);
}

/// ME10: what is asked wrongly is refused with the number the extension has
/// for it and says why; inimd hears nothing of it.
#[test]
fn me10_wrong_requests() {
    let log = Log::new();
    let bobs = vec![json!({"capability": "read", "conversation": "aa"})];
    let f = with_rights(&log, bobs);
    let mut m = Mcp::start(f.command());
    for method in ["events/poll", "events/stream"] {
        for (params, code, says) in [
            (json!({}), -32602, "`name`"),
            (json!({"name": 1}), -32602, "`name`"),
            (json!({"name": "node.started"}), -32023, "node.started"),
            (json!({"name": "x".repeat(300)}), -32023, "x"),
            (
                json!({"name": "message", "arguments": []}),
                -32602,
                "`arguments`",
            ),
            (
                json!({"name": "message", "arguments": {"conv": "aa"}}),
                -32602,
                "no `conv` here; there is: group, author",
            ),
            (
                json!({"name": "message", "arguments": {"group": 7}}),
                -32602,
                "`group`",
            ),
            (
                json!({"name": "message", "arguments": {"author": "bob"}}),
                -32602,
                "`author`",
            ),
            (
                json!({"name": "message.delivery", "arguments": {"state": "gone"}}),
                -32602,
                "`state`",
            ),
            (json!({"name": "message", "cursor": 7}), -32602, "`cursor`"),
            (
                json!({"name": "message", "cursor": "7"}),
                -32602,
                "`cursor`",
            ),
            (
                json!({"name": "message", "cursor": "ab:7"}),
                -32602,
                "`cursor`",
            ),
            (
                json!({"name": "message", "cursor": format!("{}:07", "ab".repeat(8))}),
                -32602,
                "`cursor`",
            ),
            (
                json!({"name": "message", "maxAgeMs": -1}),
                -32602,
                "`maxAgeMs`",
            ),
            (
                json!({"name": "message", "maxEvents": 0}),
                -32602,
                "`maxEvents`",
            ),
            (
                json!({"name": "message", "heartbeatMs": 1.5}),
                -32602,
                "`heartbeatMs`",
            ),
        ] {
            let e = refused(&mut m, method, params.clone());
            assert_eq!(e["code"], code, "{method} {params}: {e}");
            let message = e["message"].as_str().expect("message");
            assert!(message.contains(says) && message.len() < 200, "{message}");
            let kind = match code {
                -32023 => json!({"kind": "event"}),
                _ => Value::Null,
            };
            assert_eq!(e["data"], kind);
        }
    }
    assert_eq!(f.methods(), Vec::<String>::new());
    // what the token cannot be told of
    for (params, needs) in [
        (json!({"name": "message.delivery"}), json!(["send"])),
        (
            json!({"name": "invitation.expired"}),
            json!(["invite.create"]),
        ),
        (
            json!({"name": "message", "arguments": {"group": "bb"}}),
            json!(["read"]),
        ),
    ] {
        for method in ["events/poll", "events/stream"] {
            let e = refused(&mut m, method, params.clone());
            assert_eq!((&e["code"], &e["data"]["needs"]), (&json!(-32024), &needs));
            assert_eq!(e["message"], "Forbidden");
        }
    }
    for by in [json!({"group": "aa"}), json!({"group": null}), Value::Null] {
        m.request("events/poll", json!({"name": "message", "arguments": by}));
    }
}

/// ME11: a stream that has nothing to say says so from time to time, as often
/// as was asked within its limits, and how far it has read.
#[test]
fn me11_heartbeats() {
    let log = Log::new();
    let f = inimd(&log, &["read"]);
    let mut m = Mcp::start(f.command());
    for (asked, given) in [(1_000_000_000, 300_000), (60_000, 60_000)] {
        let id = m.ask(
            "events/stream",
            json!({"name": "message", "heartbeatMs": asked}),
        );
        assert_eq!(m.hears_of(id, "active")["heartbeatMs"], given);
        m.cancel(id);
    }
    let id = m.ask(
        "events/stream",
        json!({"name": "message", "heartbeatMs": 1}),
    );
    assert_eq!(m.hears_of(id, "active")["heartbeatMs"], 5_000);
    // something to say
    for _ in 0..7 {
        std::thread::sleep(S);
        log.message("aa");
        m.hears_of(id, "event");
    }
    let mut said = Instant::now();
    // not for it
    let last = log.push("message.delivery", json!({"group": "aa"}));
    let whose = json!({ crate::client::SUBSCRIPTION: id });
    for _ in 0..2 {
        let v = m.hears_of(id, "heartbeat");
        assert_eq!(v, json!({"cursor": log.cursor(last), "_meta": whose}));
        // (a moment less: it was said before it was heard)
        let took = said.elapsed();
        assert!((9 * S / 2..15 * S).contains(&took), "{took:?}");
        said = Instant::now();
    }
}

/// ME14: whatever happens at inimd, the streams leave a token most of its
/// calls, and are told of everything soon.
#[test]
fn me14_a_burst() {
    let log = Log::new();
    let f = inimd(&log, &["read"]);
    let mut m = Mcp::start(f.command());
    for streams in [1, 16] {
        let mut all: Vec<Stream> = (0..streams)
            .map(|_| Stream::begins(&mut m, json!({"name": "message"})).0)
            .collect();
        // one alone comes at once
        std::thread::sleep(3 * S);
        let t = Instant::now();
        let one = log.message("aa");
        for s in &mut all {
            assert_eq!(s.numbers(&mut m, 1), [one]);
        }
        assert!(t.elapsed() < 5 * S, "{:?}", t.elapsed());
        let before = f.methods().len();
        let mut said = Vec::new();
        let began = Instant::now();
        let t = Instant::now();
        while t.elapsed() < 8 * S {
            said.push(log.message("aa"));
            std::thread::sleep(S / 100);
        }
        let t = Instant::now();
        let mut heard: HashMap<u64, Vec<u64>> = HashMap::new();
        for _ in 0..said.len() * all.len() {
            let v = m.next(60 * S).expect("an event");
            let of = &v["params"]["_meta"][crate::client::SUBSCRIPTION];
            let one = heard.entry(of.as_u64().expect("a stream")).or_default();
            one.push(number(&v["params"]));
        }
        assert!(t.elapsed() < 20 * S, "{:?}", t.elapsed());
        assert_eq!(heard.len(), all.len());
        assert!(
            heard.values().all(|h| *h == said),
            "not all, or not in order"
        );
        let calls = f.methods().len() - before;
        let took = began.elapsed().as_secs_f64();
        println!(
            "ME14: {streams} streams, {} events, {calls} calls in {took:.1} s",
            said.len()
        );
        // half of what a token has
        assert!(calls as f64 <= 20.0 + 5.0 * took, "{calls} calls in {took}");
        all.iter().for_each(|s| m.cancel(s.id));
        f.until("the bell is gone", |f| f.connections() < 3);
    }
}

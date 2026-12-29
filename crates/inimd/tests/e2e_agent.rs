//! An agent alone, over two real routers (Phase 6 patch P6.6): rows UA1 … UA7
//! of docs/plans/p6-test-matrix.md. Ignored: run by crates/ci/p4-stand.sh
//! (part `agent`) on a stand of its own, with the environment of
//! `e2e_full.rs`; its report is p4-agent.txt.
//!
//! Alice's inimd and Bob's run routers of their own, Carol's and Dave's are
//! attached to the stand's. Alice is led by the program of docs/agent-guide.md
//! and by a shell, Bob by `inim-mcp` with a script where a model would be, Carol
//! and Dave by a shell each. What the test kills it starts again, as systemd
//! does by the units of the guide, and that is all the help there is. **From the
//! end of UA1 to the end of UA5 nobody uses an owner's token**; the test looks
//! on with tokens that can only read.
//!
//! UA8 is made of the traces after the test: crates/ci/wp6-audit.py.

#[path = "../../inim-mcp/tests/client/mod.rs"]
mod client;
mod e2e_support;
mod programs;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use e2e_support::{alive, env, kill, out_dir, router_hash, wait};
use inim_ipc::Client;
use programs::{Home, Model, Service, Shell, Tracing, Unit, below, blocks, how, ours, the};
use serde_json::{Value, json};

/// Limits of the rows (seconds).
const READY_S: u64 = 60;
const MEET_S: u64 = 600;
const TALK_S: u64 = 300;
const REVOKED_S: u64 = 180;
/// After the last failure.
const AFTER_S: u64 = 600;
const STOP_S: u64 = 40;
/// How long nothing must happen: after a used invitation is used again, and
/// after somebody writes whose access was taken away.
const USED_S: u64 = 120;
const QUIET_S: u64 = 60;

/// UA5: so many questions, one every three seconds, and seven failures.
const QUESTIONS: u32 = 120;
const EVERY: Duration = Duration::from_secs(3);
const APART: Duration = Duration::from_secs(45);

/// What UA5 kills, in this order: her program has its place and its keys on
/// the disk, `inimd` its outbox and its log of events, a router the sessions
/// and tunnels; the server of a model is started by the model's program; and
/// at last the power goes, at both.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Program,
    HerInimd,
    HerRouter,
    Server,
    HisInimd,
    HisRouter,
}
use Part::{HerInimd, HerRouter, HisInimd, HisRouter, Program, Server};

const FAILURES: [(&str, &[Part]); 7] = [
    ("the program", &[Program]),
    ("her inimd", &[HerInimd]),
    ("both of them", &[Program, HerInimd]),
    ("her router", &[HerRouter]),
    ("his inim-mcp", &[Server]),
    ("his inimd", &[HisInimd]),
    (
        "everything",
        &[Program, HerInimd, HerRouter, Server, HisInimd, HisRouter],
    ),
];

// ---- the stand -----------------------------------------------------------------

/// Two hops, the two floodfills.
fn stand_options() -> Vec<String> {
    let wdir = PathBuf::from(env("INIM_STAND_WDIR"));
    let hash = |f: &str| router_hash(&wdir.join(f).join("data/router.info"));
    let peers = ["ff1", "ff2"].map(|f| inim_i2cp::base::b64_encode(&hash(f)));
    let options = [
        "inbound.length=2".to_owned(),
        "outbound.length=2".to_owned(),
        format!("explicitPeers={}", peers.join(",")),
    ];
    let options = options
        .into_iter()
        .flat_map(|o| ["--session-option".into(), o]);
    ["--test-net".into(), "77".into()]
        .into_iter()
        .chain(options)
        .collect()
}

/// Where a router inimd runs writes its log: with the traces, kept when the
/// part fails.
fn router_log(name: &str) -> PathBuf {
    PathBuf::from(env("INIM_STAND_TRACES")).join(format!("{name}.router.log"))
}

/// inimd by the unit of the guide, with a router of its own.
fn with_a_router(home: &Home, log: &Path) -> Service {
    let router = env("INIM_TEST_ROUTER");
    let here = [
        ("/usr/local/bin/inimd", e2e_support::BIN),
        ("/opt/inim/i2pd", router.as_str()),
    ];
    let seed = PathBuf::from(env("INIM_STAND_WDIR")).join("reseed.zip");
    let mut more = vec![
        "--reseed-file".to_owned(),
        seed.display().to_string(),
        "--router-log".into(),
        router_log(home.name).display().to_string(),
        "--router-loglevel".into(),
        "debug".into(),
    ];
    more.extend(stand_options());
    Service::start(home, &Unit::named("inimd.service"), &here, &more, log)
}

/// The same unit with the stand's router `cli` in place of one of its own.
fn attached(home: &Home, log: &Path) -> Service {
    let mut unit = Unit::named("inimd.service");
    unit.text = unit.text.replace(" --router /opt/inim/i2pd", "");
    let at = |s| {
        let dir = PathBuf::from(env("INIM_STAND_SOCKDIR"));
        dir.join(format!("cli-{s}.sock")).display().to_string()
    };
    let mut more = vec!["--router-i2cp".to_owned(), at("i2cp")];
    more.extend(["--router-control".to_owned(), at("ctl")]);
    more.extend(stand_options());
    let here = [("/usr/local/bin/inimd", e2e_support::BIN)];
    Service::start(home, &unit, &here, &more, log)
}

/// Waits for inimd of the last start: it says in its log that it is there.
fn up(s: &Service) -> bool {
    wait(READY_S, || {
        s.said().matches("inimd ready").count() == s.starts()
    })
}

/// The router of an inimd: it starts no other program.
fn router_of(s: &Service) -> Option<u32> {
    below(s.pid()?).first().map(|(pid, _)| *pid)
}

/// The profile by the commands of the guide as they stand there; the first is
/// the unit's. Then the tokens.
fn set_up(home: &Home, tokens: &[&str]) {
    let all = blocks("sh");
    let alone = all.iter().find(|s| s.starts_with("inim daemon start\n"));
    let its = alone.expect("On its own").lines().skip(1);
    let its: Vec<&str> = its.take_while(|l| !l.starts_with("inim agents")).collect();
    assert_eq!(its.len(), 2, "the profile, the identity: {its:?}");
    home.sh(&its.join("\n"));
    home.sh(&tokens.join("\n"));
}

// ---- looking on ----------------------------------------------------------------

/// A token at the socket.
struct Eyes {
    socket: PathBuf,
    token: PathBuf,
}

impl Eyes {
    /// With a token that can only read.
    fn new(home: &Home) -> Eyes {
        Eyes {
            socket: home.profile().join("inimd.sock"),
            token: home.dir.join("watch.token"),
        }
    }

    fn owner(home: &Home) -> Eyes {
        Eyes {
            token: home.profile().join("ipc.token"),
            ..Eyes::new(home)
        }
    }

    #[track_caller]
    fn ok(&self, method: &str, params: Value) -> Value {
        let token = std::fs::read_to_string(&self.token).expect("token");
        let c = Client::connect(&self.socket, Duration::from_secs(90));
        let mut c = c.expect("inimd");
        c.hello(token.trim(), "the test").expect("hello");
        let v = c.call(method, &params);
        v.unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    /// A list from its beginning to its end.
    #[track_caller]
    fn rows(&self, method: &str, mut params: Value) -> Vec<Value> {
        let mut all = Vec::new();
        loop {
            let v = self.ok(method, params.clone());
            all.extend_from_slice(inim_ipc::list_of(&v));
            if v["next"].is_null() {
                return all;
            }
            params["after"] = v["next"].clone();
        }
    }

    /// The conversations with a contact, those that are over too.
    fn conversations(&self, npub: &str) -> Vec<Value> {
        let all = self.rows("contacts.list", json!({}));
        let its = all.into_iter().find(|c| c["npub"] == npub);
        its.map_or(Vec::new(), |c| {
            c["conversations"].as_array().expect("a list").clone()
        })
    }

    fn talk(&self, conv: &str) -> Talk {
        let mut t = Talk::default();
        let mut said = BTreeMap::new();
        for m in self.rows(
            "messages.list",
            json!({"conv": conv, "after": 0, "limit": 200}),
        ) {
            let text = m["text"].as_str().unwrap_or("?").to_owned();
            let mine = m["direction"] == "out";
            t.marked &= m["untrusted"] != mine;
            let to = m["reply_to"].as_str().and_then(|id| said.get(id));
            t.named &= match text.strip_prefix(SAID) {
                Some(asked) => to.is_some_and(|t| t == asked),
                None => m["reply_to"].is_null(),
            };
            let id = m["app_event_id"].as_str().unwrap_or("?").to_owned();
            said.insert(id, text.clone());
            if mine {
                let to = m["delivery"].as_array().map_or(&[][..], Vec::as_slice);
                let there = |d: &Value| d["state"] == "delivered" || d["state"] == "read";
                t.waits += usize::from(to.is_empty() || !to.iter().all(there));
                t.ids
                    .insert(m["app_event_id"].as_str().unwrap_or("?").into());
                t.went.push(text);
            } else {
                t.came.push(text);
            }
        }
        t
    }
}

/// The texts of a conversation as one side has them.
struct Talk {
    came: Vec<String>,
    went: Vec<String>,
    /// The messages that went.
    ids: BTreeSet<String>,
    /// So many that went are not there yet.
    waits: usize,
    /// What the other wrote is `untrusted`, and nothing else is.
    marked: bool,
    /// Every answer says which text it answers, and no other text does (RP11).
    named: bool,
}

impl Default for Talk {
    fn default() -> Talk {
        Talk {
            came: Vec::new(),
            went: Vec::new(),
            ids: BTreeSet::new(),
            waits: 0,
            marked: true,
            named: true,
        }
    }
}

/// What the program of the guide says to a text.
fn answer(text: &str) -> String {
    format!("{SAID}{text}")
}

const SAID: &str = "You said: ";

/// Each of `want` once and nothing else: no text, or what is wrong.
fn once(what: &str, have: &[String], want: &[String]) -> String {
    let wanted: BTreeSet<&String> = want.iter().collect();
    let mut seen = BTreeSet::new();
    let more = have
        .iter()
        .filter(|t| !seen.insert(*t) || !wanted.contains(t));
    let more: Vec<&String> = more.collect();
    let missing: Vec<&String> = want.iter().filter(|t| !seen.contains(t)).collect();
    if missing.is_empty() && more.is_empty() {
        return String::new();
    }
    let some = |l: &[&String]| format!("{} {:?}", l.len(), &l[..l.len().min(3)]);
    let (missing, more) = (some(&missing), some(&more));
    format!("{what}: missing {missing}, too many or not asked for {more}; ")
}

/// Whether each question is at Alice once and its answer at Bob once, all
/// delivered, by `end`; else what is wrong.
fn settled(a: &Eyes, b: &Eyes, conv: &str, asked: &[String], end: Instant) -> Result<(), String> {
    let answers: Vec<String> = asked.iter().map(|q| answer(q)).collect();
    let mut wrong;
    loop {
        let (ta, tb) = (a.talk(conv), b.talk(conv));
        wrong = once("asked, at alice", &ta.came, asked)
            + &once("answered, at alice", &ta.went, &answers)
            + &once("asked, at bob", &tb.went, asked)
            + &once("answered, at bob", &tb.came, &answers);
        if ta.waits + tb.waits > 0 {
            wrong += &format!("not delivered: {} and {}; ", ta.waits, tb.waits);
        }
        if !(ta.marked && tb.marked) {
            wrong += "untrusted is wrong; ";
        }
        if !(ta.named && tb.named) {
            wrong += "an answer to something else; ";
        }
        if wrong.is_empty() {
            return Ok(());
        }
        if Instant::now() > end {
            return Err(wrong);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Median and longest of what the answers to these took; how many had none.
fn times(m: &Model, asked: &[String]) -> String {
    let all = asked.iter().map(|q| m.took(q, &answer(q)));
    let mut some: Vec<Duration> = all.flatten().collect();
    some.sort();
    let at = |i: usize| some.get(i).map_or(0.0, Duration::as_secs_f64);
    let (half, longest) = (at(some.len() / 2), at(some.len().saturating_sub(1)));
    let none = asked.len() - some.len();
    format!("answers after {half:.1} s (half of them), {longest:.1} s (the last), none {none}")
}

fn sleep_until(t: Instant) {
    std::thread::sleep(t.saturating_duration_since(Instant::now()));
}

fn left(end: Instant) -> u64 {
    end.saturating_duration_since(Instant::now()).as_secs()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

struct Rows(Vec<&'static str>);

impl Rows {
    fn row(&mut self, row: &'static str, ok: bool, facts: &str) {
        e2e_support::report("AGENT", "p4-agent.txt", row, ok, facts);
        if !ok {
            self.0.push(row);
        }
    }
}

/// UA5: a question every three seconds by the clock; one that was held up goes
/// as soon as it can. Then it listens until it has all answers.
fn asks(m: &mut Model, whom: &str, questions: &[String], asked: &AtomicU32) {
    let begin = Instant::now();
    for (k, q) in (0..).zip(questions) {
        let due = begin + EVERY * k;
        while Instant::now() < due {
            m.listens(due);
        }
        m.sends(whom, q);
        asked.store(k + 1, Ordering::Relaxed);
    }
    let end = m.until;
    questions.iter().all(|q| m.hears(&answer(q), end));
}

/// What an agent did, as the audit log has it.
struct Act {
    who: String,
    what: String,
    how: String,
    detail: Value,
}

/// An audit log since `mark`.
struct Audit {
    acts: Vec<Act>,
    /// How often the profile was opened by its key file.
    opened: usize,
    /// Rows that are nobody's of these.
    strange: Vec<String>,
}

impl Audit {
    fn of(owner: &Eyes, mark: u64) -> Audit {
        let names: BTreeMap<String, String> = owner
            .rows("agents.list", json!({}))
            .iter()
            .map(|a| (format!("agent:{}", s(&a["id"])), s(&a["name"])))
            // whoever looks on does nothing
            .filter(|(_, name)| name != "watch")
            .collect();
        let mut out = Audit {
            acts: Vec::new(),
            opened: 0,
            strange: Vec::new(),
        };
        for r in owner.rows("list_audit_log", json!({"limit": 200})) {
            if r["id"].as_u64() <= Some(mark) {
                continue;
            }
            let (actor, what) = (s(&r["actor"]), s(&r["action"]));
            match names.get(&actor) {
                Some(who) => out.acts.push(Act {
                    who: who.clone(),
                    what,
                    how: s(&r["outcome"]),
                    detail: serde_json::from_str(&s(&r["detail"])).unwrap_or(Value::Null),
                }),
                None if what == "profile.unlock" => out.opened += 1,
                None => out.strange.push(format!("{actor} {what}")),
            }
        }
        out
    }

    fn all(&self, who: &str, what: &str, how: &str) -> Vec<&Act> {
        let its = |a: &&Act| a.who == who && a.what == what && a.how == how;
        self.acts.iter().filter(its).collect()
    }

    /// Whether all these messages are ones that this agent sent.
    fn sent(&self, who: &str, ids: &BTreeSet<String>) -> bool {
        let sent = self.all(who, "send_message", "ok");
        let sent: BTreeSet<String> = sent.iter().map(|a| s(&a.detail["message"])).collect();
        !ids.is_empty() && ids.is_subset(&sent)
    }

    /// Whether a call of this agent was refused for want of `right`.
    fn refused(&self, who: &str, what: &str, right: &str) -> bool {
        let all = self.all(who, what, "refused");
        all.iter().any(|a| a.detail["needs"] == right)
    }
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("-").to_owned()
}

#[test]
#[ignore = "needs the fork stand (crates/ci/p4-stand.sh)"]
fn stand_agent() {
    let t = tempfile::Builder::new().prefix("ag").tempdir();
    let t = t.expect("tmp");
    let logs = out_dir().map_or(t.path().join("logs"), |o| o.join("agent"));
    std::fs::create_dir_all(&logs).expect("logs");
    let traces = PathBuf::from(env("INIM_STAND_TRACES"));
    let tracing = std::env::var("INIM_STAND_STRACE").ok().map(|cmd| Tracing {
        cmd: cmd.split_whitespace().map(str::to_owned).collect(),
        dir: traces.clone(),
    });
    let home = |name| Home::new(t.path(), name, tracing.clone());
    let [alice, bob, carol, dave] = ["alice", "bob", "carol", "dave"].map(home);
    let everybody = [&alice, &bob, &carol, &dave];
    let mut rows = Rows(vec![]);

    // UA1: four profiles as the guide makes them, and the last that the
    // owners do
    let t1 = Instant::now();
    let mut inimd_a = with_a_router(&alice, &logs.join("alice.log"));
    let mut there = up(&inimd_a);
    set_up(
        &alice,
        &[
            "inim agents create me --read all --send all --sends-per-minute 60 --token-file me.token",
            "inim agents create shell --allow invite.create --allow contacts.manage --token-file shell.token",
            "inim agents create watch --read all --token-file watch.token",
            "inim agents policy --auto-accept on",
        ],
    );
    // a floodfill takes one new connection from an address at a time
    std::thread::sleep(Duration::from_secs(7));
    let mut inimd_b = with_a_router(&bob, &logs.join("bob.log"));
    let mut inimd_c = attached(&carol, &logs.join("carol.log"));
    let mut inimd_d = attached(&dave, &logs.join("dave.log"));
    there &= up(&inimd_b) && up(&inimd_c) && up(&inimd_d);
    set_up(
        &bob,
        &[
            "inim agents create me --allow invite.accept --read own --send own --sends-per-minute 60 --token-file me.token",
            "inim agents create watch --read all --token-file watch.token",
        ],
    );
    for h in [&carol, &dave] {
        set_up(
            h,
            &[
                "inim agents create me --allow invite.accept --read own --send own --token-file me.token",
                "inim agents create watch --read all --token-file watch.token",
            ],
        );
    }
    let owners = everybody.map(Eyes::owner);
    let info = |o: &Eyes| o.ok("info", json!({}));
    let ready = wait(READY_S, || {
        let routers = owners[..2].iter();
        routers
            .map(info)
            .all(|v| v["transport"]["status"] == "ready")
            && owners
                .iter()
                .map(info)
                .all(|v| v["node"]["state"] == "running")
    });
    let ready_s = t1.elapsed().as_secs();
    let [na, nb, nc, nd] = owners.each_ref().map(|o| s(&info(o)["node"]["npub"]));
    // the program of the guide, by its unit
    std::fs::write(alice.dir.join("bot.py"), &blocks("python")[0]).expect("bot.py");
    let unit = Unit::named("bot.service");
    let mut bot = Service::start(&alice, &unit, &[], &[], &logs.join("alice.bot.log"));
    // for wp6-audit.py: the programs and the profiles
    let mut who = format!(
        "inimd {}\nprogram {}\n",
        e2e_support::BIN,
        unit.line(&[])[0]
    );
    for name in ["inim", "inim-mcp"] {
        who += &format!("{name} {}\n", ours(name));
    }
    for h in everybody {
        who += &format!("{} {}\n", h.name, h.profile().display());
    }
    std::fs::write(traces.join("profiles"), who).expect("profiles");
    let begun = wait(READY_S, || alice.dir.join("bot.state").exists());
    let marks = owners.each_ref().map(|o| {
        let last = o.ok("list_audit_log", json!({"limit": 1}));
        inim_ipc::list_of(&last)[0]["id"].as_u64().expect("id")
    });
    drop(owners);
    rows.row(
        "UA1",
        there && ready && begun,
        &format!("started={there} ready={ready} in {ready_s} s program_begun={begun}"),
    );
    assert!(rows.0.is_empty(), "nothing below can work");
    // of every start: what must not be in a log
    let owner_token = |h: &Home| {
        let t = std::fs::read_to_string(h.profile().join("ipc.token"));
        t.expect("token").trim().to_owned()
    };
    let mut tokens: Vec<String> = everybody.map(owner_token).to_vec();

    // UA2: an invitation that lets in by itself, and its URI is all Bob gets
    let t2 = Instant::now();
    let end = t2 + Duration::from_secs(MEET_S);
    let (eyes_a, eyes_b) = (Eyes::new(&alice), Eyes::new(&bob));
    let mut alice_s = Shell::new(&alice, "shell.token");
    let invite = |sh: &mut Shell| {
        let v = sh.ok(&["invite", "create", "--auto-accept", "--name", "Alice"]);
        s(&v["uri"])
    };
    let established = |npub: &str| {
        let npub = npub.to_owned();
        move |e: &Value| e["type"] == "enrollment.established" && e["npub"] == npub.as_str()
    };
    let uri = invite(&mut alice_s);
    let mut model = Model::new(&bob, "me.token", end);
    let met = model.accepts(&uri, "Bob");
    let heard = alice_s.hears(left(end), established(&nb)).is_some();
    let met_s = t2.elapsed().as_secs();
    let conv = met.as_ref().map(|(_, c)| c.clone()).unwrap_or_default();
    let one = |e: &Eyes, npub: &str| e.conversations(npub) == [json!(conv)];
    let same = one(&eyes_a, &nb) && one(&eyes_b, &na);
    rows.row(
        "UA2",
        met.is_some_and(|(n, _)| n == na) && heard && same && model.errors.is_empty(),
        &format!(
            "both hear of it={heard} one conversation, the same at both={same} in {met_s} s \
             errors={:?}",
            model.errors
        ),
    );
    assert!(rows.0.is_empty(), "nothing below can work");

    // UA4 (a) begins: Dave has got hold of the same invitation
    let mut dave_s = Shell::new(&dave, "me.token");
    let used_at = Instant::now();
    let accept = |sh: &mut Shell, uri: &str, name: &str| {
        let said = sh.run(&["invite", "accept", uri, "--name", name]);
        said.map(|_| ()).map_err(|e| e["data"].to_string())
    };
    let used = accept(&mut dave_s, &uri, "Dave");

    // UA3: a question, and the next one when the answer is there
    let end = Instant::now() + Duration::from_secs(TALK_S);
    let t3 = Instant::now();
    model.until = end;
    let mut asked: Vec<String> = (1..=20).map(|k| format!("ua3: question {k}")).collect();
    asked.iter().all(|q| {
        model.sends(&na, q);
        model.hears(&answer(q), end)
    });
    let r = settled(&eyes_a, &eyes_b, &conv, &asked, end);
    rows.row(
        "UA3",
        r.is_ok() && model.errors.is_empty(),
        &format!(
            "20 questions, each once, answered once, delivered: {r:?} in {} s; {}; errors={:?}",
            t3.elapsed().as_secs(),
            times(&model, &asked),
            model.errors
        ),
    );

    // UA4 (b): with one of her own Carol is let in, and has her text back
    let t4 = Instant::now();
    let end = t4 + Duration::from_secs(MEET_S);
    let uri_c = invite(&mut alice_s);
    let mut carol_s = Shell::new(&carol, "me.token");
    let let_in = accept(&mut carol_s, &uri_c, "Carol");
    let mut b = let_in.is_ok()
        && carol_s.hears(left(end), established(&na)).is_some()
        && alice_s.hears(left(end), established(&nc)).is_some();
    let hello = "ua4: hello, this is Carol";
    let conv_c = eyes_a.conversations(&nc).first().map(s).unwrap_or_default();
    let send = |sh: &mut Shell, to: &str, text: &str| {
        sh.run(&[
            "send",
            "--to",
            to,
            "--text",
            text,
            "--idempotency-key",
            text,
        ])
        .is_ok()
    };
    b = b && send(&mut carol_s, &na, hello);
    let has = |sh: &mut Shell, text: &str| {
        let v = sh.run(&["messages", &conv_c]).unwrap_or(Value::Null);
        let mut all = inim_ipc::list_of(&v).iter();
        all.any(|m| m["direction"] == "in" && m["text"] == text)
    };
    while b && !has(&mut carol_s, &answer(hello)) {
        b = carol_s
            .hears(left(end), |e| e["type"] == "message")
            .is_some();
    }
    let b_s = t4.elapsed().as_secs();
    // (c): her access is taken away
    let t4 = Instant::now();
    let revoked = alice_s.run(&["contacts", "revoke", &nc]).is_ok()
        && alice_s
            .hears(REVOKED_S, |e| {
                e["type"] == "revocation.changed"
                    && e["npub"] == nc.as_str()
                    && e["status"]["state"] == "router_confirmed"
            })
            .is_some();
    let c_s = t4.elapsed().as_secs();
    let late = "ua4: Carol, after her access was taken away";
    let wrote = send(&mut carol_s, &na, late);
    let end = Instant::now() + Duration::from_secs(QUIET_S);
    let on = "ua4: a question after that".to_owned();
    model.until = end;
    model.sends(&na, &on);
    let goes_on = model.hears(&answer(&on), end);
    asked.push(on);
    sleep_until(end);
    let talk_c = match conv_c.is_empty() {
        true => Talk::default(),
        false => eyes_a.talk(&conv_c),
    };
    let unheard = talk_c.came == [hello] && !has(&mut carol_s, &answer(late));
    let c = revoked && wrote && goes_on && unheard && eyes_a.conversations(&nc).is_empty();
    // (a): two minutes later Dave is nobody's contact
    sleep_until(used_at + Duration::from_secs(USED_S));
    alice_s.news(0);
    let heard = alice_s
        .heard
        .iter()
        .filter(|e| e.to_string().contains(&nd))
        .count();
    let nobody = eyes_a.conversations(&nd).is_empty()
        && dave_s.ok(&["contacts", "list"])["contacts"] == json!([])
        && !alice_s.ok(&["contacts", "list"]).to_string().contains(&nd);
    let a = used.is_ok() && nobody && heard == 0;
    // (d): each program calls what its token has no right for
    let mut bot_s = Shell::new(&alice, "me.token");
    let lacks = |r: Result<Value, Value>| {
        let e = r.err().unwrap_or(Value::Null);
        // `inim` has the error as inimd wrote it
        let e = if e["data"].is_object() {
            &e["data"]
        } else {
            &e
        };
        (e["code"] == "permission_denied").then(|| s(&e["needs"]))
    };
    let denied = [
        lacks(bot_s.run(&["invite", "create"])),
        lacks(alice_s.run(&["send", "--to", &nb, "--text", "ua4: not for a shell"])),
        lacks(model.call("inim_invite_create", json!({}))),
        lacks(carol_s.run(&["contacts", "revoke", &na])),
    ];
    let needs = ["invite.create", "send", "invite.create", "contacts.manage"];
    let d = denied
        .iter()
        .zip(needs)
        .all(|(d, n)| d.as_deref() == Some(n));
    let ua4 = format!(
        "(a) the used one used by dave={used:?}: nobody's contact={nobody}, events of him at \
         alice={heard}; (b) carol with one of her own={let_in:?}: let in and answered={b} in \
         {b_s} s; (c) router_confirmed={revoked} in {c_s} s, her later text unheard and \
         unanswered={unheard}, bob goes on={goes_on}; (d) lacking {denied:?}"
    );
    println!("UA4, before the audit logs: {} {ua4}", a && b && c && d);

    // UA5: two minutes and more of questions while everything dies
    let t5 = Instant::now();
    let questions: Vec<String> = (1..=QUESTIONS)
        .map(|k| format!("ua5: question {k}"))
        .collect();
    let before = (model.starts, model.again, model.repeated);
    let n = u32::try_from(FAILURES.len()).expect("few");
    model.until = t5 + APART * n + Duration::from_secs(READY_S + AFTER_S);
    let how_many = Arc::new(AtomicU32::new(0));
    let asker = {
        let (na, questions, how_many) = (na.clone(), questions.clone(), how_many.clone());
        std::thread::spawn(move || {
            asks(&mut model, &na, &questions, &how_many);
            model
        })
    };
    let mut alone = true;
    let mut replaced = true;
    let mut deaths: Vec<String> = Vec::new();
    let mut last_after = 0;
    for (k, (what, parts)) in (1..).zip(FAILURES) {
        sleep_until(t5 + APART * k);
        // nobody but the test ends anything
        alone &= bot.runs() && inimd_a.runs() && inimd_b.runs();
        last_after = how_many.load(Ordering::Relaxed);
        let pid = |p: Part, bot: &Service, a: &Service, b: &Service| match p {
            Program => bot.pid(),
            HerInimd => a.pid(),
            HisInimd => b.pid(),
            HerRouter => router_of(a),
            HisRouter => router_of(b),
            Server => the("inim-mcp", std::process::id()),
        };
        let old: Vec<Option<u32>> = parts
            .iter()
            .map(|p| pid(*p, &bot, &inimd_a, &inimd_b))
            .collect();
        old.iter().flatten().for_each(|p| kill(*p));
        let t = Instant::now();
        let mut dead = old.iter().all(Option::is_some);
        dead &= wait(10, || old.iter().flatten().all(|p| !alive(*p)));
        // RestartSec of the units; inimd starts its router, and the script
        // where a model would be its server
        std::thread::sleep(Duration::from_secs(1));
        for (part, service) in [
            (Program, &mut bot),
            (HerInimd, &mut inimd_a),
            (HisInimd, &mut inimd_b),
        ] {
            if parts.contains(&part) {
                service.again();
            }
        }
        let new = up(&inimd_a)
            && up(&inimd_b)
            && wait(READY_S, || {
                parts.iter().zip(&old).all(|(p, old)| {
                    let new = pid(*p, &bot, &inimd_a, &inimd_b);
                    new.is_some() && new != *old
                })
            });
        replaced &= dead && new;
        let s = t.elapsed().as_secs_f64();
        deaths.push(format!("{what} dead={dead} again={new} {s:.0} s"));
        tokens.extend([&alice, &bob].map(owner_token));
    }
    let last = Instant::now();
    let end = last + Duration::from_secs(AFTER_S);
    wait(left(end) + 30, || asker.is_finished());
    let heard_s = last.elapsed().as_secs();
    let asker = asker.is_finished().then(|| asker.join().ok()).flatten();
    let all: Vec<String> = asked.iter().chain(&questions).cloned().collect();
    let r = settled(&eyes_a, &eyes_b, &conv, &all, end);
    let settled_s = last.elapsed().as_secs();
    alone &= bot.runs() && inimd_a.runs() && inimd_b.runs();
    let Some(mut model) = asker else {
        rows.row("UA5", false, "the script of bob has not come to its end");
        panic!("rows failed: {:?}", rows.0);
    };
    // the end of UA5: from here on the owners look
    let owners = everybody.map(Eyes::owner);
    let audits = [0, 1, 2, 3].map(|i| Audit::of(&owners[i], marks[i]));
    let written = audits[0].refused("me", "invite.create", needs[0])
        && audits[0].refused("shell", "send_message", needs[1])
        && audits[1].refused("me", "invite.create", needs[2])
        && audits[2].refused("me", "contacts.revoke", needs[3]);
    rows.row(
        "UA4",
        a && b && c && d && written,
        &format!("{ua4}, in the audit logs={written}"),
    );
    let in_between = 0 < last_after && last_after < QUESTIONS;
    rows.row(
        "UA5",
        r.is_ok() && replaced && alone && in_between && model.errors.is_empty(),
        &format!(
            "{QUESTIONS} questions, each once, answered once, delivered: {r:?} {settled_s} s after \
             the last start; bob had the last answer {heard_s} s after it; {}; the last failure \
             after question {last_after}; nobody ended by itself={alone}; calls made again {}, \
             texts that had gone {}, inim-mcp started {} times; {}; errors={:?}",
            times(&model, &questions),
            model.again - before.1,
            model.repeated - before.2,
            model.starts - before.0 + 1,
            deaths.join(", "),
            model.errors
        ),
    );

    // UA6: whoever did something, and then everybody stops
    let mut errors = Vec::new();
    let mut waited = 0;
    for o in &owners {
        errors.push(info(o)["node"]["step_errors"].clone());
        waited += o.rows("approvals.list", json!({"settled": true})).len();
        let mut at = 0;
        loop {
            let v = o.ok("wait_events", json!({"since": at, "limit": 1000}));
            let news = v["events"].as_array().expect("events");
            let asks = |e: &&Value| {
                let ty = e["type"].as_str().unwrap_or("");
                ty == "enrollment.request" || ty.starts_with("approval.")
            };
            waited += news.iter().filter(asks).count();
            at = v["next"].as_u64().expect("next");
            if news.is_empty() {
                break;
            }
        }
    }
    let strange: Vec<&String> = audits.iter().flat_map(|a| &a.strange).collect();
    let opened = audits.each_ref().map(|a| a.opened);
    let starts = [&inimd_a, &inimd_b, &inimd_c, &inimd_d].map(|s| s.starts() - 1);
    let mut hers = eyes_a.talk(&conv).ids;
    hers.extend(talk_c.ids);
    let whole = audits[0].sent("me", &hers)
        && audits[0].all("shell", "invite.create", "ok").len() == 2
        && audits[0].all("shell", "contacts.revoke", "ok").len() == 1
        && audits[1].sent("me", &eyes_b.talk(&conv).ids)
        && audits[2].sent("me", &Eyes::new(&carol).talk(&conv_c).ids)
        && audits[1..]
            .iter()
            .all(|a| a.all("me", "invite.accept", "ok").len() == 1);
    let routers = [&inimd_a, &inimd_b].map(router_of);
    let server = model.end();
    let program = how(bot.stop(STOP_S));
    let mut all = [
        &mut bot,
        &mut inimd_a,
        &mut inimd_b,
        &mut inimd_c,
        &mut inimd_d,
    ];
    let codes: Vec<String> = all[1..].iter_mut().map(|s| how(s.stop(STOP_S))).collect();
    let gone = wait(10, || {
        all.iter_mut().all(|s| s.all_over()) && routers.iter().all(|p| p.is_some_and(|p| !alive(p)))
    });
    let left_over = below(std::process::id());
    let panics = all.iter().any(|s| {
        let said = s.said();
        said.contains("panicked") || said.contains("Traceback")
    });
    rows.row(
        "UA6",
        strange.is_empty()
            && opened == starts
            && whole
            && waited == 0
            && server == Some(0)
            // systemd ends a program so, and calls it a clean end
            && program == "signal 15"
            && codes.iter().all(|c| c == "0")
            && gone
            && left_over.is_empty()
            && !panics
            && errors.iter().all(|e| *e == 0),
        &format!(
            "since UA1: rows of nobody's token {strange:?}, profiles opened by their key file \
             {opened:?} of {starts:?} starts, each change of a program written down={whole}, \
             waited for a yes {waited}; ended: inim-mcp {server:?}, program {program}, inimd \
             {codes:?}, routers and earlier starts gone={gone}, left {left_over:?}; \
             panics={panics} step_errors {errors:?}"
        ),
    );

    // UA7: no log and no program has said what they wrote, who they are or
    // what lets one in
    let mut secrets: Vec<(&str, String)> = Vec::new();
    let said = asked.iter().chain(&questions).map(String::as_str);
    for q in said.chain([hello, late]) {
        secrets.push(("a text", q.to_owned()));
        secrets.push(("a text in hex", hex(q.as_bytes())));
    }
    tokens.push(alice.token("shell.token"));
    for h in everybody {
        tokens.extend(["me.token", "watch.token"].map(|f| h.token(f)));
        let key = std::fs::read_to_string(h.dir.join("inim.key")).expect("key file");
        let key = key.lines().filter(|l| l.len() >= 32).map(str::to_owned);
        secrets.extend(key.map(|k| ("a key file", k)));
    }
    let of_a_token = |t: &String| t.rsplit('.').next().expect("a part").to_owned();
    secrets.extend(tokens.iter().map(|t| ("a token", of_a_token(t))));
    for n in [&na, &nb, &nc, &nd] {
        let k = inim_core::identity::parse_npub(n).expect("npub");
        secrets.extend([("an npub", n.clone()), ("an npub in hex", hex(&k))]);
    }
    for u in [&uri, &uri_c] {
        let body = u.rsplit('/').next().expect("body");
        secrets.push(("an invitation", body.to_owned()));
    }
    let wdir = PathBuf::from(env("INIM_STAND_WDIR"));
    let mut files: Vec<PathBuf> = all.iter().skip(1).map(|s| s.log().to_owned()).collect();
    files.extend(["alice", "bob"].map(router_log));
    files.extend(["ff1", "ff2", "srv", "cli"].map(|r| wdir.join(format!("{r}.stdout"))));
    let read = |f: &PathBuf| {
        let b = std::fs::read(f).unwrap_or_default();
        (
            f.display().to_string(),
            String::from_utf8_lossy(&b).into_owned(),
        )
    };
    let mut texts: Vec<(String, String)> = files.iter().map(read).collect();
    let empty = texts.iter().filter(|(_, t)| t.is_empty()).count();
    let bytes: usize = texts.iter().map(|(_, t)| t.len()).sum();
    // these say little or nothing, and that is well
    texts.push(("the program of the guide".into(), bot.said()));
    texts.push(("inim-mcp".into(), model.stderr.clone()));
    let shells = [alice_s, bot_s, carol_s, dave_s].map(|sh| sh.stderr);
    texts.push(("inim".into(), shells.concat()));
    let mut found = BTreeSet::new();
    for (name, text) in &texts {
        for (what, secret) in &secrets {
            if text.contains(secret.as_str()) {
                found.insert(format!("{what} in {name}"));
            }
        }
    }
    rows.row(
        "UA7",
        found.is_empty() && empty == 0 && secrets.iter().all(|(_, s)| s.len() >= 12),
        &format!(
            "{} things looked for in {} logs ({bytes} bytes, {empty} empty) and what {} programs \
             said of errors: found {found:?}",
            secrets.len(),
            files.len(),
            texts.len() - files.len()
        ),
    );
    assert!(rows.0.is_empty(), "rows failed: {:?}", rows.0);
}

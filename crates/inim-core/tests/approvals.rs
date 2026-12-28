//! Calls of agents that wait for a yes, in the database (Phase 6 patch P6.3a,
//! ADR-015 §9): rows AP3 (what is left), AP8 (the event with the state), AP9
//! (an end) and AP10 (how many) of docs/plans/p6-test-matrix.md. The profile
//! from before, AP15: `agents.rs`.

use inim_core::CoreError;
use inim_core::agents::{self, AgentId, NewAgent};
use inim_core::approvals::{self, ALLOWED_S, Approval, Ask, LIVES_S, MAX_KNOWN_EACH, State, Tells};
use inim_core::events;
use inim_core::storage::migrations::{self, MIGRATIONS};
use rusqlite::Connection;

/// Unix milliseconds.
const NOW: u64 = 1_800_000_000_000;
const TEXT: &str = r#"{"to":"ab","text":"a secret"}"#;

fn db() -> Connection {
    let mut c = Connection::open_in_memory().expect("open");
    migrations::migrate(&mut c, MIGRATIONS, NOW / 1000).expect("migrate");
    c
}

fn agent(c: &Connection, name: &str) -> AgentId {
    let new = NewAgent {
        name: name.into(),
        sends_per_min: 20,
        expires_at: NOW,
        rights: vec![],
    };
    agents::create(c, NOW / 1000, &new).expect("agent").0.id
}

fn tells(kind: &'static str) -> impl FnOnce(&Approval) -> Tells {
    move |a| (kind, format!("{{\"n\":{},\"s\":\"{:?}\"}}", a.id, a.state))
}

fn asks(c: &Connection, agent: &AgentId, now: u64) -> Result<Approval, CoreError> {
    let a = Ask {
        agent,
        method: "send_message",
        capability: "send",
        conversation: Some(&[0xab]),
        peer: Some(&[7; 32]),
        params: TEXT,
        key: Some("k"),
    };
    approvals::ask(c, now, &a, tells("asked"))
}

fn ends(c: &Connection, now: u64, id: i64, state: State) -> bool {
    let outcome = Some(r#"{"reason":"r"}"#);
    approvals::settle(c, now, id, state, outcome, Some("owner"), tells("ended")).expect("settle")
}

/// The numbers of what is listed.
fn listed(c: &Connection, of: Option<&AgentId>, settled: usize) -> Vec<i64> {
    let l = approvals::list(c, of, settled).expect("list");
    l.iter().map(|a| a.id).collect()
}

/// What the log has: type, conversation, body.
fn told(c: &Connection) -> Vec<(String, Option<Vec<u8>>, String)> {
    let mut st = c
        .prepare("SELECT type, conversation, body FROM events ORDER BY seq")
        .expect("events");
    let rows = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .expect("events");
    rows.map(|r| r.expect("event")).collect()
}

/// AP3: once it is settled nothing of the call is left but what it was and
/// what became of it; and it is settled once.
#[test]
fn ap3_what_is_left() {
    let c = db();
    let a = agent(&c, "a");
    let settled = [
        State::Done,
        State::Failed,
        State::Unsure,
        State::Rejected,
        State::Withdrawn,
        State::Expired,
    ];
    for state in settled {
        let id = asks(&c, &a, NOW).expect("asked").id;
        let was = approvals::get(&c, id).expect("get").expect("there");
        assert_eq!(
            (was.state, was.params.as_deref()),
            (State::Open, Some(TEXT))
        );
        assert_eq!(was.expires_at, NOW / 1000 + LIVES_S);
        assert!(ends(&c, NOW + 5_000, id, state));
        assert!(!ends(&c, NOW + 6_000, id, State::Done), "twice");
        assert!(!approvals::begin(&c, NOW, id, None).expect("begin"));
        let is = approvals::get(&c, id).expect("get").expect("there");
        let want = Approval {
            state,
            params: None,
            outcome: Some(r#"{"reason":"r"}"#.into()),
            decided_by: Some("owner".into()),
            settled_at: Some(NOW / 1000 + 5),
            ..was
        };
        assert_eq!(is, want);
    }
    for state in [State::Open, State::Running, State::Allowed] {
        let id = asks(&c, &a, NOW).expect("asked").id;
        let r = approvals::settle(&c, NOW, id, state, None, None, tells("x"));
        assert!(matches!(r, Err(CoreError::Internal(_))), "{state:?}");
    }
    let all: String = c
        .query_row(
            "SELECT group_concat(quote(params)) FROM approvals WHERE settled_at IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .expect("params");
    assert_eq!(all, ["NULL"; 6].join(","));
}

/// AP8: the event is written with the state, both or neither, and belongs to
/// the conversation.
#[test]
fn ap8_with_the_state() {
    let c = db();
    let a = agent(&c, "a");
    let id = asks(&c, &a, NOW).expect("asked").id;
    assert!(approvals::begin(&c, NOW, id, Some(&a)).expect("begin"));
    assert!(ends(&c, NOW, id, State::Done));
    let group = Some(vec![0xab]);
    let want = [
        (
            "asked".to_owned(),
            group.clone(),
            format!("{{\"n\":{id},\"s\":\"Open\"}}"),
        ),
        (
            "ended".to_owned(),
            group,
            format!("{{\"n\":{id},\"s\":\"Done\"}}"),
        ),
    ];
    assert_eq!(told(&c), want);

    let id = asks(&c, &a, NOW).expect("asked").id;
    c.execute_batch(
        "CREATE TRIGGER no BEFORE INSERT ON events BEGIN SELECT raise(ABORT, 'no'); END",
    )
    .expect("trigger");
    assert!(asks(&c, &a, NOW).is_err());
    assert_eq!(listed(&c, None, 9).len(), 2);
    let outcome = approvals::settle(&c, NOW, id, State::Done, None, None, tells("x"));
    assert!(outcome.is_err());
    let r = approvals::allow(&c, NOW, id, None, tells("x"));
    assert!(r.is_err());
    let is = approvals::get(&c, id).expect("get").expect("there");
    assert_eq!((is.state, is.params.is_some()), (State::Open, true));
    c.execute_batch("DROP TRIGGER no").expect("trigger");
    assert_eq!(events::log(&c).expect("log").last, 3);
}

/// AP9: seven days, ten minutes for an export, and seven days in which it is
/// known what became of it, each to the second.
#[test]
fn ap9_to_the_second() {
    assert_eq!((LIVES_S, ALLOWED_S), (7 * 86_400, 600));
    let c = db();
    let a = agent(&c, "a");
    let (late, in_time) = (NOW + LIVES_S * 1000, NOW + (LIVES_S - 1) * 1000);
    let id = asks(&c, &a, NOW).expect("asked").id;
    assert!(!approvals::begin(&c, late, id, None).expect("begin"));
    assert!(!approvals::allow(&c, late, id, None, tells("x")).expect("allow"));
    assert!(approvals::begin(&c, in_time, id, None).expect("begin"));
    assert!(!approvals::begin(&c, in_time, id, None).expect("twice"));
    assert_eq!(approvals::cut_off(&c).expect("running")[0].id, id);
    assert!(ends(&c, in_time, id, State::Done));

    let id = asks(&c, &a, NOW).expect("asked").id;
    let allowed = |now: u64| approvals::allowed(&c, now, &a, "send_message").expect("allowed");
    assert_eq!(allowed(NOW), None);
    assert!(approvals::allow(&c, NOW, id, None, tells("yes")).expect("allow"));
    assert_eq!(allowed(NOW + 599_999).map(|a| a.id), Some(id));
    assert_eq!(allowed(NOW + 600_000), None);
    assert!(ends(&c, NOW + 600_000, id, State::Expired));

    let forget = |now: u64| approvals::forget_old(&c, now).expect("forget");
    let over = NOW + 600_000 + LIVES_S * 1000;
    assert_eq!((forget(over - 1_000), forget(over)), (0, 1));
    assert_eq!(forget(in_time + LIVES_S * 1000), 1);
    assert!(listed(&c, None, 9).is_empty());
    // a number is never given twice
    assert_eq!(asks(&c, &a, NOW).expect("asked").id, id + 1);
}

/// AP10: 16 calls of one agent wait, and 64 of all together.
#[test]
fn ap10_how_many_wait() {
    let c = db();
    let full = |r: Result<Approval, CoreError>| {
        assert!(
            matches!(r, Err(CoreError::Refused("approvals_full"))),
            "{r:?}"
        );
    };
    let mut ids = Vec::new();
    for k in 0..4 {
        let a = agent(&c, &format!("a{k}"));
        for _ in 0..16 {
            ids.push(asks(&c, &a, NOW).expect("asked").id);
        }
        full(asks(&c, &a, NOW));
    }
    let other = agent(&c, "other");
    full(asks(&c, &other, NOW));
    // one that runs still counts, one that is settled does not
    assert!(approvals::begin(&c, NOW, ids[0], None).expect("begin"));
    full(asks(&c, &other, NOW));
    assert!(ends(&c, NOW, ids[0], State::Rejected));
    asks(&c, &other, NOW).expect("asked");
    full(asks(&c, &other, NOW));
    let all = approvals::list(&c, None, 0).expect("list");
    assert_eq!(all.len(), 64);
    let live = approvals::live(&c).expect("live");
    let same = |(a, b): (Approval, Approval)| a == Approval { params: None, ..b };
    assert!(live.into_iter().zip(all).all(same));
}

/// SF13: what waits is as long as the texts are, whatever is in them and
/// however JSON writes them: to the last byte.
#[test]
fn sf13_how_long_they_are() {
    use inim_core::approvals::{MAX_BYTES, MAX_BYTES_EACH};
    let c = db();
    let ask = |a: &AgentId, text: &str| {
        let params = serde_json::json!({"to": "b", "text": text}).to_string();
        let ask = Ask {
            agent: a,
            method: "send_message",
            capability: "send",
            conversation: None,
            peer: None,
            params: &params,
            key: None,
        };
        approvals::ask(&c, NOW, &ask, |_| ("approval.required", "{}".into()))
    };
    let parts = ["x", "é", "\u{1}", "\u{0}", "\\u0000", "\"", "\u{1f600}\n"];
    for (k, part) in parts.iter().enumerate() {
        let a = agent(&c, &format!("a{k}"));
        let text = |bytes: usize| {
            let mut t = part.repeat(bytes / part.len());
            t.push_str(&"y".repeat(bytes - t.len()));
            t
        };
        let first = ask(&a, &text(MAX_BYTES_EACH - 7)).expect("almost all");
        let second = ask(&a, &text(7)).expect("the rest");
        let r = ask(&a, "z");
        assert!(
            matches!(r, Err(CoreError::Refused("approvals_full"))),
            "{part:?}"
        );
        for id in [first.id, second.id] {
            assert!(ends(&c, NOW, id, State::Rejected));
        }
        ask(&a, "z").expect("room again");
    }
    // and of all together: a byte of each of those waits, and four more agents
    let mut left = MAX_BYTES - parts.len();
    for k in 0..4 {
        let a = agent(&c, &format!("b{k}"));
        let long = left.min(MAX_BYTES_EACH - 1);
        ask(&a, &"x".repeat(long)).expect("room");
        left -= long;
    }
    assert_eq!(left, 0);
    let last = agent(&c, "last");
    let r = ask(&last, "z");
    assert!(matches!(r, Err(CoreError::Refused("approvals_full"))));
}

/// AP18: what became of an agent's calls is known of its last 256, however
/// fast it asks and takes back; what waits stays, and so do those of others.
#[test]
fn ap18_how_many_are_known() {
    assert_eq!(MAX_KNOWN_EACH, 256);
    let c = db();
    let (a, b) = (agent(&c, "a"), agent(&c, "b"));
    let over = |of: &AgentId, n: usize| -> Vec<i64> {
        let one = |_| {
            let id = asks(&c, of, NOW).expect("asked").id;
            assert!(ends(&c, NOW, id, State::Withdrawn));
            id
        };
        (0..n).map(one).collect()
    };
    let first = over(&b, 3);
    let waits = asks(&c, &a, NOW).expect("asked").id;
    let ids = over(&a, 261);
    let last = asks(&c, &a, NOW).expect("asked").id;
    let known = [&first[..], &[waits], &ids[5..], &[last]].concat();
    assert_eq!(listed(&c, None, 1000), known);
    // so many of those that are settled, and all that wait
    assert_eq!(listed(&c, None, 2), [waits, ids[259], ids[260], last]);
    assert_eq!(listed(&c, None, 0), [waits, last]);
    assert_eq!(listed(&c, Some(&b), 2), first[1..]);
}

/// AP18: with a conversation that is deleted all goes that was asked for it,
/// also what waits; nothing else does.
#[test]
fn ap18_with_the_conversation() {
    let c = db();
    let a = agent(&c, "a");
    let done = asks(&c, &a, NOW).expect("asked").id;
    assert!(ends(&c, NOW, done, State::Done));
    asks(&c, &a, NOW).expect("asked");
    let elsewhere = |conversation| Ask {
        agent: &a,
        method: "m",
        capability: "c",
        conversation,
        peer: None,
        params: "{}",
        key: None,
    };
    let other = [Some(&[0xcd][..]), None].map(|g| {
        approvals::ask(&c, NOW, &elsewhere(g), tells("asked"))
            .expect("asked")
            .id
    });
    assert_eq!(approvals::forget(&c, &[0xab]).expect("forget"), 2);
    assert_eq!(listed(&c, None, 9), other);
}

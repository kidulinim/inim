//! Rows TC2 … TC5 of docs/plans/p6-test-matrix.md: what an agent can do about
//! transit (ADR-015 §4). At inimd's door: `tests/approvals.rs`; with a router:
//! GT6 in `tests/transit.rs`.

use inim_core::transit::{Policy, Source, load};

use super::*;

const SET: &str = "transit.set";

impl World {
    fn policy(&self) -> Policy {
        self.d.transit.wanted().1
    }

    /// Sets it at once.
    #[track_caller]
    fn sets(&mut self, id: &AgentId, p: Value) {
        let v = self.agent(id, SET, p.clone()).expect("at once");
        assert_eq!(v["state"], "saved", "{p}: {v}");
    }

    /// The rows of the audit log on transit: what was done, by how many words.
    fn audited(&self) -> Vec<(String, String, Value)> {
        let c = self.d.core.lock().expect("core");
        let all = inim_core::audit::recent(c.for_agents().expect("db"), 1000).expect("log");
        let of = all.into_iter().rev().filter(|e| e.action == SET);
        let detail = |d: Option<String>| serde_json::from_str(&d.expect("detail")).expect("JSON");
        of.map(|e| (e.actor, e.outcome, detail(e.detail))).collect()
    }
}

/// TC2: a change waits for the owner, whom nobody else can stand in for; what
/// is wrong or changes nothing asks nobody.
#[test]
fn tc2_a_change_waits() {
    let mut w = World::new(&["bob"], 971);
    let was = w.policy();
    assert!(was.enabled);
    let a = w.token("a", &[("?transit.configure", ""), ("read", "all")], 60);
    let decides = w.token("s", &[("approvals.resolve", ""), ("admin", "")], 60);
    let since = w.last_event();
    for p in [
        json!({}),
        json!({"enabled": "no"}),
        json!({"share_percent": 101}),
        json!({"max_tunnels": 1}),
        json!({"enabled": false, "tunnels": 5}),
    ] {
        let r = w.agent(&a, SET, p.clone());
        assert_eq!(refusal(&r).0, "invalid_params", "{p}");
    }
    let share = json!(was.share);
    for p in [json!({"enabled": true}), json!({"share_percent": share})] {
        w.sets(&a, p);
    }
    let r = w.agent(&decides, SET, json!({"enabled": false}));
    assert_eq!(refusal(&r), (DENIED, Some("transit.configure")));
    assert_eq!(w.number("SELECT count(*) FROM approvals"), 0);
    assert_eq!(w.last_event(), since);

    let off = json!({"enabled": false});
    let id = w.waits(&a, SET, off.clone());
    let again = w.agent(&a, SET, off.clone()).expect("the same");
    assert_eq!(
        (&again["approval"], &again["repeated"]),
        (&json!(id), &json!(true))
    );
    // only the owner is told of it, and only the owner decides
    let is = |v: Value| rows(&v).len();
    let none = json!({});
    assert_eq!(
        is(w.owner("approvals.list", none.clone()).expect("list")),
        1
    );
    assert_eq!(
        is(w.agent(&a, "approvals.list", none.clone()).expect("list")),
        1
    );
    assert_eq!(
        is(w.agent(&decides, "approvals.list", none).expect("list")),
        0
    );
    for (m, p) in [
        ("approvals.state", json!({"id": id})),
        ("approvals.resolve", json!({"id": id, "approve": true})),
    ] {
        assert_eq!(refusal(&w.agent(&decides, m, p)).0, "not_found", "{m}");
    }
    let r = w.agent(&a, "approvals.resolve", json!({"id": id, "approve": true}));
    assert_eq!(refusal(&r), (DENIED, Some("approvals.resolve")));
    let call = json!({"enabled": false, "untrusted": true});
    assert_eq!(w.state(&id)["call"], call);
    assert_eq!(w.policy(), was);

    // a no, and then a yes to the next one
    w.says(&id, false).expect("no");
    assert_eq!(w.policy(), was);
    let id = w.waits(&a, SET, off.clone());
    w.yes(&id);
    let now = Policy {
        enabled: false,
        ..was
    };
    assert_eq!(w.policy(), now);
    let file = w.d.core.lock().expect("core").paths().transit();
    let kept = load(&file, inim_core::PlatformKind::Headless);
    assert_eq!(kept, (now, Source::User));
    // the owner was first: nothing is left to do, and that is no failure
    let id = w.waits(&a, SET, json!({"enabled": true}));
    let on = parse_params(Some(&raw(&json!({"enabled": true})))).expect("params");
    w.d.transit.keep(&on).expect("kept");
    assert_eq!(w.yes(&id)["state"], "done");

    let (a, s) = (hex::encode(a), hex::encode(decides));
    let (a, s) = (format!("agent:{a}"), format!("agent:{s}"));
    let row =
        |who: &str, outcome: &str, detail: Value| (who.to_owned(), outcome.to_owned(), detail);
    assert_eq!(
        w.audited(),
        [
            row(
                &s,
                "refused",
                json!({"needs": "transit.configure", "times": 1})
            ),
            row(&a, "ok", json!({"enabled": false, "waits": 1})),
            row(&a, "ok", json!({"enabled": false, "waits": 2})),
            row(&a, "ok", json!({"enabled": false, "approval": 2})),
            row(&a, "ok", json!({"enabled": true, "waits": 3})),
        ]
    );
}

/// TC2, what is told of it.
#[tokio::test]
async fn tc2_who_hears() {
    let mut w = World::new(&["bob"], 972);
    let a = w.token("a", &[("?transit.configure", "")], 60);
    let decides = w.token("s", &[("approvals.resolve", "")], 60);
    let since = w.last_event();
    let id = w.waits(&a, SET, json!({"enabled": false}));
    w.yes(&id);
    let types = |l: Vec<Value>| -> Vec<Value> { l.iter().map(|e| e["type"].clone()).collect() };
    let owner = types(hears(&w, None, since).await);
    assert_eq!(owner, [REQUIRED, RESOLVED]);
    assert_eq!(types(hears(&w, Some(a), since).await), [RESOLVED]);
    assert_eq!(hears(&w, Some(decides), since).await, [Value::Null; 0]);
}

/// TC3: an agent is told what was set, and no number of the router's nor what
/// kind of a router it is.
#[test]
fn tc3_what_is_told() {
    let mut w = World::new(&["bob"], 973);
    let a = w.token("a", &[("transit.configure", "")], 60);
    let v = w.agent(&a, SET, json!({"enabled": false, "max_tunnels": 7}));
    let share = w.policy().share;
    let said = json!({"enabled": false, "share_percent": share, "max_tunnels": 7,
        "applied": false, "state": "saved"});
    assert_eq!(v.expect("at once"), said);
    let keeper = |hidden| {
        let file = w.d.core.lock().expect("core").paths().transit();
        crate::transit::Keeper::open(file, inim_core::PlatformKind::Headless, hidden)
    };
    // a hidden router looks like one that is switched off
    let told = [false, true].map(|hidden| keeper(hidden).for_an_agent(None));
    assert_eq!(told[0], told[1]);
    assert_eq!(told[0].as_object().map(serde_json::Map::len), Some(4));
    assert_ne!(keeper(false).json(None), keeper(true).json(None));
    // it is asked to relay: refused, and that before anybody is asked for a yes
    let on = parse_params(Some(&raw(&json!({"enabled": true})))).expect("params");
    let r = keeper(true).is_new(&on).map(Value::from);
    assert_eq!(refusal(&r), ("refused", Some("router_hidden")));
}

/// TC4: without a question all agents together change it four times within a
/// day; more waits for the owner. What changes nothing, and what the owner has
/// said yes to, is not counted.
#[test]
fn tc4_four_a_day() {
    let mut w = World::new(&["bob"], 974);
    let [a, b] = ["a", "b"].map(|n| w.token(n, &[("transit.configure", "")], 60));
    let asks = w.token("asks", &[("?transit.configure", "")], 60);
    let on = |on: bool| json!({ "enabled": on });
    let first = w.now_s();
    for (who, to) in [(a, false), (b, true), (a, false), (b, true)] {
        for _ in 0..3 {
            w.sets(&who, on(to));
        }
        let id = w.waits(&asks, SET, json!({"share_percent": 7}));
        w.yes(&id);
        let id = w.waits(&asks, SET, json!({"share_percent": 50}));
        w.yes(&id);
        w.run(HOUR);
    }
    assert!(w.policy().enabled);
    let id = w.waits(&a, SET, on(false));
    let again = w.agent(&a, SET, on(false)).expect("the same");
    assert_eq!(
        (&again["approval"], &again["repeated"]),
        (&json!(id), &json!(true))
    );
    let of_b = w.waits(&b, SET, on(false));
    assert_ne!(id, of_b);
    w.sets(&a, on(true));
    assert!(w.policy().enabled);
    w.says(&of_b, false).expect("no");
    w.yes(&id);
    assert!(!w.policy().enabled);

    // it lies in the profile: whatever becomes of inimd
    let used_up = |w: &World, at: u64| {
        let c = w.d.core.lock().expect("core");
        let conn = c.for_agents().expect("db");
        agents::transit_is_used_up(conn, at).expect("times")
    };
    assert!(used_up(&w, first + DAY - 1) && !used_up(&w, first + DAY));
    // the clock was put back
    assert!(used_up(&w, 5));
    w.run((first + DAY - w.now_s()) * 1000);
    w.sets(&b, on(true));
    w.waits(&a, SET, on(false));
    w.run(HOUR);
    w.sets(&a, on(false));
    w.waits(&b, SET, on(true));

    let done = w.audited();
    let waited = |d: &Value| !d["waits"].is_null() || !d["approval"].is_null();
    let alone = done.iter().filter(|r| r.1 == "ok" && !waited(&r.2));
    assert_eq!(alone.count(), 6);
}

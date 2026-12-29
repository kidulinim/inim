//! Rows AP1 … AP13 and RP8 of docs/plans/p6-test-matrix.md, in the world of
//! `world.rs`. What inimd does as a process: `tests/approvals.rs`.

use inim_node::CrashPoint;

use super::*;
use crate::events;
use crate::world::*;

const DAY: u64 = 86_400;

/// Every capability that can ask, asking.
const ASKS: &[(&str, &str)] = &[
    ("?send", "all"),
    ("?contacts.manage", ""),
    ("?invite.create", ""),
    ("?invite.accept", ""),
    ("?search", ""),
    ("?admin", ""),
];

impl World {
    fn gate(&self) -> Gate {
        Gate::new(&self.d)
    }

    /// Unix seconds.
    fn now_s(&self) -> u64 {
        self.net.now / 1000
    }

    /// The agent's call waits. Its id.
    #[track_caller]
    fn waits(&mut self, id: &AgentId, method: &str, p: Value) -> String {
        let v = self.agent(id, method, p).expect("kept");
        assert_eq!(v["state"], "needs_approval", "{method}: {v}");
        assert_eq!(v["repeated"], false, "{v}");
        assert_eq!(v["expires_at"], self.now_s() + 7 * DAY);
        v["approval"].as_str().expect("id").to_owned()
    }

    fn says(&mut self, id: &str, approve: bool) -> Answer {
        self.owner("approvals.resolve", json!({"id": id, "approve": approve}))
    }

    #[track_caller]
    fn yes(&mut self, id: &str) -> Value {
        self.says(id, true).expect("yes")
    }

    fn state(&mut self, id: &str) -> Value {
        self.owner("approvals.state", json!({"id": id}))
            .expect("state")
    }

    /// What the node does when inimd starts it again.
    fn node_is_back(&mut self) {
        self.net.start(0).expect("start");
        let gate = self.gate();
        self.net
            .call("alice", |n, now| {
                gate.finish_approvals(n, now);
                Ok(())
            })
            .expect("node");
    }

    /// The rights as the database has them.
    fn reload(&self) {
        let c = self.d.core.lock().expect("core");
        self.d.agents.load(&c).expect("load");
    }

    /// All the owner can see of what an agent could change.
    fn seen(&mut self) -> Vec<Value> {
        let mut all: Vec<Value> = [
            "contacts.list",
            "blocklist.list",
            "invite.list",
            "search.list",
            "link.list",
            "requests.list",
            "offers.list",
            "box.reading",
            "offers.policy",
        ]
        .iter()
        .map(|m| self.owner(m, json!({})).expect("list"))
        .collect();
        let contacts = rows(&all[0]).clone();
        for c in &contacts {
            for g in c["conversations"].as_array().expect("list") {
                let g = g.as_str().expect("hex");
                all.push(json!(self.messages("alice", g)));
            }
        }
        all
    }

    /// Whether `text` is anywhere in the two tables or the log of events.
    fn is_kept(&self, text: &str) -> bool {
        let c = format!(
            "SELECT (SELECT count(*) FROM approvals WHERE instr(params, '{text}'))
                  + (SELECT count(*) FROM events WHERE instr(body, '{text}'))
                  + (SELECT count(*) FROM audit_log WHERE instr(detail, '{text}'))"
        );
        self.number(&c) > 0
    }
}

/// What the agent hears: `wait_events` from `since` on.
async fn hears(w: &World, by: Option<AgentId>, since: u64) -> Vec<Value> {
    let p = parse_params(Some(&raw(&json!({"since": since, "limit": 1000})))).expect("params");
    let v = events::wait(&w.d, by.as_ref(), p).await;
    let v = as_described("wait_events", v).expect("events");
    let all = v["events"].as_array().expect("list");
    let of = |e: &&Value| {
        e["type"]
            .as_str()
            .is_some_and(|t| t.starts_with("approval."))
    };
    all.iter().filter(of).cloned().collect()
}

/// One call of each kind that waits, and how the owner undoes what is in its
/// way.
fn calls(w: &mut World) -> Vec<(&'static str, Value)> {
    let (bob, carol) = (w.npub("bob"), w.npub("carol"));
    let block = json!({"npub": stranger(6)});
    w.owner("blocklist.add", block.clone()).expect("blocked");
    let link = w.owner("link.create", json!({})).expect("link");
    let dave = w
        .of("dave", "invite.create", json!({"auto_accept": true}))
        .expect("invitation");
    vec![
        ("send_message", json!({"to": bob, "text": "asked first"})),
        ("contacts.rename", json!({"npub": bob, "petname": "Bobby"})),
        ("contacts.revoke", json!({"npub": carol})),
        ("blocklist.add", json!({"npub": stranger(5)})),
        ("blocklist.remove", block),
        ("invite.create", json!({"name": "helper", "ttl_s": DAY})),
        (
            "invite.accept",
            json!({"uri": dave["uri"], "note": "hello"}),
        ),
        (
            "search.start",
            json!({"npub": stranger(1), "note": "hi", "again": false}),
        ),
        ("link.create", json!({"name": "all"})),
        ("link.revoke", json!({"id": link["id"]})),
        ("box.reading", json!({"reading": "daily"})),
        ("offers.policy", json!({"policy": "never"})),
    ]
}

/// AP1: with a right that asks nothing changes before the yes, whatever is
/// called; reading and taking back need none.
#[test]
fn ap1_nothing_happens_before_the_yes() {
    let mut w = World::new(&["bob", "carol", "dave"], 61);
    w.enroll("bob");
    w.enroll("carol");
    let calls = calls(&mut w);
    let a = w.token("a", ASKS, 600);
    let before = w.seen();
    let mut ids = Vec::new();
    for (method, p) in &calls {
        assert!(waits(method), "{method}");
        ids.push(w.waits(&a, method, p.clone()));
    }
    w.run(HOUR);
    assert_eq!(w.seen(), before);
    let alice = w.npub("alice");
    assert!(w.texts("bob", &alice).is_empty());
    let list = w.owner("approvals.list", json!({})).expect("list");
    let got: Vec<&str> = rows(&list)
        .iter()
        .map(|r| r["id"].as_str().expect("id"))
        .collect();
    assert_eq!(got, ids);

    // what only reads goes on at once, whole
    let bob = w.npub("bob");
    for (method, p) in [
        ("contacts.list", json!({})),
        ("contacts.revocation", json!({"npub": bob})),
        ("enrollment.sas", json!({"npub": bob})),
        ("blocklist.list", json!({})),
        ("invite.list", json!({})),
        ("search.list", json!({})),
        ("link.list", json!({})),
        ("box.reading", json!({})),
        ("offers.policy", json!({})),
    ] {
        let its = w.agent(&a, method, p.clone());
        let mut hers = w.owner(method, p);
        if method == "contacts.list" {
            // (what the owner has read is the owner's alone, P5.5)
            let hers = &mut hers.as_mut().expect("list")["contacts"];
            for c in hers.as_array_mut().expect("list") {
                c.as_object_mut().expect("one").remove("unread");
            }
        }
        assert_eq!(line(its), line(hers), "{method}");
    }

    // outright for Bob, asking for the others; and without the right nothing
    let b = w.token("b", &[("send", &bob), ("?send", "all")], 600);
    let carol = w.npub("carol");
    let v = w.agent(&b, "send_message", json!({"to": bob, "text": "at once"}));
    assert_eq!(v.expect("sent")["state"], "queued");
    w.waits(&b, "send_message", json!({"to": carol, "text": "not yet"}));
    let r = w.agent(&b, "invite.create", json!({}));
    assert_eq!(refusal(&r), (DENIED, Some("invite.create")));
    // neither form reaches further than its conversation
    let c = w.token("c", &[("?send", &bob)], 600);
    w.waits(&c, "send_message", json!({"to": bob, "text": "please"}));
    for to in [carol, stranger(9), "00".repeat(32)] {
        let r = w.agent(&c, "send_message", json!({"to": to, "text": "please"}));
        assert_eq!(refusal(&r), (DENIED, Some("send")), "{to}");
    }
    w.run(MIN);
    assert_eq!(w.texts("bob", &alice), ["at once"]);
}

/// AP2: a yes runs that very call, once, under the agent's name.
#[test]
fn ap2_a_yes() {
    let mut w = World::new(&["bob", "carol", "dave"], 62);
    w.enroll("bob");
    w.enroll("carol");
    let calls = calls(&mut w);
    let a = w.token("a", ASKS, 600);
    let decides = w.token("s", &[("approvals.resolve", "")], 600);
    let ids: Vec<String> = calls
        .iter()
        .map(|(m, p)| w.waits(&a, m, p.clone()))
        .collect();
    let mut came = std::collections::BTreeMap::new();
    for (k, id) in ids.iter().enumerate() {
        let p = json!({"id": id, "approve": true});
        // the owner and a supervisor take turns
        let v = if k % 2 == 0 {
            w.owner("approvals.resolve", p.clone())
        } else {
            w.agent(&decides, "approvals.resolve", p.clone())
        };
        let v = v.expect("yes");
        assert_eq!(
            (&v["approval"], &v["state"]),
            (&json!(id), &json!("done")),
            "{v}"
        );
        came.insert(calls[k].0, v);
        for again in [p, json!({"id": id, "approve": false})] {
            let r = w.owner("approvals.resolve", again);
            assert_eq!(refusal(&r), ("refused", Some("not_waiting")));
        }
        let s = w.state(id);
        assert_eq!((&s["state"], &s["call"]), (&json!("done"), &Value::Null));
        let by = if k % 2 == 0 {
            "owner".to_owned()
        } else {
            format!("agent:{}", hex::encode(decides))
        };
        assert_eq!(s["decided_by"], by);
    }
    w.run(30 * MIN);
    let (alice, bob) = (w.npub("alice"), w.npub("bob"));
    assert_eq!(w.texts("bob", &alice), ["asked first"]);
    let contacts = w.owner("contacts.list", json!({})).expect("contacts");
    let of = |npub: &str| rows(&contacts).iter().find(|c| c["npub"] == npub).cloned();
    assert_eq!(of(&bob).expect("bob")["petname"], "Bobby");
    assert!(of(&w.npub("dave")).is_some(), "his invitation was used");
    let blocked = w
        .owner("blocklist.list", json!({}))
        .expect("list")
        .to_string();
    assert!(blocked.contains(&stranger(5)) && !blocked.contains(&stranger(6)));
    assert_eq!(
        w.owner("box.reading", json!({})).expect("box")["reading"],
        "daily"
    );
    assert_eq!(
        w.owner("offers.policy", json!({})).expect("offers")["policy"],
        "never"
    );

    // what came of it is the agent's own: it finds the link of its invitation,
    // and takes back what it likes, at once
    let id = json!({"id": came["invite.create"]["invitation_id"]});
    let v = w.agent(&a, "invite.state", id.clone()).expect("its own");
    assert_eq!(v["state"], "outstanding");
    let uri = v["uri"].as_str().expect("uri").to_owned();
    let p = w
        .of("dave", "invite.preview", json!({"uri": uri}))
        .expect("a good link");
    assert_eq!(
        (&p["inviter"], &p["name"]["text"]),
        (&json!(alice), &json!("helper"))
    );
    assert_eq!(
        w.agent(&a, "invite.revoke", id.clone()).expect("revoked")["state"],
        "revoked"
    );
    assert_eq!(
        w.agent(&a, "invite.state", id).expect("state")["uri"],
        Value::Null
    );
    let s = json!({"id": came["search.start"]["search_id"]});
    w.agent(&a, "search.now", s.clone()).expect("at once");
    w.agent(&a, "search.withdraw", s).expect("at once");
    let text = json!({"conv": bob, "app_event_id": came["send_message"]["app_event_id"]});
    let v = w.agent(&a, "messages.withdraw", text).expect("its own");
    assert_eq!(v["has"], json!([bob]));
    let made = "SELECT count(*) FROM agent_made";
    assert_eq!(
        w.number(made),
        4,
        "an invitation, a request, a search, a link"
    );
}

/// AP3: a no, and nothing of the call is left.
#[test]
fn ap3_a_no() {
    let mut w = World::with_contacts(&["bob"], 63);
    let a = w.token("a", ASKS, 600);
    let bob = w.npub("bob");
    let p = json!({"to": bob, "text": "a word unheard", "idempotency_key": "k"});
    let id = w.waits(&a, "send_message", p.clone());
    assert!(w.is_kept("a word unheard"));
    let v = w.says(&id, false).expect("no");
    assert_eq!(v, json!({"approval": id, "state": "rejected"}));
    assert!(!w.is_kept("a word unheard"));
    // its key is spent; nobody is asked again, whatever comes with it
    for text in ["a word unheard", "another"] {
        let p = json!({"to": bob, "text": text, "idempotency_key": "k"});
        let v = w.agent(&a, "send_message", p).expect("the answer");
        assert_eq!(
            (&v["state"], &v["approval"]),
            (&json!("rejected"), &json!(id))
        );
        assert_eq!(v["repeated"], true);
    }
    assert_eq!(w.number("SELECT count(*) FROM approvals"), 1);
    assert_eq!(w.number("SELECT count(*) FROM text_keys"), 0);
    // with a new one they are
    let mut p = p;
    p["idempotency_key"] = json!("k2");
    w.waits(&a, "send_message", p);
    // taken back by the agent: the same
    let i = w.waits(&a, "invite.create", json!({}));
    let v = w
        .agent(&a, "approvals.withdraw", json!({"id": i}))
        .expect("taken back");
    assert_eq!(v["state"], "withdrawn");
    for p in [
        json!({"id": i, "approve": true}),
        json!({"id": i, "approve": false}),
    ] {
        let r = w.owner("approvals.resolve", p);
        assert_eq!(refusal(&r), ("refused", Some("not_waiting")));
    }
    let r = w.agent(&a, "approvals.withdraw", json!({"id": i}));
    assert_eq!(refusal(&r), ("refused", Some("not_waiting")));
    w.run(HOUR);
    let alice = w.npub("alice");
    assert!(w.texts("bob", &alice).is_empty());
    let l = w.owner("invite.list", json!({})).expect("list");
    assert_eq!(rows(&l).len(), 1);
}

/// AP4: between the question and the yes the token or the right has ended,
/// the contact has come back as a new acquaintance, or there is no room: it
/// does not run, and nothing of it is left.
#[test]
fn ap4_only_while_the_right_stands() {
    let mut w = World::with_contacts(&["bob"], 64);
    let bob = w.npub("bob");
    let past = w.now_s() - 1;
    let token = "UPDATE agent_tokens SET";
    let right = "UPDATE agent_permissions SET";
    let ways = [
        ("token_ended", format!("{token} revoked_at = 1 WHERE id")),
        (
            "token_ended",
            format!("{token} expires_at = {past} WHERE id"),
        ),
        (
            "right_ended",
            format!("{right} revoked_at = 1 WHERE capability = 'send' AND agent"),
        ),
        (
            "right_ended",
            format!("{right} expires_at = {past} WHERE capability = 'send' AND agent"),
        ),
    ];
    for (k, (reason, sql)) in ways.into_iter().enumerate() {
        let text = format!("too late {k}");
        let a = w.token(
            &format!("a{k}"),
            &[("?send", &bob), ("?invite.create", "")],
            600,
        );
        let id = w.waits(&a, "send_message", json!({"to": bob, "text": text}));
        let other = w.waits(&a, "invite.create", json!({}));
        w.change(&format!("{sql} = x'{}'", hex::encode(a)));
        w.reload();
        let r = w.says(&id, true);
        assert_eq!(refusal(&r), ("refused", Some("not_waiting")), "{reason}");
        let s = w.state(&id);
        assert_eq!(
            (&s["state"], &s["reason"]),
            (&json!("expired"), &json!(reason))
        );
        assert!(!w.is_kept(&text));
        let still = w.state(&other)["state"].clone();
        assert_eq!(still == "open", reason == "right_ended", "{still}");
    }

    // no room: the agents hold six invitations
    let a = w.token("many", &[("invite.create", "")], 600);
    let b = w.token("b", &[("?invite.create", ""), ("?send", "all")], 600);
    let seventh = w.waits(&b, "invite.create", json!({}));
    for _ in 0..6 {
        w.agent(&a, "invite.create", json!({})).expect("six");
    }
    let v = w.yes(&seventh);
    assert_eq!(
        (&v["state"], &v["error"], &v["reason"]),
        (
            &json!("failed"),
            &json!("refused"),
            &json!("invitations_full")
        )
    );

    // Bob comes back: a new conversation, and what was asked was for the old
    let former = w.conversations("alice", "bob").remove(0);
    let c = w.token("c", &[("?send", &bob)], 600);
    let [all, one] = [&b, &c].map(|a| {
        w.waits(
            a,
            "send_message",
            json!({"to": bob, "text": "for the old Bob"}),
        )
    });
    for (who, whom) in [("alice", "bob"), ("bob", "alice")] {
        let p = json!({"npub": w.npub(whom)});
        w.of(who, "contacts.revoke", p).expect("removed");
    }
    w.run(HOUR);
    w.enroll("bob");
    assert_eq!(w.conversations("alice", "bob").len(), 2);
    let v = w.yes(&all);
    assert_eq!(
        (&v["state"], &v["reason"]),
        (&json!("failed"), &json!("conversation_closed"))
    );
    let v = w.yes(&one);
    assert_eq!(
        (&v["state"], &v["reason"]),
        (&json!("expired"), &json!("right_ended"))
    );
    w.run(HOUR);
    for g in w.conversations("bob", "alice") {
        assert!(w.texts("bob", &g).is_empty());
    }
    assert!(!w.is_kept("for the old Bob") && !former.is_empty());
}

/// AP5: Alice's node dies in the middle of a yes. A text is there once, any
/// other call is not made again, and both are told.
#[tokio::test]
async fn ap5_a_crash_in_a_yes() {
    let mut w = World::with_contacts(&["bob"], 65);
    let (alice, bob) = (w.npub("alice"), w.npub("bob"));
    let a = w.token("a", ASKS, 600);
    let points = [
        CrashPoint::MessageAfterStored,
        CrashPoint::AfterSendBeforeFreeze,
        CrashPoint::AfterFreezeBeforeTransmit,
        CrashPoint::BetweenFragments,
    ];
    let mut want = Vec::new();
    for (k, point) in points.into_iter().enumerate() {
        // more than one datagram
        let text = format!("{k} {}", "long ".repeat(4_000));
        let p = json!({"to": bob, "text": text, "idempotency_key": format!("k{k}")});
        let id = w.waits(&a, "send_message", p.clone());
        let since = w.last_event();
        w.net.n("alice").arm_crash(point);
        let v = w.yes(&id);
        if v["state"] == "running" {
            // nobody can say yet what became of it
            w.net.crash(0);
        } else {
            w.run(MIN);
            assert!(!w.net.is_up(0), "{point:?} was not reached");
        }
        w.node_is_back();
        let s = w.state(&id);
        assert_eq!(s["state"], "done", "{point:?}: {s}");
        let told = hears(&w, None, since).await;
        assert_eq!(told.len(), 1, "{point:?}: {told:?}");
        assert_eq!(
            (&told[0]["state"], &told[0]["app_event_id"]),
            (&json!("done"), &s["app_event_id"])
        );
        // and the agent's key says so
        let v = w.agent(&a, "send_message", p).expect("again");
        assert_eq!(
            (&v["app_event_id"], &v["repeated"]),
            (&s["app_event_id"], &json!(true))
        );
        want.push(text);
    }
    assert!(w.net.settle(6 * HOUR).expect("run"), "not settled");
    // each once, in whatever order they came
    let got = w.texts("bob", &alice);
    assert_eq!(got.len(), want.len());
    assert!(want.iter().all(|t| got.contains(t)));

    // cut off before the node had the text: it goes now
    let id = w.waits(&a, "send_message", json!({"to": bob, "text": "in between"}));
    let no: i64 = id.trim_start_matches("call:").parse().expect("number");
    w.change(&format!(
        "UPDATE approvals SET state = 'running' WHERE id = {no}"
    ));
    w.net.crash(0);
    w.node_is_back();
    assert_eq!(w.state(&id)["state"], "done");
    w.run(2 * MIN);
    assert_eq!(
        w.texts("bob", &alice).last().map(String::as_str),
        Some("in between")
    );

    // another call may have been made, or not
    let id = w.waits(&a, "invite.create", json!({}));
    let no: i64 = id.trim_start_matches("call:").parse().expect("number");
    w.change(&format!(
        "UPDATE approvals SET state = 'running' WHERE id = {no}"
    ));
    let (since, before) = (w.last_event(), w.seen());
    w.net.crash(0);
    w.node_is_back();
    let s = w.state(&id);
    assert_eq!(
        (&s["state"], &s["reason"]),
        (&json!("unsure"), &json!("interrupted"))
    );
    assert_eq!(w.seen(), before);
    for by in [None, Some(a)] {
        let told = hears(&w, by, since).await;
        assert_eq!(told.len(), 1);
        assert_eq!(
            (&told[0]["approval"], &told[0]["state"]),
            (&json!(id), &json!("unsure"))
        );
    }
}

/// AP6: who decides. Nobody about its own call, and about the key to the
/// identity the owner alone.
#[test]
fn ap6_who_decides() {
    let mut w = World::with_contacts(&["bob"], 66);
    let bob = w.npub("bob");
    let a = w.token("a", &[("?send", "all"), ("?identity.export", "")], 600);
    let both = w.token("b", &[("?send", "all"), ("approvals.resolve", "")], 600);
    let decides = w.token("s", &[("approvals.resolve", "")], 600);
    let p = json!({"to": bob, "text": "x"});
    let [its, own] = [&a, &both].map(|i| w.waits(i, "send_message", p.clone()));
    let e = w
        .agent(&a, "export_identity", json!({"confirm": true}))
        .expect_err("asks");
    let export = e
        .data
        .as_ref()
        .and_then(|d| d.approval.clone())
        .expect("id");
    let resolve = |id: &str| json!({"id": id, "approve": true});

    let r = w.agent(&both, "approvals.resolve", resolve(&own));
    assert_eq!(refusal(&r), ("refused", Some("own_request")));
    let r = w.agent(&a, "approvals.resolve", resolve(&its));
    assert_eq!(refusal(&r), (DENIED, Some("approvals.resolve")));
    // one that may not decide sees its own; the same words for all others
    let unknown = w.agent(&a, "approvals.state", json!({"id": "call:99"}));
    assert_eq!(refusal(&unknown).0, "not_found");
    let unknown = line(unknown);
    for (who, id) in [(&a, &own), (&decides, &export), (&both, &export)] {
        for method in ["approvals.state", "approvals.withdraw"] {
            let r = w.agent(who, method, json!({"id": id}));
            assert_eq!(line(r), unknown, "{method} {id}");
        }
    }
    for who in [&decides, &both] {
        let r = w.agent(who, "approvals.resolve", resolve(&export));
        assert_eq!(line(r), unknown);
    }
    // nor does who decides take back what another asked for, nor the owner
    let r = w.agent(&decides, "approvals.withdraw", json!({"id": its}));
    assert_eq!(line(r), unknown);
    let r = w.owner("approvals.withdraw", json!({"id": its}));
    assert_eq!(line(r), unknown);
    let ids = |v: Answer| -> Vec<String> {
        let v = v.expect("list");
        let l = rows(&v).iter();
        l.map(|r| r["id"].as_str().expect("id").to_owned())
            .collect()
    };
    let list = json!({});
    assert_eq!(
        ids(w.agent(&a, "approvals.list", list.clone())),
        [its.clone(), export.clone()]
    );
    assert_eq!(
        ids(w.agent(&decides, "approvals.list", list.clone())),
        [its.clone(), own.clone()]
    );
    assert_eq!(
        ids(w.owner("approvals.list", list.clone())),
        [its.clone(), own.clone(), export]
    );
    let none = w.token("n", &[], 600);
    assert_eq!(
        ids(w.agent(&none, "approvals.list", list)),
        Vec::<String>::new()
    );

    let v = w
        .agent(&both, "approvals.resolve", resolve(&its))
        .expect("another's");
    assert_eq!(v["state"], "done");
    let v = w
        .agent(&decides, "approvals.resolve", resolve(&own))
        .expect("decided");
    assert_eq!(v["state"], "done");
    for bad in [
        "",
        "17",
        "call:",
        "call:0",
        "call:-1",
        "call:x",
        "request:ab",
        "offer:x",
    ] {
        let r = w.owner("approvals.resolve", resolve(bad));
        assert_eq!(refusal(&r).0, "invalid_params", "{bad:?}");
    }
}

/// AP7: one list of what waits, and one way to decide: what others ask of the
/// profile stays at the node and is decided by its own functions.
#[test]
fn ap7_one_list() {
    let mut w = World::new(&["bob", "carol", "dave", "erin"], 67);
    w.enroll("bob");
    w.owner("offers.policy", json!({"policy": "ask"}))
        .expect("asks");
    let i = w
        .of("bob", "invite.create", json!({"auto_accept": true}))
        .expect("invitation");
    w.of("carol", "invite.accept", json!({"uri": i["uri"]}))
        .expect("request");
    w.run(2 * MIN);
    // Bob brings her together with Carol, whom she has not added
    let members = [w.net.npub("alice"), w.net.npub("carol")];
    w.net
        .call("bob", |n, now| n.create_group("three", &members, &[], now))
        .expect("group");
    w.run(20 * MIN);
    // Dave has an invitation of hers, Erin a public link
    let i = w
        .owner("invite.create", json!({"ttl_s": DAY}))
        .expect("invitation");
    let l = w.owner("link.create", json!({})).expect("link");
    for (who, uri) in [("dave", &i["uri"]), ("erin", &l["uri"])] {
        let p = json!({"uri": uri, "name": who, "note": "let me in"});
        w.of(who, "invite.accept", p).expect("request");
    }
    w.run(5 * MIN);
    let bob = w.npub("bob");
    let a = w.token("helper", &[("?send", &bob), ("?contacts.manage", "")], 600);
    let decides = w.token("s", &[("approvals.resolve", "")], 600);
    w.waits(&a, "send_message", json!({"to": bob, "text": "shall I?"}));
    w.waits(&a, "contacts.rename", json!({"npub": bob, "petname": "B"}));

    let list = w.owner("approvals.list", json!({})).expect("list");
    assert_eq!(
        line(w.agent(&decides, "approvals.list", json!({}))),
        line(Ok(list.clone()))
    );
    let rows = rows(&list).clone();
    let of =
        |kind: &str| -> Vec<Value> { rows.iter().filter(|r| r["kind"] == kind).cloned().collect() };
    let [carol, dave, erin] = ["carol", "dave", "erin"].map(|p| w.npub(p));
    let requests = of("request");
    let from = |npub: &str| requests.iter().find(|r| r["npub"] == npub).expect("asks");
    let (r1, r2) = (from(&dave), from(&erin));
    let ([offer], 2, [text, rename]) = (&of("offer")[..], requests.len(), &of("call")[..]) else {
        panic!("{list}");
    };
    assert_eq!(offer["id"], format!("offer:{carol}"));
    for (r, name) in [(r1, "dave"), (r2, "erin")] {
        assert_eq!(r["name"], json!({"text": name, "untrusted": true}));
        assert_eq!(r["note"], json!({"text": "let me in", "untrusted": true}));
    }
    assert_eq!((&r1["link"], &r2["link"]), (&json!(false), &json!(true)));
    // who decides sees what will run: the text, where it goes, who wrote it
    assert_eq!(text["call"], json!({"text": "shall I?", "untrusted": true}));
    assert_eq!(
        (&text["npub"], &text["agent_name"]),
        (&json!(bob), &json!("helper"))
    );
    assert_eq!(
        rename["call"],
        json!({"npub": bob, "petname": "B", "untrusted": true})
    );
    // one alone is the same
    for r in &rows {
        assert_eq!(&w.state(r["id"].as_str().expect("id")), r);
    }

    // yes to Dave and to Carol's offer, no to Erin: as `requests.*` and
    // `offers.*` do it
    let p = |id: &Value, approve: bool| json!({"id": id, "approve": approve});
    let v = w
        .agent(&decides, "approvals.resolve", p(&r1["id"], true))
        .expect("yes");
    assert_eq!(v, json!({"approval": r1["id"], "state": "accepted"}));
    let v = w
        .owner("approvals.resolve", p(&offer["id"], true))
        .expect("yes");
    assert_eq!(v, json!({"approval": offer["id"], "state": "accepted"}));
    let v = w
        .agent(&decides, "approvals.resolve", p(&r2["id"], false))
        .expect("no");
    assert_eq!(v, json!({"approval": r2["id"], "state": "rejected"}));
    for id in [&r1["id"], &r2["id"], &offer["id"]] {
        let r = w.owner("approvals.state", json!({"id": id}));
        assert_eq!(refusal(&r).0, "not_found", "{id}");
        assert!(w.owner("approvals.resolve", p(id, true)).is_err(), "{id}");
    }
    w.run(20 * MIN);
    let contacts = w
        .owner("contacts.list", json!({}))
        .expect("list")
        .to_string();
    assert!(contacts.contains(&dave) && !contacts.contains(&erin));
    // of who was refused nothing is left (AC-T-30)
    let key = hex::encode(w.net.npub("erin"));
    let left = format!(
        "SELECT (SELECT count(*) FROM events WHERE instr(body, '{erin}') OR instr(lower(hex(subject)), '{key}'))
              + (SELECT count(*) FROM audit_log WHERE instr(detail, '{erin}') OR instr(detail, '{}'))",
        &key[..8]
    );
    assert_eq!(w.number(&left), 0);
}

/// AP8: who hears of what waits, and of what became of it.
#[tokio::test]
async fn ap8_who_hears() {
    let mut w = World::new(&["bob", "carol"], 69);
    w.enroll("bob");
    let bob = w.npub("bob");
    let a = w.token(
        "a",
        &[
            ("?send", "all"),
            ("?identity.export", ""),
            ("?invite.create", ""),
        ],
        600,
    );
    let decides = w.token("s", &[("approvals.resolve", "")], 600);
    let other = w.token("o", &[("?send", "all"), ("read", "all")], 600);
    let since = w.last_event();
    let text = w.waits(
        &a,
        "send_message",
        json!({"to": bob, "text": "nobody hears this"}),
    );
    let group = w.conversations("alice", "bob").remove(0);
    let e = w
        .agent(&a, "export_identity", json!({"confirm": true}))
        .expect_err("asks");
    let export = e
        .data
        .as_ref()
        .and_then(|d| d.approval.clone())
        .expect("id");
    let invite = w.waits(&a, "invite.create", json!({}));
    w.yes(&text);
    w.yes(&export);
    w.says(&invite, false).expect("no");
    let id = hex::encode(a);
    let required =
        |n: &str, m: &str| json!({"type": REQUIRED, "approval": n, "agent": id, "method": m});
    let resolved = |n: &str, m: &str, s: &str| json!({"type": RESOLVED, "approval": n, "agent": id, "method": m, "state": s});
    let text_id = w.state(&text)["app_event_id"].clone();
    let mut asked = required(&text, "send_message");
    asked["group"] = json!(group);
    let mut sent = resolved(&text, "send_message", "done");
    sent["group"] = json!(group);
    sent["app_event_id"] = text_id;
    let all = vec![
        asked,
        required(&export, "export_identity"),
        required(&invite, "invite.create"),
        sent,
        resolved(&export, "export_identity", "allowed"),
        resolved(&invite, "invite.create", "rejected"),
    ];
    let plain = |l: Vec<Value>| -> Vec<Value> {
        let l = l.into_iter().map(|mut e| {
            let o = e.as_object_mut().expect("object");
            o.remove("id").and_then(|i| i.as_u64()).expect("a number");
            o.remove("at").and_then(|i| i.as_u64()).expect("a time");
            e
        });
        l.collect()
    };
    let is = |k: &[usize]| -> Vec<Value> { k.iter().map(|i| all[*i].clone()).collect() };
    assert_eq!(plain(hears(&w, None, since).await), all);
    // who asked hears what became of it, a supervisor of all but the export
    assert_eq!(plain(hears(&w, Some(a), since).await), is(&[3, 4, 5]));
    assert_eq!(
        plain(hears(&w, Some(decides), since).await),
        is(&[0, 2, 3, 5])
    );
    assert_eq!(plain(hears(&w, Some(other), since).await), is(&[]));
    // it goes with its conversation, like every event about it
    let named = format!(
        "SELECT count(*) FROM events WHERE type LIKE 'approval.%' AND conversation = x'{group}'"
    );
    assert_eq!(w.number(&named), 2);

    // the node's own say how to decide about them
    let i = w.owner("invite.create", json!({})).expect("invitation");
    let since = w.last_event();
    w.of("carol", "invite.accept", json!({"uri": i["uri"]}))
        .expect("request");
    w.run(2 * MIN);
    let e = w.events_after(since);
    let asks = e
        .iter()
        .find(|e| e["type"] == "enrollment.request")
        .expect("asks");
    let v = w.yes(asks["approval"].as_str().expect("id"));
    assert_eq!(v["state"], "accepted");
}

/// AP9: nobody decides: it ends, that is told, and in the end forgotten.
#[tokio::test]
async fn ap9_an_end() {
    let mut w = World::with_contacts(&["bob"], 70);
    let bob = w.npub("bob");
    let a = w.token("a", &[("?send", "all"), ("?identity.export", "")], 600);
    let p = json!({"to": bob, "text": "until when", "idempotency_key": "k"});
    let id = w.waits(&a, "send_message", p.clone());
    let e = w
        .agent(&a, "export_identity", json!({"confirm": true}))
        .expect_err("asks");
    let export = e
        .data
        .as_ref()
        .and_then(|d| d.approval.clone())
        .expect("id");
    let v = w.yes(&export);
    assert_eq!(v["expires_at"], w.now_s() + 600);
    let since = w.last_event();
    let gate = w.gate();
    gate.tidy_approvals(w.net.now);
    assert_eq!(hears(&w, None, since).await.len(), 0);
    // ten minutes later the yes to the export is over, seven days later all
    gate.tidy_approvals(w.net.now + 600_000);
    assert_eq!(w.state(&export)["reason"], "too_late");
    assert_eq!(w.state(&id)["state"], "open");
    gate.tidy_approvals(w.net.now + 7 * DAY * 1000 - 1_000);
    assert_eq!(w.state(&id)["state"], "open");
    gate.tidy_approvals(w.net.now + 7 * DAY * 1000);
    let told = hears(&w, Some(a), since).await;
    let states: Vec<_> = told.iter().map(|e| (&e["state"], &e["reason"])).collect();
    assert_eq!(states, [(&json!("expired"), &json!("too_late")); 2]);
    assert!(!w.is_kept("until when"));
    let v = w.agent(&a, "send_message", p).expect("the answer");
    assert_eq!(v["state"], "expired");
    let waiting = |w: &mut World, settled: bool| {
        let l = w
            .owner("approvals.list", json!({"settled": settled}))
            .expect("list");
        rows(&l).len()
    };
    assert_eq!((waiting(&mut w, false), waiting(&mut w, true)), (0, 2));
    gate.tidy_approvals(w.net.now + 14 * DAY * 1000);
    assert_eq!(waiting(&mut w, true), 0);
}

/// AP10: what is limited is counted when the agent asks, and not again when
/// it runs.
#[test]
fn ap10_counted_once() {
    let mut w = World::with_contacts(&["bob"], 71);
    let bob = w.npub("bob");
    let a = w.token("a", &[("?send", "all"), ("?search", "")], 2);
    let text = |k: u32| json!({"to": bob, "text": format!("{k}")});
    let ids = [0, 1].map(|k| w.waits(&a, "send_message", text(k)));
    let r = w.agent(&a, "send_message", text(2));
    assert_eq!(refusal(&r).0, "rate_limited");
    for id in &ids {
        assert_eq!(w.yes(id)["state"], "done");
    }
    let people: Vec<String> = (0..10)
        .map(|k| w.waits(&a, "search.start", json!({"npub": stranger(20 + k)})))
        .collect();
    let r = w.agent(&a, "search.start", json!({"npub": stranger(40)}));
    assert_eq!(refusal(&r).0, "rate_limited");
    for id in &people {
        assert_eq!(w.yes(id)["state"], "done");
    }

    // sixteen wait for one agent
    let b = w.token("b", &[("?invite.create", "")], 600);
    let ids: Vec<String> = (0..16)
        .map(|k| w.waits(&b, "invite.create", json!({"name": format!("n{k}")})))
        .collect();
    let r = w.agent(&b, "invite.create", json!({"name": "one more"}));
    assert_eq!(refusal(&r), ("refused", Some("approvals_full")));
    w.says(&ids[0], false).expect("no");
    w.waits(&b, "invite.create", json!({"name": "one more"}));
}

/// AP11: the key to the identity, for an agent: the owner says yes to one
/// export, within ten minutes, and it is kept nowhere.
#[test]
fn ap11_export() {
    let mut w = World::new(&[], 72);
    let nsec = {
        let mut c = w.d.core.lock().expect("core");
        c.export_identity(true).expect("nsec").expose().to_owned()
    };
    let a = w.token("a", &[("?identity.export", "")], 20);
    let none = w.token("n", &[("admin", ""), ("send", "all")], 20);
    let confirm = json!({"confirm": true});
    let r = w.agent(&none, "export_identity", confirm.clone());
    assert_eq!(refusal(&r), (DENIED, Some("identity.export")));
    let r = w.agent(&a, "export_identity", json!({}));
    assert_eq!(refusal(&r).0, "confirmation_required");
    let ask = |w: &mut World| {
        let e = w
            .agent(&a, "export_identity", confirm.clone())
            .expect_err("asks");
        assert_eq!(e.app_code(), Some("approval_required"));
        e.data.and_then(|d| d.approval).expect("id")
    };
    let id = ask(&mut w);
    assert_eq!(ask(&mut w), id, "nobody is asked twice");
    let v = w.yes(&id);
    assert_eq!(
        v,
        json!({"approval": id, "state": "allowed", "expires_at": w.now_s() + 600})
    );
    let v = w
        .agent(&a, "export_identity", confirm.clone())
        .expect("the key");
    assert_eq!(v, json!({"nsec": nsec}));
    assert_eq!(w.state(&id)["state"], "done");
    // the yes was for one
    let again = ask(&mut w);
    assert_ne!(again, id);
    w.yes(&again);
    w.change("UPDATE approvals SET expires_at = 1 WHERE state = 'allowed'");
    let third = ask(&mut w);
    assert_ne!(third, again, "the yes came ten minutes ago");
    assert_eq!(w.state(&again)["reason"], "too_late");
    w.says(&third, false).expect("no");
    ask(&mut w);

    let rows = audit_rows(&w, 100);
    let of = |action: &str| {
        rows.iter()
            .filter(|r| r.action == action)
            .collect::<Vec<_>>()
    };
    let its = of("export_identity");
    assert!(
        its.iter()
            .all(|r| r.actor == format!("agent:{}", hex::encode(a)) || r.outcome == "refused")
    );
    assert_eq!(its.iter().filter(|r| r.outcome == "ok").count(), 1);
    // it is in no table but that of the identity, in no form
    let tables = "SELECT group_concat(name) FROM sqlite_master WHERE type = 'table'";
    let names: String = {
        let c = w.d.core.lock().expect("core");
        let conn = c.for_agents().expect("db");
        conn.query_row(tables, [], |r| r.get(0)).expect("tables")
    };
    for t in ["approvals", "events", "audit_log", "agent_permissions"] {
        assert!(names.split(',').any(|n| n == t), "{t}");
        let c = w.d.core.lock().expect("core");
        let conn = c.for_agents().expect("db");
        let mut st = conn.prepare(&format!("SELECT * FROM {t}")).expect("table");
        let n = st.column_count();
        let mut rows = st.query([]).expect("rows");
        while let Some(r) = rows.next().expect("row") {
            for k in 0..n {
                let v = format!("{:?}", r.get_ref(k).expect("value"));
                assert!(!v.contains("nsec1"), "{t}: {v}");
            }
        }
    }
}

/// AP12: the same call again, while it waits and after.
#[test]
fn ap12_asked_again() {
    let mut w = World::with_contacts(&["bob"], 73);
    let bob = w.npub("bob");
    let group = w.conversations("alice", "bob").remove(0);
    let a = w.token("a", ASKS, 600);
    let b = w.token("b", ASKS, 600);
    let text =
        |to: &str, text: &str, key: &str| json!({"to": to, "text": text, "idempotency_key": key});
    let id = w.waits(&a, "send_message", text(&bob, "once", "k"));
    let rows = audit_rows(&w, 1000).len();
    for to in [&bob, &group] {
        let v = w
            .agent(&a, "send_message", text(to, "once", "k"))
            .expect("again");
        assert_eq!((&v["approval"], &v["repeated"]), (&json!(id), &json!(true)));
        assert_eq!(v["state"], "needs_approval");
    }
    assert_eq!(audit_rows(&w, 1000).len(), rows, "nothing new, no row");
    let r = w.agent(&a, "send_message", text(&bob, "twice", "k"));
    assert_eq!(refusal(&r).0, "idempotency_conflict");
    // another agent's key is its own; without a key it is another text
    let other = w.waits(&b, "send_message", text(&bob, "once", "k"));
    assert_ne!(other, id);
    let p = json!({"to": bob, "text": "once"});
    let more = [0, 1].map(|_| w.waits(&a, "send_message", p.clone()));
    assert_ne!(more[0], more[1]);
    // after the yes the key names the message
    let v = w.yes(&id);
    let again = w
        .agent(&a, "send_message", text(&bob, "once", "k"))
        .expect("known");
    assert_eq!(
        (&again["app_event_id"], &again["repeated"]),
        (&v["app_event_id"], &json!(true))
    );
    assert!(again["approval"].is_null());

    // any other call is the same while it waits, whatever the order of its
    // fields; when it is decided it is a new one
    let i = w.waits(&a, "invite.create", json!({"name": "x", "ttl_s": 900}));
    let gate = w.gate();
    let raw = RawValue::from_string(r#"{ "ttl_s": 900, "name": "x" }"#.into()).expect("raw");
    let v = w
        .net
        .call("alice", |n, now| {
            Ok(gate.run(n, now, &a, "invite.create", Some(&raw)))
        })
        .expect("node");
    assert_eq!(v.expect("again")["approval"], json!(i));
    let j = w.waits(&a, "invite.create", json!({"name": "x", "ttl_s": 901}));
    assert_ne!(i, j);
    w.yes(&i);
    let k = w.waits(&a, "invite.create", json!({"name": "x", "ttl_s": 900}));
    assert_ne!(i, k);
}

/// RP8: who decides about a text sees which message it answers.
#[test]
fn rp8_what_waits() {
    let mut w = World::with_contacts(&["bob"], 83);
    let (alice, bob) = (w.npub("alice"), w.npub("bob"));
    let a = w.token("a", ASKS, 600);
    let [one, other] = ["may I?", "or this?"].map(|t| {
        let p = json!({"to": alice, "text": t});
        let sent = w.of("bob", "send_message", p).expect("sent");
        w.run(2 * MIN);
        sent["app_event_id"].clone()
    });
    let call =
        |id: &Value| json!({"to": bob, "text": "yes", "reply_to": id, "idempotency_key": "k"});
    // it is not to wait in vain
    let r = w.agent(&a, "send_message", call(&json!("ab".repeat(32))));
    assert_eq!(refusal(&r), ("refused", Some("no_such_message")));
    let l = w.owner("approvals.list", json!({})).expect("list");
    assert_eq!(rows(&l).len(), 0);

    let id = w.waits(&a, "send_message", call(&one));
    let v = w.state(&id);
    assert_eq!(
        v["call"],
        json!({"text": "yes", "reply_to": one, "untrusted": true})
    );
    let again = w.agent(&a, "send_message", call(&one)).expect("again");
    assert_eq!(
        (&again["approval"], &again["repeated"]),
        (&json!(id), &json!(true))
    );
    let r = w.agent(&a, "send_message", call(&other));
    assert_eq!(refusal(&r).0, "idempotency_conflict");
    let v = w.yes(&id);
    let p = json!({"conv": bob, "app_event_id": v["app_event_id"]});
    let m = w.owner("messages.get", p).expect("message");
    assert_eq!(m["message"]["reply_to"], one);
    let r = w.agent(&a, "send_message", call(&other));
    assert_eq!(refusal(&r).0, "idempotency_conflict");

    // the message it answers is taken back while it waits
    let two = w.conversations("alice", "bob").remove(0);
    w.hold("bob", &two);
    let p = json!({"to": bob, "text": "never mind"});
    let mine = w.owner("send_message", p).expect("sent")["app_event_id"].clone();
    let p = json!({"to": bob, "text": "or do", "reply_to": mine});
    let id = w.waits(&a, "send_message", p);
    let p = json!({"conv": bob, "app_event_id": mine});
    let back = w.owner("messages.withdraw", p).expect("taken back");
    assert_eq!(back["gone"], true);
    let v = w.yes(&id);
    assert_eq!(
        [&v["state"], &v["error"], &v["reason"]],
        [
            &json!("failed"),
            &json!("refused"),
            &json!("no_such_message")
        ]
    );
}

/// SF13: what waits for a yes takes up 1 MiB for an agent and 4 MiB in all; a
/// decision makes room.
#[test]
fn sf13_bytes_that_wait() {
    let mut w = World::with_contacts(&["bob"], 923);
    let bob = w.npub("bob");
    let text = |bytes: usize| json!({"to": bob, "text": "x".repeat(bytes)});
    let full = |r: &Answer| assert_eq!(refusal(r), ("refused", Some("approvals_full")));
    let agents = ["a", "b", "c", "d", "e"].map(|n| w.token(n, &[("?send", "all")], 600));
    let mut ids = Vec::new();
    for a in &agents[..4] {
        for _ in 0..5 {
            ids.push(w.waits(a, "send_message", text(200_000)));
        }
        // the limit of what it writes is another one
        *w.d.agents.ahead.lock().expect("clock") += std::time::Duration::from_secs(60);
        full(&w.agent(a, "send_message", text(200_000)));
    }
    // four times 1 000 000 and some wait: not one more, whoever asks
    full(&w.agent(&agents[4], "send_message", text(200_000)));
    let short = w.waits(&agents[4], "send_message", text(100_000));
    w.says(&ids[0], false).expect("no");
    ids[0] = w.waits(&agents[4], "send_message", text(200_000));
    full(&w.agent(&agents[4], "send_message", text(200_000)));
    // one of its own: the first agent has room for it, and all have
    w.says(&short, false).expect("no");
    w.says(&ids[1], false).expect("no");
    w.waits(&agents[0], "send_message", text(200_000));
}

/// AP18: no agent can make the list so long that nobody can read it. It shows
/// the beginning of a long text and says so; the whole text is shown by its
/// id. What the node would refuse for its length does not wait.
#[test]
fn ap18_long_calls() {
    let mut w = World::with_contacts(&["bob"], 75);
    let bob = w.npub("bob");
    let long = |k: usize| format!("{k:03}{}", "\u{1}".repeat(30_000));
    let mut ids = Vec::new();
    for name in ["a", "b", "c", "d"] {
        let a = w.token(name, &[("?send", "all")], 600);
        for k in 0..16 {
            let p = json!({"to": bob, "text": long(k)});
            ids.push(w.waits(&a, "send_message", p));
        }
    }
    let list = w.owner("approvals.list", json!({})).expect("list");
    let len = serde_json::to_vec(&list).expect("json").len();
    assert!(len < inim_ipc::MAX_LINE / 4, "{len} bytes");
    assert_eq!(rows(&list).len(), 64);
    for (k, r) in rows(&list).iter().enumerate() {
        let part: String = long(k % 16).chars().take(500).collect();
        let want = json!({"text": part, "untrusted": true, "cut": true});
        assert_eq!((&r["id"], &r["call"]), (&json!(ids[k]), &want));
    }
    let whole = json!({"text": long(5), "untrusted": true});
    assert_eq!(w.state(&ids[5])["call"], whole);
    w.says(&ids[5], true).expect("yes");
    let group = w.conversations("alice", "bob").remove(0);
    assert_eq!(w.texts("alice", &group), [long(5)]);
    for id in &ids {
        w.says(id, false).ok();
    }

    let asks = w.token("e", ASKS, 600);
    let may = w.token("f", &[("send", "all"), ("search", "")], 600);
    // what just fits is shown whole
    let just = json!({"npub": stranger(9), "note": "п".repeat(500)});
    w.waits(&asks, "search.start", just.clone());
    let list = w.owner("approvals.list", json!({})).expect("list");
    let call = &rows(&list)[0]["call"];
    assert_eq!(call["note"], just["note"]);
    assert!(call["cut"].is_null());
    // the same answer as to an agent that need not ask
    let text = json!({"to": bob, "text": "x".repeat(inim_node::MAX_APP_PAYLOAD)});
    let note = json!({"npub": stranger(8), "note": "x".repeat(9_000)});
    for a in [&asks, &may] {
        let r = w.agent(a, "send_message", text.clone());
        assert_eq!(refusal(&r), ("refused", Some("frame_too_large")));
        let r = w.agent(a, "search.start", note.clone());
        assert_eq!(refusal(&r), ("refused", Some("text_too_long")));
    }
    let open = w.number("SELECT count(*) FROM approvals WHERE settled_at IS NULL");
    assert_eq!(open, 1);
}

/// AP18: of the calls that are over the list has the last hundred; those of
/// other agents do not push one's own out.
#[test]
fn ap18_the_last_hundred() {
    let mut w = World::new(&[], 76);
    let (a, b) = (w.token("a", ASKS, 600), w.token("b", ASKS, 600));
    let over = |w: &mut World, id: &AgentId, n: u32| -> Vec<Value> {
        (0..n)
            .map(|k| {
                let call = w.waits(id, "invite.create", json!({"name": format!("{k}")}));
                w.agent(id, "approvals.withdraw", json!({"id": call}))
                    .expect("taken back");
                json!(call)
            })
            .collect()
    };
    let its = over(&mut w, &a, 2);
    let others = over(&mut w, &b, 101);
    let waits = w.waits(&a, "invite.create", json!({}));
    let ids = |v: Answer| -> Vec<Value> {
        let v = v.expect("list");
        rows(&v).iter().map(|r| r["id"].clone()).collect()
    };
    let all = json!({"settled": true});
    let seen = ids(w.owner("approvals.list", all.clone()));
    assert_eq!(seen, [&others[1..], &[json!(waits)]].concat());
    let seen = ids(w.agent(&a, "approvals.list", all));
    assert_eq!(seen, [&its[..], &[json!(waits)]].concat());
    assert_eq!(ids(w.owner("approvals.list", json!({}))), [json!(waits)]);
}

/// AP13: the audit log has who asked, who decided and what ran, and nothing
/// of what was said.
#[test]
fn ap13_audit() {
    let mut w = World::with_contacts(&["bob"], 74);
    let bob = w.npub("bob");
    let a = w.token("a", ASKS, 600);
    let decides = w.token("s", &[("approvals.resolve", "")], 600);
    let from = audit_rows(&w, 1000).len();
    let id = w.waits(
        &a,
        "send_message",
        json!({"to": bob, "text": "unwritten", "idempotency_key": "unsaid"}),
    );
    let v = w
        .agent(
            &decides,
            "approvals.resolve",
            json!({"id": id, "approve": true}),
        )
        .expect("yes");
    let j = w.waits(
        &a,
        "contacts.rename",
        json!({"npub": bob, "petname": "unspoken"}),
    );
    w.says(&j, false).expect("no");
    let k = w.waits(&a, "invite.create", json!({}));
    w.agent(&a, "approvals.withdraw", json!({"id": k}))
        .expect("taken back");
    let no = |id: &str| {
        id.trim_start_matches("call:")
            .parse::<i64>()
            .expect("number")
    };
    let (agent, supervisor) = (
        format!("agent:{}", hex::encode(a)),
        format!("agent:{}", hex::encode(decides)),
    );
    let rows: Vec<(String, String, String, Value)> = audit_rows(&w, 1000)
        .into_iter()
        .skip(from)
        .map(|r| {
            (
                r.actor,
                r.action,
                r.outcome,
                serde_json::from_str(&r.detail.unwrap_or_default()).unwrap_or_default(),
            )
        })
        .collect();
    let group = w.conversations("alice", "bob").remove(0);
    let short = hex::encode(&w.net.npub("bob")[..4]);
    let row =
        |who: &str, action: &str, d: Value| (who.to_owned(), action.to_owned(), "ok".to_owned(), d);
    let want = [
        row(
            &agent,
            "send_message",
            json!({"bytes": 9, "conversation": group, "waits": no(&id)}),
        ),
        // the row of who decides comes first, and is completed last
        row(
            &supervisor,
            "approvals.resolve",
            json!({"approval": no(&id), "approve": true, "state": "done"}),
        ),
        row(
            &agent,
            "send_message",
            json!({"approval": no(&id), "bytes": 9, "conversation": group, "message": v["app_event_id"]}),
        ),
        row(
            &agent,
            "contacts.rename",
            json!({"npub": short, "waits": no(&j)}),
        ),
        row(&agent, "invite.create", json!({"waits": no(&k)})),
        row(
            &agent,
            "approvals.withdraw",
            json!({"approval": no(&k), "state": "withdrawn"}),
        ),
    ];
    assert_eq!(rows, want);
    for secret in ["unwritten", "unsaid", "unspoken"] {
        let c = format!("SELECT count(*) FROM audit_log WHERE instr(detail, '{secret}')");
        assert_eq!(w.number(&c), 0, "{secret}");
    }
    // the owner's no is written down by inimd, not by the node's thread
    let (raw, r) = (
        raw(&json!({"id": j, "approve": false})),
        Ok(json!({"state": "rejected"})),
    );
    let (_, d) = crate::agent_gate::owner_row("approvals.resolve", Some(&raw), &r).expect("a row");
    assert_eq!(
        d,
        json!({"approval": no(&j), "approve": false, "state": "rejected"})
    );
}

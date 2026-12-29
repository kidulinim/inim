//! Rows ON1 … ON11, ON14, RP6 and RP7 of docs/plans/p6-test-matrix.md, in the
//! world of `world.rs`. What a killed inimd leaves behind: `tests/texts.rs`.

use std::collections::BTreeSet;
use std::time::Duration;

use inim_node::{CrashPoint, NodeEvent};

use super::*;
use crate::agent_gate::{for_owner, owner_row};
use crate::world::*;

/// Who calls: the owner of Alice's profile, or an agent.
type By = Option<AgentId>;

const CONFLICT: &str = "idempotency_conflict";

fn text(to: &str, text: &str) -> Value {
    json!({"to": to, "text": text})
}

fn keyed(to: &str, text: &str, key: &str) -> Value {
    json!({"to": to, "text": text, "idempotency_key": key})
}

fn taking_back(conv: &str, sent: &Value) -> Value {
    json!({"conv": conv, "app_event_id": sent["app_event_id"]})
}

impl World {
    fn send(&mut self, by: By, p: Value) -> Answer {
        self.call(by, "send_message", p)
    }

    fn call(&mut self, by: By, method: &str, p: Value) -> Answer {
        match by {
            None => self.owner(method, p),
            Some(a) => self.agent(&a, method, p),
        }
    }

    /// The conversation with `who`, by its id.
    fn with(&mut self, who: &str) -> String {
        self.conversations("alice", who).remove(0)
    }

    /// Rows about texts: of keys, and of who wrote them.
    fn kept(&self) -> (i64, i64) {
        (
            self.number("SELECT count(*) FROM text_keys"),
            self.number("SELECT count(*) FROM agent_texts"),
        )
    }

    /// Everything in Alice's tables about texts, as text.
    fn dump(&self) -> String {
        let c = self.d.core.lock().expect("core");
        let conn = c.for_agents().expect("db");
        let mut out = String::new();
        for sql in [
            "SELECT actor || key || hex(conversation) || hex(message)
                 || ifnull(hex(text_hash), '-') || taken FROM text_keys",
            "SELECT hex(message) || hex(agent) FROM agent_texts",
        ] {
            let mut st = conn.prepare(sql).expect("prepare");
            let rows = st.query_map([], |r| r.get::<_, String>(0)).expect("rows");
            out.extend(rows.map(|r| r.expect("row") + "\n"));
        }
        out
    }

    /// Alice's node dies and comes back.
    fn dies(&mut self) {
        self.net.restart(0).expect("restart");
    }

    /// Takes the first right of an agent.
    fn take_right(&self, id: &AgentId) {
        let c = self.d.core.lock().expect("core");
        let conn = c.for_agents().expect("db");
        let all = inim_core::agents::load(conn, false).expect("agents");
        let right = all.iter().find(|a| a.id == *id).expect("it").rights[0].id;
        inim_core::agents::revoke_right(conn, 1, id, right).expect("revoked");
        self.d.agents.load(&c).expect("load");
    }

    /// The tags of Alice's texts in `conv`.
    fn salts(&mut self, conv: &str) -> Vec<Vec<Vec<String>>> {
        let g = hex::decode(conv).expect("hex");
        let rows = self.net.n("alice").db().messages(&g).expect("messages");
        rows.iter()
            .filter(|r| r.kind == MARMOT_APP_EVENT_KIND_CHAT)
            .map(|r| MarmotAppEvent::decode(&r.payload).expect("event").tags)
            .collect()
    }
}

fn fields(v: &Value) -> Vec<&str> {
    let o = v.as_object().expect("object");
    o.keys().map(String::as_str).collect()
}

/// ON1: the same call again is the same message: whoever calls, however they
/// name the conversation, and whatever has become of the message.
#[test]
fn on1_same_key_one_message() {
    let mut w = World::with_contacts(&["bob"], 61);
    let bob = w.npub("bob");
    let gb = w.with("bob");
    // the first of the two may send one text a minute
    let one = w.token("one", &[("send", &bob)], 1);
    let two = w.token("two", &[("send", "all")], 600);
    let names = [
        bob.clone(),
        gb.clone(),
        format!(" {gb}\n"),
        gb.to_uppercase(),
    ];
    let callers = [None, Some(one), Some(two)];
    let mut firsts = Vec::new();
    for by in callers {
        let first = w.send(by, keyed(&bob, "once", "k")).expect("sent");
        assert_eq!(
            fields(&first),
            ["app_event_id", "delivery", "group", "repeated", "state"]
        );
        assert_eq!(
            [&first["group"], &first["state"], &first["repeated"]],
            [&json!(gb), &json!("queued"), &json!(false)]
        );
        for to in names.iter().cycle().take(12) {
            let again = w.send(by, keyed(to, "once", "k")).expect("again");
            assert_eq!(fields(&again), fields(&first));
            assert_eq!(
                [&again["app_event_id"], &again["group"], &again["repeated"]],
                [&first["app_event_id"], &json!(gb), &json!(true)]
            );
            assert_eq!(again["delivery"][0]["npub"], bob.as_str());
            let state = again["state"].as_str().expect("state");
            assert!(["queued", "sent"].contains(&state), "{state}");
        }
        firsts.push(first["app_event_id"].clone());
    }
    let ids: BTreeSet<String> = firsts.iter().map(Value::to_string).collect();
    assert_eq!(ids.len(), 3, "a key is its caller's own");
    assert_eq!(w.kept(), (3, 2));
    w.run(2 * MIN);
    for dies in [false, true] {
        if dies {
            w.dies();
        }
        for (by, first) in callers.into_iter().zip(&firsts) {
            let again = w.send(by, keyed(&bob, "once", "k")).expect("again");
            assert_eq!(again["app_event_id"], *first);
            assert_eq!(again["state"], "delivered");
            assert_eq!(again["delivery"][0]["state"], "delivered");
        }
    }
    w.run(2 * MIN);
    for who in ["alice", "bob"] {
        assert_eq!(w.texts(who, &gb), ["once"; 3], "{who}");
    }
}

/// ON2: a key that was used for something else is no way to send, and says
/// nothing a caller may not know.
#[test]
fn on2_another_request_with_the_same_key() {
    let mut w = World::with_contacts(&["bob", "carol"], 62);
    let three = w.group(&["bob", "carol"]);
    let (bob, carol) = (w.npub("bob"), w.npub("carol"));
    let (gb, gc) = (w.with("bob"), w.with("carol"));
    let all = w.token("all", &[("send", "all")], 600);
    let bobs = w.token("bobs", &[("send", &bob)], 600);
    for by in [None, Some(all)] {
        let first = w.send(by, keyed(&bob, "one", "k")).expect("sent");
        for (to, text) in [
            (&bob, "two"),
            (&gb, "two"),
            (&gb, "one "),
            (&carol, "one"),
            (&gc, "one"),
            (&three, "one"),
        ] {
            let r = w.send(by, keyed(to, text, "k"));
            assert_eq!(refusal(&r).0, CONFLICT, "{to} {text}");
        }
        let again = w.send(by, keyed(&bob, "one", "k")).expect("as it was");
        assert_eq!(again["app_event_id"], first["app_event_id"]);
    }
    // outside of its right an agent hears what it hears without a key
    w.send(Some(bobs), keyed(&bob, "one", "k")).expect("sent");
    let elsewhere = [
        carol,
        gc.clone(),
        three.clone(),
        stranger(9),
        "ab".repeat(16),
    ];
    for to in &elsewhere {
        let r = [
            keyed(to, "one", "k"),
            keyed(to, "one", "new"),
            text(to, "one"),
        ]
        .map(|p| line(w.send(Some(bobs), p)));
        assert!(r[0] == r[1] && r[1] == r[2], "{to}");
    }
    let r = w.send(Some(bobs), keyed(&gc, "one", "k"));
    assert_eq!(refusal(&r), (DENIED, Some("send")));
    // without the right it does not hear what became of its own text either,
    // also when it still may write to somebody else
    let both = w.token("both", &[("send", &bob), ("send", &gc)], 600);
    w.send(Some(both), keyed(&bob, "one", "k")).expect("sent");
    for agent in [bobs, both] {
        w.take_right(&agent);
        let r = w.send(Some(agent), keyed(&bob, "one", "k"));
        assert_eq!(refusal(&r), (DENIED, Some("send")));
    }
    w.run(2 * MIN);
    assert_eq!(w.texts("bob", &gb), ["one"; 4]);
    assert!(w.texts("carol", &gc).is_empty() && w.texts("carol", &three).is_empty());
}

/// ON3, the part inside the node: it dies at every point of a send, and
/// between the steps of inimd. The call is made again until it is answered.
#[test]
fn on3_a_crash_at_every_step() {
    let mut w = World::with_contacts(&["bob"], 63);
    let bob = w.npub("bob");
    let gb = w.with("bob");
    let a = w.token("a", &[("send", &bob)], 600);
    // more than one datagram
    let long = "long ".repeat(4_000);
    let mut want = Vec::new();
    for by in [None, Some(a)] {
        for (k, at) in [
            CrashPoint::MessageAfterStored,
            CrashPoint::AfterSendBeforeFreeze,
            CrashPoint::AfterFreezeBeforeTransmit,
            CrashPoint::BetweenFragments,
        ]
        .into_iter()
        .enumerate()
        {
            let call = keyed(
                &bob,
                &format!("{} {k} {long}", by.is_some()),
                &format!("k{k}"),
            );
            w.net.n("alice").arm_crash(at);
            let r = w.send(by, call.clone());
            assert_eq!(refusal(&r).0, "node_failed", "{at:?}");
            w.dies();
            let again = w.send(by, call.clone()).expect("answered");
            assert_eq!(again["repeated"], true, "{at:?}: the node had it");
            w.run(2 * MIN);
            let last = w.send(by, call.clone()).expect("answered");
            assert_eq!(last["app_event_id"], again["app_event_id"]);
            assert_eq!(last["state"], "delivered", "{at:?}");
            want.push(call["text"].as_str().expect("text").to_owned());
        }

        // inimd died before the node got it: nobody ever had it
        let call = keyed(&bob, &format!("{} before", by.is_some()), "before");
        let dead = [by.map_or(1, |_| 2); 32];
        {
            let c = w.d.core.lock().expect("core");
            let t = NewText {
                by: by.as_ref(),
                key: Some("before"),
                conversation: &hex::decode(&gb).expect("hex"),
                peer: None,
                message: &dead,
                text: "whatever it was",
                reply_to: None,
            };
            texts::begin(c.for_agents().expect("db"), w.net.now / 1000, &t).expect("begin");
        }
        let first = w.send(by, call.clone()).expect("sent");
        assert_eq!(first["repeated"], false);
        assert!(!w.dump().contains(&hex::encode_upper(dead)), "{}", w.dump());
        want.push(call["text"].as_str().expect("text").to_owned());

        let again = w.send(by, call).expect("again");
        assert_eq!(again["app_event_id"], first["app_event_id"]);
        assert_eq!(again["repeated"], true);
    }
    w.run(2 * MIN);
    want.sort();
    for who in ["alice", "bob"] {
        let mut got = w.texts(who, &gb);
        got.sort();
        assert_eq!(got.len(), want.len(), "{who}");
        assert!(got == want, "{who}");
    }
}

/// ON4: a text the node refused leaves nothing, and its key is free; one the
/// node has stored is sent, whatever went wrong afterwards.
#[test]
fn on4_refused_or_stored() {
    let mut w = World::with_contacts(&["bob", "carol"], 64);
    let carol = w.npub("carol");
    let (gb, gc) = (w.with("bob"), w.with("carol"));
    let a = w.token("a", &[("send", "all")], 600);
    let bob = w.npub("bob");
    w.owner("contacts.revoke", json!({"npub": bob}))
        .expect("revoked");
    for (by, kept) in [(None, (1, 0)), (Some(a), (2, 1))] {
        let r = w.send(by, keyed(&gb, "no", "k"));
        assert_eq!(refusal(&r).0, "access_revoked");
        assert_eq!(w.kept(), (kept.0 - 1, 0));
        let r = w.send(by, keyed(&carol, "yes", "k")).expect("free");
        assert_eq!(r["repeated"], false);
        assert_eq!(w.kept(), kept);
    }
    let r = w.send(Some(a), text(&gb, "no"));
    assert_eq!(refusal(&r).0, "access_revoked");
    assert_eq!(w.kept(), (2, 1), "of one without a key neither");

    // the node fails when it has the text
    let sql = |w: &mut World, sql: &str| {
        let n = w.net.n("alice");
        n.db().storage().conn().execute_batch(sql).expect("sql");
    };
    for by in [None, Some(a)] {
        sql(
            &mut w,
            "CREATE TRIGGER broken BEFORE INSERT ON own_events
             BEGIN SELECT RAISE(ABORT, 'on purpose'); END",
        );
        let first = w.send(by, keyed(&carol, "stored", "s")).expect("stored");
        assert_eq!(
            (&first["state"], &first["repeated"]),
            (&json!("queued"), &json!(false))
        );
        sql(&mut w, "DROP TRIGGER broken");
        w.dies();
        w.run(2 * MIN);
        let again = w.send(by, keyed(&carol, "stored", "s")).expect("again");
        assert_eq!(again["app_event_id"], first["app_event_id"]);
        assert_eq!(again["state"], "delivered");
    }
    let mut got = w.texts("carol", &gc);
    got.sort();
    assert_eq!(got, ["stored", "stored", "yes", "yes"]);
    assert!(w.texts("bob", &gb).is_empty());
}

/// ON5: two equal texts within a second are two messages, and an id does not
/// tell whoever sees only ids what the text was.
#[test]
fn on5_equal_texts() {
    let mut w = World::with_contacts(&["bob", "carol"], 65);
    let three = w.group(&["bob", "carol"]);
    let gb = w.with("bob");
    let a = w.token("a", &[("send", "all")], 600);
    let mut ids = BTreeSet::new();
    for conv in [&gb, &three] {
        for by in [None, Some(a)] {
            for p in [
                text(conv, "equal"),
                text(conv, "equal"),
                keyed(conv, "equal", &format!("1 {conv}")),
                keyed(conv, "equal", &format!("2 {conv}")),
            ] {
                let r = w.send(by, p).expect("sent");
                assert_eq!(r["repeated"], false);
                ids.insert(r["app_event_id"].to_string());
            }
        }
    }
    assert_eq!(ids.len(), 16);
    let mut salts = BTreeSet::new();
    for conv in [&gb, &three] {
        for tags in w.salts(conv) {
            assert_eq!(tags.len(), 1, "{tags:?}");
            assert_eq!((tags[0].len(), tags[0][0].as_str()), (2, "salt"));
            let salt = hex::decode(&tags[0][1]).expect("hex");
            assert_eq!(salt.len(), 8);
            salts.insert(salt);
        }
    }
    assert_eq!(salts.len(), 16);
    w.run(2 * MIN);
    for (who, conv) in [("bob", &gb), ("bob", &three), ("carol", &three)] {
        assert_eq!(w.texts(who, conv), ["equal"; 8], "{who}");
    }
}

/// ON6: a key is remembered for seven days.
#[test]
fn on6_a_key_ends() {
    let mut w = World::with_contacts(&["bob"], 66);
    let bob = w.npub("bob");
    let gb = w.with("bob");
    let a = w.token("a", &[("send", &bob)], 600);
    for by in [None, Some(a)] {
        let first = w.send(by, keyed(&bob, "weekly", "k")).expect("sent");
        w.change("UPDATE text_keys SET at = at - 604800 + 1");
        let again = w.send(by, keyed(&bob, "weekly", "k")).expect("again");
        assert_eq!(again["app_event_id"], first["app_event_id"]);
        w.change("UPDATE text_keys SET at = at - 1");
        let next = w.send(by, keyed(&bob, "weekly", "k")).expect("free");
        assert_eq!(next["repeated"], false);
        assert_ne!(next["app_event_id"], first["app_event_id"]);
        assert_eq!(w.kept().0, 1, "the old one is dropped");
    }
    // which agent wrote a text is not forgotten with the key
    assert_eq!(w.kept().1, 2);
    w.run(2 * MIN);
    assert_eq!(w.texts("bob", &gb), ["weekly"; 4]);
}

/// ON7: a text is taken back; the answer says who has it and who may.
#[test]
fn on7_withdraw() {
    let mut w = World::with_contacts(&["bob", "carol"], 67);
    let three = w.group(&["bob", "carol"]);
    let (bob, carol) = (w.npub("bob"), w.npub("carol"));
    let gb = w.with("bob");
    let a = w.token("a", &[("send", "all")], 600);
    let not_found = json!({"code": "not_found"});
    let code = |r: &Answer| json!({"code": refusal(r).0});
    for by in [None, Some(a)] {
        // Bob has it
        let has = w.send(by, text(&bob, "has it")).expect("sent");
        w.run(2 * MIN);
        let r = w.call(by, "messages.withdraw", taking_back(&bob, &has));
        assert_eq!(
            r.expect("withdrawn"),
            json!({"app_event_id": has["app_event_id"], "group": gb, "state": "delivered",
                   "gone": false, "maybe": [], "has": [bob]})
        );
        // it left for him, and he does not answer
        w.away("bob");
        let maybe = w.send(by, keyed(&bob, "on its way", "k")).expect("sent");
        w.run(5_000);
        for _ in 0..2 {
            let r = w.call(by, "messages.withdraw", taking_back(&gb, &maybe));
            assert_eq!(
                r.expect("withdrawn"),
                json!({"app_event_id": maybe["app_event_id"], "group": gb,
                       "state": "withdrawn", "gone": false, "maybe": [bob], "has": []})
            );
        }
        let again = w.send(by, keyed(&bob, "on its way", "k")).expect("again");
        assert_eq!(
            [&again["app_event_id"], &again["state"], &again["repeated"]],
            [&maybe["app_event_id"], &json!("withdrawn"), &json!(true)]
        );
        w.back("bob");
        w.run(5 * MIN);
        // one of two has it
        w.away("bob");
        let some = w.send(by, text(&three, "carol has it")).expect("sent");
        w.run(5_000);
        let r = w
            .call(by, "messages.withdraw", taking_back(&three, &some))
            .expect("withdrawn");
        assert_eq!(
            [&r["state"], &r["gone"], &r["maybe"], &r["has"]],
            [
                &json!("withdrawn"),
                &json!(false),
                &json!([bob]),
                &json!([carol])
            ]
        );
        // the group has moved on since
        w.rename(&three);
        w.run(5_000);
        let late = w.send(by, text(&three, "too late")).expect("sent");
        w.run(5_000);
        w.rename(&three);
        w.run(5_000);
        let r = w.call(by, "messages.withdraw", taking_back(&three, &late));
        assert_eq!(refusal(&r), ("refused", Some("already_sent")));
        w.back("bob");
        w.run(30 * MIN);
        // it never left
        w.hold("bob", &gb);
        let never = w.send(by, text(&bob, "never left")).expect("sent");
        w.run(5_000);
        let r = w.call(by, "messages.withdraw", taking_back(&bob, &never));
        assert_eq!(
            r.expect("withdrawn"),
            json!({"app_event_id": never["app_event_id"], "group": gb, "state": "withdrawn",
                   "gone": true, "maybe": [], "has": []})
        );
        assert!(!w.texts("alice", &gb).contains(&"never left".to_owned()));
        let r = w.call(by, "messages.withdraw", taking_back(&bob, &never));
        assert_eq!(code(&r), not_found, "nothing is left to take back");
        w.back("bob");
        w.run(30 * MIN);
        // whose text is meant: in this conversation, mine, and a text
        for (conv, sent) in [
            (&three, &has),
            (&gb, &json!({"app_event_id": "00".repeat(32)})),
        ] {
            let r = w.call(by, "messages.withdraw", taking_back(conv, sent));
            assert_eq!(code(&r), not_found);
        }
        for bad in ["", "00", &"zz".repeat(32), &"00".repeat(33)] {
            let p = json!({"conv": gb, "app_event_id": bad});
            let r = w.call(by, "messages.withdraw", p);
            assert_eq!(refusal(&r).0, "invalid_params", "{bad}");
        }
    }
    let of = |w: &mut World, who: &str, dir: &str, kind: u64| {
        let m = w
            .of(who, "messages.list", json!({"conv": gb, "limit": 200}))
            .expect("list");
        let m = m["messages"].as_array().expect("list").clone();
        m.into_iter()
            .find(|m| m["direction"] == dir && m["kind"] == kind)
            .expect("one")
    };
    let alice = w.npub("alice");
    w.of("bob", "send_message", text(&alice, "bob's"))
        .expect("sent");
    w.run(2 * MIN);
    for (dir, kind) in [("in", 9), ("out", INIM_APP_KIND)] {
        let other = of(&mut w, "alice", dir, kind);
        for by in [None, Some(a)] {
            let r = w.call(by, "messages.withdraw", taking_back(&gb, &other));
            assert_eq!(code(&r), not_found, "{dir} {kind}");
        }
    }
    let mut got = w.texts("bob", &gb);
    got.sort();
    assert_eq!(got, ["bob's", "has it", "has it"]);
    assert_eq!(w.texts("bob", &three), ["too late"; 2]);
    let mut got = w.texts("carol", &three);
    got.sort();
    assert_eq!(
        got,
        ["carol has it", "carol has it", "too late", "too late"]
    );
}

/// ON8: a text that was taken back does not go out through its key, and what
/// was forgotten is forgotten here too.
#[test]
fn on8_a_withdrawn_key_is_spent() {
    let mut w = World::with_contacts(&["bob", "carol"], 68);
    let (bob, carol) = (w.npub("bob"), w.npub("carol"));
    let gb = w.with("bob");
    let a = w.token("a", &[("send", "all")], 600);
    w.hold("bob", &gb);
    let spent = |w: &mut World, by: By, key: &str, first: &Value| {
        for (to, words) in [(&bob, "secret"), (&gb, "secret"), (&bob, "another")] {
            let r = w.send(by, keyed(to, words, key)).expect("answered");
            assert_eq!(
                r,
                json!({"app_event_id": first["app_event_id"], "group": gb,
                       "state": "withdrawn", "repeated": true, "delivery": []})
            );
        }
        let r = w.send(by, keyed(&carol, "secret", key));
        assert_eq!(refusal(&r).0, CONFLICT);
    };
    for by in [None, Some(a)] {
        let first = w.send(by, keyed(&bob, "secret", "k")).expect("sent");
        w.call(by, "messages.withdraw", taking_back(&bob, &first))
            .expect("gone");
        assert_eq!(w.number("SELECT count(text_hash) FROM text_keys"), 0);
        assert_eq!(w.kept().1, 0, "whose it was");
        spent(&mut w, by, "k", &first);

        // inimd died when the node had forgotten it, before that was done here
        let first = w.send(by, keyed(&bob, "secret", "l")).expect("sent");
        w.change(
            "CREATE TRIGGER dies BEFORE UPDATE OF text_hash ON text_keys
             BEGIN SELECT RAISE(ABORT, 'on purpose'); END",
        );
        let r = w.call(by, "messages.withdraw", taking_back(&bob, &first));
        assert_eq!(r.expect("gone")["gone"], true);
        w.change("DROP TRIGGER dies");
        w.dies();
        assert_eq!(w.number("SELECT count(text_hash) FROM text_keys"), 1);
        spent(&mut w, by, "l", &first);
        assert_eq!(w.number("SELECT count(text_hash) FROM text_keys"), 0);
        assert_eq!(w.kept().1, 0);
    }
    w.back("bob");
    w.run(30 * MIN);
    assert!(w.texts("bob", &gb).is_empty() && w.texts("alice", &gb).is_empty());
}

/// ON9: an agent takes back what it wrote itself, and nothing else.
#[test]
fn on9_an_agents_own() {
    let mut w = World::with_contacts(&["bob", "carol"], 69);
    let (bob, gb, gc) = (w.npub("bob"), w.with("bob"), w.with("carol"));
    let rights = [("send", bob.as_str()), ("read", bob.as_str())];
    let (a, b) = (w.token("a", &rights, 600), w.token("b", &rights, 600));
    w.hold("bob", &gb);
    let owners = w.owner("send_message", text(&bob, "the owner's"));
    let owners = owners.expect("sent");
    let mut its: Vec<Value> = Vec::new();
    for k in 0..4 {
        let p = match k % 2 {
            0 => text(&bob, "a's"),
            _ => keyed(&bob, "a's", &format!("k{k}")),
        };
        its.push(w.agent(&a, "send_message", p).expect("sent"));
    }
    // somebody else's, the owner's, and none
    let none = json!({"app_event_id": "00".repeat(32)});
    let mut answers: BTreeSet<Vec<u8>> = BTreeSet::new();
    for (id, sent) in [(&b, &its[0]), (&b, &its[1]), (&a, &owners), (&a, &none)] {
        answers.insert(line(w.agent(
            id,
            "messages.withdraw",
            taking_back(&bob, sent),
        )));
    }
    assert_eq!(answers.len(), 1, "one answer for all");
    let r = w.agent(&a, "messages.withdraw", taking_back(&bob, &owners));
    assert_eq!(refusal(&r).0, "not_found");
    // by the wrong conversation, or without a right: as when it sends there
    for conv in [&gc, &"ab".repeat(16)] {
        let r = w.agent(&a, "messages.withdraw", taking_back(conv, &its[0]));
        assert_eq!(refusal(&r), (DENIED, Some("send")));
    }
    let reader = w.token("reader", &[("read", &bob)], 600);
    let r = w.agent(&reader, "messages.withdraw", taking_back(&bob, &its[0]));
    assert_eq!(refusal(&r), (DENIED, Some("send")));
    // its own, also when it is asked after a restart
    w.dies();
    for sent in &its[..2] {
        let r = w.agent(&a, "messages.withdraw", taking_back(&gb, sent));
        assert_eq!(r.expect("its own")["gone"], true);
    }
    // the owner anybody's
    let r = w.owner("messages.withdraw", taking_back(&bob, &its[2]));
    assert_eq!(r.expect("the owner")["gone"], true);
    w.take_right(&a);
    let r = w.agent(&a, "messages.withdraw", taking_back(&bob, &its[3]));
    assert_eq!(refusal(&r), (DENIED, Some("send")));
    w.back("bob");
    w.run(30 * MIN);
    let mut got = w.texts("bob", &gb);
    got.sort();
    assert_eq!(got, ["a's", "the owner's"]);
}

/// ON10: what counts as a text, and what the audit log keeps.
#[test]
fn on10_limits_and_audit() {
    let mut w = World::with_contacts(&["bob"], 70);
    let bob = w.npub("bob");
    let gb = w.with("bob");
    // as many withdrawals as texts, counted apart
    let b = w.token("b", &[("send", &bob)], 2);
    w.away("bob");
    let left = w.send(Some(b), text(&bob, "left")).expect("sent");
    w.send(Some(b), text(&bob, "left too")).expect("sent");
    w.run(5_000);
    for _ in 0..2 {
        w.agent(&b, "messages.withdraw", taking_back(&bob, &left))
            .expect("two");
    }
    let r = w.agent(&b, "messages.withdraw", taking_back(&bob, &left));
    assert_eq!(refusal(&r).0, "rate_limited");
    w.back("bob");
    w.run(5 * MIN);

    let a = w.token("a", &[("send", &bob)], 2);
    w.hold("bob", &gb);
    let from = audit_rows(&w, 1000).len();
    let first = w.send(Some(a), keyed(&bob, "zq-text", "zq-key"));
    let first = first.expect("sent");
    for _ in 0..30 {
        w.send(Some(a), keyed(&bob, "zq-text", "zq-key"))
            .expect("not a text");
    }
    let r = w.send(Some(a), keyed(&bob, "other", "zq-key"));
    assert_eq!(refusal(&r).0, CONFLICT);
    w.send(Some(a), keyed(&bob, "second", "2")).expect("sent");
    let r = w.send(Some(a), keyed(&bob, "third", "3"));
    assert_eq!(refusal(&r).0, "rate_limited");
    w.agent(&a, "messages.withdraw", taking_back(&bob, &first))
        .expect("not a text");
    w.send(Some(a), keyed(&bob, "zq-text", "zq-key"))
        .expect("not a text");
    let r = w.agent(&a, "messages.withdraw", taking_back(&bob, &first));
    assert_eq!(refusal(&r).0, "not_found");
    *w.d.agents.ahead.lock().expect("clock") += Duration::from_secs(60);
    let third = w.send(Some(a), keyed(&bob, "third", "3")).expect("free");
    assert_eq!(third["repeated"], false);

    let rows = audit_rows(&w, 1000).split_off(from);
    let id = &first["app_event_id"];
    let row = |r: &inim_core::audit::AuditEntry| {
        assert_eq!(r.actor, inim_core::audit::agent_actor(&a));
        let d: Value = serde_json::from_str(r.detail.as_deref().expect("detail")).expect("json");
        (r.action.clone(), r.outcome.clone(), d)
    };
    let sent = json!({"conversation": gb, "message": id, "bytes": 7});
    let mut again = sent.clone();
    again["repeated"] = json!(true);
    let ok = |action: &str, d: &Value| (action.to_owned(), "ok".to_owned(), d.clone());
    // One row for a text and one for the first time it is asked for again:
    // no more for the others, nor for a conflict, one text too many, and what
    // is not there.
    assert_eq!(rows.len(), 5, "{rows:?}");
    assert_eq!(row(&rows[0]), ok("send_message", &sent));
    assert_eq!(row(&rows[1]), ok("send_message", &again));
    assert_eq!(
        row(&rows[3]),
        ok(
            "messages.withdraw",
            &json!({"conversation": gb, "message": id, "gone": true, "maybe": 0, "has": 0})
        )
    );
    for (k, r) in [(2, "second"), (4, "third")] {
        assert_eq!(row(&rows[k]).2["bytes"], r.len());
    }
    let all = serde_json::to_string(&rows).expect("json");
    assert!(!all.contains("zq-"), "a text or a key is in the audit log");
    // the owner's texts are nobody's business
    for (method, r) in [
        ("send_message", Ok(first.clone())),
        ("messages.withdraw", Err(not_found("message"))),
    ] {
        assert!(owner_row(method, None, &r).is_none(), "{method}");
    }
}

/// ON11: what can be a key and an id.
#[test]
fn on11_form() {
    let send = |key: Value| {
        let p = json!({"to": "x", "text": "t", "idempotency_key": key});
        parse_send(Some(&raw(&p)))
    };
    for good in ["a", " a ", "7:00 будильник", &"ж".repeat(128)] {
        let p = send(json!(good)).expect("a key");
        assert_eq!(p.idempotency_key.as_deref(), Some(good));
    }
    assert!(send(Value::Null).expect("none").idempotency_key.is_none());
    for bad in [
        json!(""),
        json!("a\nb"),
        json!("a\u{7f}"),
        json!("x".repeat(129)),
        json!(7),
    ] {
        let e = send(bad.clone()).expect_err("no key");
        assert_eq!(e.app_code(), Some("invalid_params"), "{bad}");
    }
    let keys: BTreeSet<String> = (0..100)
        .map(|_| inim_ipc::new_idempotency_key().expect("key"))
        .collect();
    assert_eq!(keys.len(), 100);
    assert!(keys.iter().all(|k| texts::is_key(k)));
}

/// ON14: a contact that was added again. What was written to it before stays
/// where it was, also for whoever asks again; the npub names the new
/// conversation, and nobody who may read the former one hears of that. A
/// group that came down to the two of us is neither.
#[test]
fn on14_added_again() {
    let mut w = World::with_contacts(&["bob", "carol"], 74);
    let (alice, bob) = (w.npub("alice"), w.npub("bob"));
    let old = w.with("bob");
    let other = w.group(&["bob", "carol"]);
    let (g, carol) = (hex::decode(&other).expect("hex"), w.net.npub("carol"));
    w.net
        .call("alice", |n, now| n.remove(&g, &[carol], now))
        .expect("Carol goes");
    let rights = [("send", bob.as_str()), ("read", bob.as_str())];
    let (a, all) = (
        w.token("a", &rights, 600),
        w.token("all", &[("read", "all"), ("send", "all")], 600),
    );
    let mut had = Vec::new();
    for by in [None, Some(a)] {
        had.push(w.send(by, keyed(&bob, "he has it", "had")).expect("sent"));
    }
    w.run(5 * MIN);
    // Bob removes Alice: what she writes leaves and does not arrive, and what
    // she writes after a change of the group waits
    w.of("bob", "contacts.revoke", json!({"npub": alice}))
        .expect("removed");
    w.run(2 * MIN);
    let (mut left, mut waits) = (Vec::new(), Vec::new());
    for by in [None, Some(a)] {
        left.push(w.send(by, keyed(&bob, "it left", "left")).expect("sent"));
    }
    w.run(MIN);
    w.rename(&old);
    for by in [None, Some(a)] {
        waits.push(w.send(by, keyed(&bob, "it waits", "waits")).expect("sent"));
    }
    // what the list says of Bob: whom his npub names, the former ones, all
    let ids = |l: &Value| -> BTreeSet<String> {
        let l = l.as_array().expect("list").iter();
        l.map(|g| g.as_str().expect("hex").to_owned()).collect()
    };
    let row = |w: &mut World, by: By| {
        let l = w.call(by, "contacts.list", json!({})).expect("contacts");
        let mut l = rows(&l).iter();
        let r = l.find(|c| c["npub"] == bob.as_str()).expect("Bob");
        (
            r["conversation"].clone(),
            ids(&r["former"]),
            ids(&r["conversations"]),
        )
    };
    let set = |l: &[&String]| -> BTreeSet<String> { l.iter().map(|g| (*g).clone()).collect() };
    for by in [None, Some(all)] {
        let want = (json!(old), set(&[]), set(&[&old, &other]));
        assert_eq!(row(&mut w, by), want);
    }
    let want = (json!(old), set(&[]), set(&[&old]));
    assert_eq!(row(&mut w, Some(a)), want);

    let i = w.owner("invite.create", json!({})).expect("invitation");
    w.of("bob", "invite.accept", json!({"uri": i["uri"]}))
        .expect("request");
    w.run(2 * MIN);
    w.owner("requests.accept", json!({"id": i["id"], "npub": bob}))
        .expect("accepted");
    // at once, and when the new one is there
    let (mut new, mut every) = (Value::Null, set(&[&old, &other]));
    for there in [false, true] {
        if there {
            w.run(10 * MIN);
            let now: BTreeSet<_> = w.conversations("alice", "bob").into_iter().collect();
            new = json!(now.difference(&every).next().expect("another one"));
            every = now;
        }
        for (k, by) in [None, Some(a)].into_iter().enumerate() {
            for to in [&bob, &old] {
                let r = w.send(by, keyed(to, "he has it", "had")).expect("again");
                assert_eq!(
                    [&r["app_event_id"], &r["group"], &r["state"]],
                    [&had[k]["app_event_id"], &json!(old), &json!("delivered")]
                );
                for (say, key, first) in [("it left", "left", &left), ("it waits", "waits", &waits)]
                {
                    let r = w.send(by, keyed(to, say, key)).expect("again");
                    assert_eq!(
                        [&r["app_event_id"], &r["group"], &r["state"]],
                        [&first[k]["app_event_id"], &json!(old), &json!("failed")]
                    );
                    assert_eq!(r["delivery"][0]["reason"], "conversation_closed");
                }
            }
        }
        // nobody writes there any more, and a key is not used up by trying
        let kept = w.kept();
        let r = w.send(None, keyed(&old, "no", "new"));
        assert_eq!(refusal(&r), ("refused", Some("conversation_closed")));
        assert_eq!(w.kept(), kept);
        for by in [None, Some(all)] {
            let want = (new.clone(), set(&[&old]), every.clone());
            assert_eq!(row(&mut w, by), want);
        }
        // not a word of the new one
        let want = (Value::Null, set(&[&old]), set(&[&old]));
        assert_eq!(row(&mut w, Some(a)), want);
    }
    assert_eq!(every.len(), 3);
    let two = w.token("two", &rights, 600);
    let id = new.as_str().expect("hex").to_owned();
    let want = (new.clone(), set(&[]), set(&[&id]));
    assert_eq!(row(&mut w, Some(two)), want);
    let r = w.send(None, keyed(&bob, "anew", "new")).expect("sent");
    assert_eq!((&r["group"], &r["repeated"]), (&new, &json!(false)));
    // both can be taken back: of one nothing is left, one he may have; that
    // it had failed before does not matter any more
    for (k, by) in [None, Some(a)].into_iter().enumerate() {
        for (say, key, first, maybe, gone) in [
            ("it left", "left", &left, json!([bob]), false),
            ("it waits", "waits", &waits, json!([]), true),
        ] {
            let r = w
                .call(by, "messages.withdraw", taking_back(&old, &first[k]))
                .expect("taken back");
            assert_eq!((&r["maybe"], &r["state"]), (&maybe, &json!("withdrawn")));
            assert_eq!(r["gone"], gone);
            let r = w.send(by, keyed(&bob, say, key)).expect("again");
            assert_eq!(r["state"], "withdrawn");
        }
    }
    // the group is one to write to as before, by its id alone
    for by in [None, Some(all)] {
        let in_the_group = |to: &str| keyed(to, "in the group", "g");
        let r = w.send(by, in_the_group(&other)).expect("sent");
        assert_eq!(r["group"], other.as_str());
        assert_eq!(refusal(&w.send(by, in_the_group(&bob))).0, CONFLICT);
        let again = w.send(by, in_the_group(&other)).expect("again");
        assert_eq!(again["app_event_id"], r["app_event_id"]);
    }
    w.run(5 * MIN);
    assert_eq!(w.texts("bob", &id), ["anew"]);
    assert_eq!(w.texts("bob", &old), ["he has it"; 2]);
    assert_eq!(w.texts("bob", &other), ["in the group"; 2]);
}

/// ON14: somebody met in a group and never added. Alone with her in one, her
/// npub names it; in two, neither, and a key goes on naming its own.
#[test]
fn on14_met_in_a_group() {
    let mut w = World::new(&["bob", "carol"], 75);
    w.enroll("bob");
    let i = w
        .of("bob", "invite.create", json!({"auto_accept": true}))
        .expect("invitation");
    w.of("carol", "invite.accept", json!({"uri": i["uri"]}))
        .expect("request");
    for who in ["alice", "carol"] {
        w.of(who, "offers.policy", json!({"policy": "auto"}))
            .expect("they may write to each other");
    }
    w.run(2 * MIN);
    let (carol, all) = (w.npub("carol"), w.token("all", &[("send", "all")], 600));
    // a group of Bob's in which he leaves the two others behind
    let alone = |w: &mut World| {
        let [a, b, c] = ["alice", "bob", "carol"].map(|who| w.net.npub(who));
        let from = w.net.nodes[0].events.len();
        w.net
            .call("bob", |n, now| n.create_group("some", &[a, c], &[a], now))
            .expect("group");
        w.run(5 * MIN);
        let joined = w.net.nodes[0].events[from..].iter().find_map(|e| match e {
            NodeEvent::Joined { group, .. } => Some(group.clone()),
            _ => None,
        });
        let g = joined.expect("joined");
        w.net
            .call("alice", |n, now| n.remove(&g, &[b], now))
            .expect("removed");
        w.run(5 * MIN);
        hex::encode(g)
    };
    let named = |w: &mut World| {
        let r = w.net.call("alice", |n, _| Ok(for_owner(n, &carol)));
        r.expect("node").map(|(g, _)| json!(hex::encode(g)))
    };

    let r = named(&mut w);
    assert_eq!(refusal(&r).0, "no_conversation");
    let one = alone(&mut w);
    assert_eq!(named(&mut w).expect("the only one"), one.as_str());
    let mut first = Vec::new();
    for by in [None, Some(all)] {
        let r = w.send(by, keyed(&carol, "hello", "k")).expect("sent");
        assert_eq!(r["group"], one.as_str());
        first.push(r["app_event_id"].clone());
    }
    let two = alone(&mut w);
    let r = named(&mut w);
    assert_eq!(refusal(&r).0, "ambiguous_conversation");
    for (by, first) in [None, Some(all)].into_iter().zip(&first) {
        let r = w.send(by, text(&carol, "to which?"));
        assert_eq!(refusal(&r).0, "ambiguous_conversation");
        let say = &r.as_ref().expect_err("refused").message;
        assert!(say.contains(&one) && say.contains(&two), "{say}");
        let r = w.send(by, keyed(&carol, "hello", "k")).expect("again");
        assert_eq!((&r["app_event_id"], &r["repeated"]), (first, &json!(true)));
        w.send(by, text(&two, "by its id")).expect("sent");
    }
    w.run(2 * MIN);
    assert_eq!(w.texts("carol", &one), ["hello"; 2]);
    assert_eq!(w.texts("carol", &two), ["by its id"; 2]);
}

/// Where a message stands, in one word.
#[test]
fn on1_one_word() {
    use DeliveryState::{Delivered, Failed, Queued, Read, Received, Sent};
    let d = |states: &[DeliveryState]| -> Vec<Delivery> {
        states
            .iter()
            .map(|s| Delivery {
                npub: [1; 32],
                state: *s,
                reason: (*s == Failed).then(|| "left".to_owned()),
                at: 0,
            })
            .collect()
    };
    for (states, word) in [
        (&[Delivered][..], "delivered"),
        (&[Delivered, Delivered], "delivered"),
        (&[Delivered, Received], "received"),
        (&[Received, Sent], "sent"),
        (&[Sent, Queued, Delivered], "queued"),
        (&[Failed, Delivered], "failed"),
        (&[Failed, Sent, Delivered], "sent"),
        (&[Read, Read], "read"),
        (&[Read, Delivered], "delivered"),
        (&[Read, Failed], "failed"),
    ] {
        assert_eq!(standing(&d(states), false), word, "{states:?}");
    }
    assert_eq!(standing(&[], true), "queued");
    assert_eq!(standing(&[], false), "sent");
    let mut back = d(&[Delivered, Failed, Sent]);
    back[1].reason = Some("cancelled".into());
    assert_eq!(standing(&back, false), "withdrawn");
}

// ---- again, and how much (ADR-015 §12) -----------------------------------------------

const DAY: u64 = 24 * HOUR;

/// SF12: a text that failed goes out again, the same one, to whom it failed
/// at: whoever has it sees it once. An agent sends again what it wrote itself,
/// that counts as a text, and it waits for no yes: the yes was to this very
/// text. What was taken back stays so.
#[test]
fn sf12_sent_again() {
    let mut w = World::with_contacts(&["bob", "carol"], 921);
    let (bob, carol) = (w.npub("bob"), w.npub("carol"));
    let gc = w.with("carol");
    let three = w.group(&["bob", "carol"]);
    let a = w.token("a", &[("send", &three)], 3);
    let asks = w.token("asks", &[("?send", &three)], 3);
    let again = |w: &mut World, by: By, conv: &str, sent: &Value| {
        w.call(by, "messages.send_again", taking_back(conv, sent))
    };
    let why = |r: &Answer| -> String {
        let (code, more) = refusal(r);
        more.unwrap_or(code).to_owned()
    };

    // Carol has them, and Bob is away for longer than they wait for him
    w.away("bob");
    let owners = w.send(None, text(&three, "the owner's")).expect("sent");
    let its = w.send(Some(a), text(&three, "a's")).expect("sent");
    let asked = w.send(Some(asks), text(&three, "asked for")).expect("kept");
    let yes = json!({"id": asked["approval"], "approve": true});
    let asked = w.owner("approvals.resolve", yes).expect("yes");
    let taken = w.send(None, text(&three, "taken back")).expect("sent");
    w.run(MIN);
    let v = w.owner("messages.withdraw", taking_back(&three, &taken));
    let v = v.expect("taken back");
    assert_eq!(
        (&v["state"], &v["has"]),
        (&json!("withdrawn"), &json!([carol]))
    );
    for (by, sent) in [(None, &owners), (Some(a), &its), (Some(asks), &asked)] {
        let r = again(&mut w, by, &three, sent);
        assert_eq!(why(&r), "nothing_failed", "it is on its way");
    }
    let since = w.last_event();
    w.run(15 * DAY);
    let heard = w.events_after(since);
    let failed = heard.iter().filter(|e| e["state"] == "failed");
    let failed: BTreeSet<&str> = failed.map(|e| e["reason"].as_str().expect("why")).collect();
    assert_eq!(failed, BTreeSet::from(["expired"]));

    // neither the owner's nor another agent's, nor by another conversation
    for sent in [&owners, &asked, &taken] {
        assert_eq!(why(&again(&mut w, Some(a), &three, sent)), "not_found");
    }
    let r = again(&mut w, Some(a), &gc, &its);
    assert_eq!(refusal(&r), (DENIED, Some("send")));
    assert_eq!(why(&again(&mut w, None, &gc, &its)), "not_found");
    let r = again(&mut w, None, &three, &taken);
    assert_eq!(why(&r), "message_withdrawn");

    *w.d.agents.ahead.lock().expect("clock") += Duration::from_secs(60);
    for (by, sent) in [(None, &owners), (Some(a), &its), (Some(asks), &asked)] {
        let v = again(&mut w, by, &three, sent).expect("again");
        let state = v["state"].as_str().expect("state");
        assert!(["queued", "sent"].contains(&state), "{v}");
        assert_eq!(v["repeated"], false);
        assert_eq!(v["app_event_id"], sent["app_event_id"]);
        assert_eq!(why(&again(&mut w, by, &three, sent)), "nothing_failed");
    }
    // each of an agent's calls for it was a text: it has one left
    w.send(Some(a), text(&three, "its third")).expect("sent");
    let r = again(&mut w, Some(a), &three, &its);
    assert_eq!(refusal(&r).0, "rate_limited");
    w.back("bob");
    w.run(HOUR);
    for who in ["bob", "carol"] {
        let mut got = w.texts(who, &three);
        got.sort();
        let mut want = vec!["a's", "asked for", "its third", "the owner's"];
        if who == "carol" {
            want.insert(3, "taken back");
        }
        assert_eq!(got, want, "{who}");
    }
    assert_eq!(why(&again(&mut w, None, &three, &owners)), "nothing_failed");
    let gb = w.with("bob");
    assert_eq!(
        why(&again(&mut w, None, &bob, &owners)),
        "not_found",
        "{gb}"
    );
}

/// SF13: an agent writes four of the longest texts at once, and then as many
/// bytes as its texts a minute give. It is told when there is room again.
#[test]
fn sf13_bytes_of_texts() {
    let mut w = World::with_contacts(&["bob"], 922);
    let bob = w.npub("bob");
    let a = w.token("a", &[("send", &bob)], 20);
    let b = w.token("b", &[("send", &bob)], 20);
    let long = |k: usize| json!({"to": bob, "text": format!("{k}{}", "x".repeat(259_999))});
    for k in 0..4 {
        w.agent(&a, "send_message", long(k)).expect("one of four");
    }
    // 4 · 260 000 of 1 048 576 are gone; 20 · 2 KiB come back in a minute
    let wait = |r: Answer| {
        let e = r.expect_err("no room");
        assert_eq!(e.app_code(), Some("rate_limited"));
        assert!(e.message.contains("text"), "{e:?}");
        e.data.expect("data").retry_after_s.expect("when")
    };
    let after = wait(w.agent(&a, "send_message", long(5)));
    assert!((365..=369).contains(&after), "{after} s");
    // short ones go, and those of others too
    w.agent(&a, "send_message", text(&bob, "short"))
        .expect("room");
    w.agent(&b, "send_message", long(6)).expect("another agent");
    let ahead = |w: &World, s: u64| {
        *w.d.agents.ahead.lock().expect("clock") += Duration::from_secs(s);
    };
    ahead(&w, after - 10);
    let left = wait(w.agent(&a, "send_message", long(7)));
    assert!((5..=15).contains(&left), "{left} s");
    ahead(&w, left);
    let sent = w.agent(&a, "send_message", long(8)).expect("room again");
    // the same call again sends nothing, and one too many does not use up
    let gb = w.with("bob");
    for _ in 0..3 {
        wait(w.agent(&a, "send_message", long(9)));
    }
    let r = w.agent(&a, "messages.send_again", taking_back(&gb, &sent));
    assert_eq!(refusal(&r).0, "rate_limited", "it is as long");
    ahead(&w, 384);
    w.agent(&a, "send_message", long(9)).expect("room again");
}

// ---- a text that answers a message ------------------------------------------------

fn answering(to: &str, text: &str, id: &Value) -> Value {
    json!({"to": to, "text": text, "reply_to": id})
}

impl World {
    /// The message `id` as `who` is shown it, by itself and in the list.
    #[track_caller]
    fn shown(&mut self, who: &str, conv: &str, id: &Value) -> Value {
        let p = json!({"conv": conv, "app_event_id": id});
        let m = self.of(who, "messages.get", p).expect("message")["message"].clone();
        let all = self.messages(who, conv);
        assert!(all.contains(&m), "{who}: another one in the list");
        m
    }
}

/// RP6: whoever is in the conversation sees which message a text answers.
#[test]
fn rp6_sent_and_shown() {
    let mut w = World::with_contacts(&["bob", "carol"], 81);
    let (alice, bob) = (w.npub("alice"), w.npub("bob"));
    let two = w.with("bob");
    let three = w.group(&["bob", "carol"]);
    // it may read nothing: the id is all that it takes
    let writes = Some(w.token("writes", &[("send", "all")], 600));
    for (conv, to_alice, to_bob, there) in [
        (&two, &alice, &bob, &["alice", "bob"][..]),
        (&three, &three, &three, &["alice", "bob", "carol"][..]),
    ] {
        let asked = w.of("bob", "send_message", text(to_alice, "at six?"));
        let asked = asked.expect("sent")["app_event_id"].clone();
        w.run(2 * MIN);
        let plain = w.send(None, text(to_bob, "hello")).expect("sent");
        let mut all = vec![(plain["app_event_id"].clone(), Value::Null)];
        // to Bob's, to one's own, and to an answer; the id in capitals too
        for (k, by) in [None, writes, None].into_iter().enumerate() {
            let to = [&asked, &all[0].0, &all[k].0][k].clone();
            let said = to.as_str().expect("id");
            let said = if k == 1 {
                said.to_uppercase()
            } else {
                said.to_owned()
            };
            let p = answering(to_bob, "yes", &json!(said));
            let sent = w.send(by, p).expect("sent");
            assert_eq!(fields(&sent), fields(&plain));
            all.push((sent["app_event_id"].clone(), to));
        }
        w.run(2 * MIN);
        let last = all[3].0.clone();
        let his = w.of("bob", "send_message", answering(to_alice, "good", &last));
        all.push((his.expect("sent")["app_event_id"].clone(), last));
        w.run(2 * MIN);
        for who in there {
            for (id, to) in &all {
                let m = w.shown(who, conv, id);
                assert_eq!(m["reply_to"], *to, "{who}: {m:#}");
                assert_eq!(m.get("reply_to").is_some(), !to.is_null(), "{who}");
                assert!(["yes", "good", "hello"].contains(&m["text"].as_str().expect("text")));
            }
        }
        // as ADR-003 has it, beside the random tag
        for (tags, (_, to)) in w
            .salts(conv)
            .iter()
            .rev()
            .skip(1)
            .zip(all[..4].iter().rev())
        {
            assert_eq!(tags[0][0], SALT_TAG);
            let rest: Vec<[&str; 2]> = tags[1..].iter().map(|t| [&*t[0], &*t[1]]).collect();
            match to.as_str() {
                Some(id) => assert_eq!(rest, [["e", id], ["q", id]]),
                None => assert!(rest.is_empty(), "{rest:?}"),
            }
        }
    }

    // what it cannot answer
    let hers = w.of("carol", "send_message", text(&alice, "with Carol"));
    let hers = hers.expect("sent")["app_event_id"].clone();
    w.run(2 * MIN);
    let g = hex::decode(&two).expect("hex");
    let rows = w.net.n("alice").db().messages(&g).expect("messages");
    let own = rows.iter().find(|r| r.kind != MARMOT_APP_EVENT_KIND_CHAT);
    let own = json!(own.expect("what the nodes write each other").app_event_id);
    w.hold("bob", &two);
    let gone = w.send(None, text(&bob, "never mind")).expect("sent");
    let back = w.owner("messages.withdraw", taking_back(&two, &gone));
    assert_eq!(back.expect("taken back")["gone"], true);
    w.back("bob");
    w.run(2 * MIN);
    let (n, kept) = (w.messages("alice", &two).len(), w.kept());
    let all = w.messages("alice", &two);
    let first = all.iter().find(|m| m["text"].is_string()).expect("a text")["app_event_id"].clone();
    let none = json!("ab".repeat(32));
    for by in [None, writes] {
        for id in [&hers, &own, &gone["app_event_id"], &none] {
            let mut p = answering(&bob, "to what?", id);
            p["idempotency_key"] = json!("k");
            let r = w.send(by, p);
            assert_eq!(refusal(&r), ("refused", Some("no_such_message")), "{id}");
        }
        let id = none.as_str().expect("id");
        for bad in [
            json!(""),
            json!(id[1..]),
            json!(format!("{id}00")),
            json!(id.replace("ab", "xy")),
            json!(bob),
            json!(5),
            json!([id]),
        ] {
            let r = w.send(by, answering(&bob, "to what?", &bad));
            assert_eq!(refusal(&r).0, "invalid_params", "{bad}");
        }
    }
    assert_eq!(w.messages("alice", &two).len(), n, "nothing is written");
    assert_eq!(w.kept(), kept, "and the key is free");
    for by in [None, writes] {
        let mut p = answering(&bob, "to this", &first);
        p["idempotency_key"] = json!("k");
        assert_eq!(w.send(by, p).expect("sent")["repeated"], false);
    }
}

/// RP7: what a text answers belongs to what its key stands for.
#[test]
fn rp7_the_key() {
    let mut w = World::with_contacts(&["bob"], 82);
    let bob = w.npub("bob");
    let agent = Some(w.token("a", &[("send", "all")], 600));
    let [one, other] = ["one", "other"].map(|t| {
        let sent = w.send(None, text(&bob, t)).expect("sent");
        sent["app_event_id"].as_str().expect("id").to_owned()
    });
    let call = |key: &str, to: Option<&str>| {
        let mut p = keyed(&bob, "yes", key);
        if let Some(id) = to {
            p["reply_to"] = json!(id);
        }
        p
    };
    for by in [None, agent] {
        let answer = w.send(by, call("a", Some(&one))).expect("sent");
        let plain = w.send(by, call("p", None)).expect("sent");
        for round in 0..2 {
            for id in [&one, &one.to_uppercase()] {
                let again = w.send(by, call("a", Some(id))).expect("again");
                assert_eq!(again["app_event_id"], answer["app_event_id"], "{round}");
                assert_eq!(again["repeated"], true);
            }
            let mut p = call("p", None);
            p["reply_to"] = Value::Null;
            let again = w.send(by, p).expect("again");
            assert_eq!(again["app_event_id"], plain["app_event_id"]);
            for (key, to) in [
                ("a", Some(&other[..])),
                ("a", None),
                ("p", Some(&one)),
                ("p", Some(&other)),
            ] {
                let r = w.send(by, call(key, to));
                assert_eq!(refusal(&r).0, CONFLICT, "{key} {to:?}");
            }
            w.dies();
        }
    }
    w.run(2 * MIN);
    // the message it answers is taken back: what was sent is there all the same
    let p = json!({"conv": bob, "app_event_id": one});
    w.owner("messages.withdraw", p).expect("taken back");
    let again = w.send(None, call("a", Some(&one))).expect("again");
    assert_eq!(again["repeated"], true);
}

//! Rows OW1 … OW8 and OW12 … OW16 of docs/plans/p6-test-matrix.md: the scope
//! *own*, in the world of `world.rs`.
//!
//! Of two enrollments that cross the npubs decide which goes on (patch D4), so
//! whatever can cross is run with Bob, whose npub is smaller than Alice's, and
//! with Carol, whose is not.

use inim_node::sim::Partition;
use serde_json::json;

use super::*;
use crate::events;
use crate::world::*;

const HOUR: u64 = 60 * MIN;

/// What an agent has that works alone.
const ALONE: &[(&str, &str)] = &[
    ("read", "own"),
    ("send", "own"),
    ("invite.create", ""),
    ("invite.accept", ""),
    ("search", ""),
    ("admin", ""),
];

impl World {
    /// The owner lets agents make invitations that accept whoever uses them,
    /// or not.
    fn auto_accept(&self, on: bool) {
        let c = self.d.core.lock().expect("core");
        let conn = c.for_agents().expect("db");
        inim_core::agents::set_auto_accept(conn, 1, on).expect("policy");
        self.d.agents.load(&c).expect("load");
    }

    /// `who` uses the invitation or link of `i`.
    fn uses(&mut self, who: &str, i: &Value) {
        self.of(who, "invite.accept", json!({"uri": i["uri"]}))
            .expect("used");
    }

    /// The request of `whom` at `who`, once it is there.
    fn asks(&mut self, who: &str, whom: &str) -> Value {
        let npub = self.npub(whom);
        for _ in 0..40 {
            let l = self.of(who, "requests.list", json!({})).expect("requests");
            let mut r = l.as_array().expect("list").iter();
            if let Some(r) = r.find(|r| r["npub"] == npub.as_str()) {
                return r.clone();
            }
            self.run(5 * MIN);
        }
        panic!("{who} has no request of {whom}");
    }

    /// `who` says yes to the request of `whom`, once it is there.
    fn lets_in(&mut self, who: &str, whom: &str) {
        let r = self.asks(who, whom);
        let p = json!({"id": r["id"], "npub": r["npub"]});
        self.of(who, "requests.accept", p).expect("accepted");
    }

    /// `who` removes Alice at their own node, and Alice hears nothing of it.
    fn loses_alice(&mut self, who: &str) {
        let alice = self.npub("alice");
        self.of(who, "contacts.revoke", json!({"npub": alice}))
            .expect("removed");
        self.run(5 * MIN);
    }

    /// An invitation or a link of `who`; nobody is let in without a yes.
    fn way(&mut self, who: &str, method: &str) -> Value {
        self.of(who, method, json!({})).expect("a way to them")
    }

    /// The agent looks for `whom`.
    fn seeks(&mut self, a: &AgentId, whom: &str) -> Value {
        let p = json!({"npub": self.npub(whom)});
        self.agent(a, "search.start", p).expect("search")
    }

    /// The enrollment that made `who` a contact of Alice's: its id.
    fn went_on(&mut self, who: &str) -> Value {
        let k = self.net.npub(who);
        let lanes = self.net.n("alice").db().peer_lanes().expect("lanes");
        let lane = lanes.into_iter().find(|p| p.npub == k).expect("contact");
        json!(lane.invite_id.map(hex::encode))
    }

    /// What the agent asked for and was told that it is over, though the
    /// conversation is not its own: the ids, of what happened after `since`.
    fn told(&self, a: &AgentId, who: &str, since: u64) -> Vec<Value> {
        let (a, npub) = (hex::encode(a), self.npub(who));
        let its = |e: &Value| e["agent"] == a.as_str() && e["npub"] == npub.as_str();
        let l = self.events_after(since);
        let l = l.iter().filter(|e| e["type"] == MET && its(e));
        l.map(|e| e["invitation_id"].clone()).collect()
    }

    /// Alice's inimd and her node end in the middle of whatever they do, and
    /// start again.
    fn restarts(&mut self) {
        self.net.crash(0);
        self.d.agents.clear();
        let c = self.d.core.lock().expect("core");
        self.d.agents.load(&c).expect("load");
        drop(c);
        self.between_steps();
        self.net.start(0).expect("start");
        self.between_steps();
    }

    /// Until Alice has one conversation more with `whom` than `before`.
    #[track_caller]
    fn meet_again(&mut self, whom: &str, before: usize) {
        for _ in 0..40 {
            if self.conversations("alice", whom).len() > before {
                self.run(2 * MIN);
                return;
            }
            self.run(5 * MIN);
        }
        panic!("alice and {whom} did not meet again");
    }

    /// Until `who` and `whom` have a conversation.
    #[track_caller]
    fn meet(&mut self, who: &str, whom: &str) {
        for _ in 0..40 {
            if !self.conversations(who, whom).is_empty()
                && !self.conversations(whom, who).is_empty()
            {
                self.run(2 * MIN);
                return;
            }
            self.run(5 * MIN);
        }
        panic!("{who} and {whom} did not meet");
    }

    /// Whether the agent writes to `whom` and reads the conversation, by npub
    /// and by group id. Neither or both.
    #[track_caller]
    fn talks(&mut self, a: &AgentId, whom: &str) -> bool {
        let npub = self.npub(whom);
        let l = self.owner("contacts.list", json!({})).expect("contacts");
        let l = l.as_array().expect("list").iter();
        let its = l.clone().find(|c| c["npub"] == npub.as_str());
        let group = its.expect("contact")["conversation"].clone();
        let group = group.as_str().expect("a conversation").to_owned();
        let mut may = Vec::new();
        for conv in [npub, group] {
            let text = format!("to {whom} {}", hex::encode(a));
            let r = self.agent(a, "send_message", json!({"to": conv, "text": text}));
            let l = self.agent(a, "messages.list", json!({"conv": conv}));
            for (r, needs) in [(&r, "send"), (&l, "read")] {
                if r.is_err() {
                    assert_eq!(refusal(r), ("permission_denied", Some(needs)));
                }
                may.push(r.is_ok());
            }
            if let Ok(l) = &l {
                assert!(l["messages"].to_string().contains(&text), "{l}");
            }
        }
        assert!(may.iter().all(|m| *m == may[0]), "{whom}: {may:?}");
        may[0]
    }

    /// The contacts the agent is shown.
    fn contacts_of(&mut self, a: &AgentId) -> Vec<String> {
        let l = self.agent(a, "contacts.list", json!({})).expect("contacts");
        let mut l: Vec<String> = l
            .as_array()
            .expect("list")
            .iter()
            .map(|c| c["npub"].as_str().expect("npub").to_owned())
            .collect();
        l.sort();
        l
    }
}

/// OW1: an agent with rights for its own conversations reads and writes in
/// those it began, whichever way: by its invitation, by its public link, by
/// somebody's invitation, by looking for somebody. Who says yes makes no
/// difference. Not in the owner's, nor in another agent's.
#[test]
fn ow1_what_comes_of_it() {
    let others = ["bob", "carol", "dave", "erin", "frank", "grace", "heidi"];
    let mut w = World::new(&others, 90);
    w.enroll("frank");
    w.auto_accept(true);
    let (a, b) = (w.token("a", ALONE, 600), w.token("b", ALONE, 600));
    assert_eq!(w.contacts_of(&a), Vec::<String>::new());
    let i = w
        .agent(&a, "invite.create", json!({"auto_accept": true}))
        .expect("invitation");
    w.uses("bob", &i);
    let theirs = w
        .of("carol", "invite.create", json!({"auto_accept": true}))
        .expect("invitation");
    w.agent(&a, "invite.accept", json!({"uri": theirs["uri"]}))
        .expect("used");
    let link = w.agent(&a, "link.create", json!({})).expect("link");
    // the owner lets in who came by the agent's link, and by its invitation
    w.uses("dave", &link);
    w.lets_in("alice", "dave");
    let i = w.agent(&a, "invite.create", json!({})).expect("invitation");
    w.uses("grace", &i);
    w.lets_in("alice", "grace");
    // she waits at the agent's own link when it looks for her
    w.uses("heidi", &link);
    w.asks("alice", "heidi");
    let v = w.seeks(&a, "heidi");
    assert_eq!((&v["state"], &v["own"]), (&json!("accepted"), &Value::Null));
    w.of("erin", "box.reading", json!({"reading": "hourly"}))
        .expect("reads");
    let since = w.last_event();
    w.seeks(&a, "erin");
    w.run(HOUR);
    w.lets_in("erin", "alice");
    let its = ["bob", "carol", "dave", "erin", "grace", "heidi"];
    for who in its {
        w.meet("alice", who);
        assert!(w.talks(&a, who), "{who}");
        assert!(!w.talks(&b, who), "{who} is no doing of the other");
    }
    assert!(!w.talks(&a, "frank") && !w.talks(&b, "frank"));
    assert_eq!(w.told(&a, "erin", since), Vec::<Value>::new());
    let mut all = its.map(|who| w.npub(who)).to_vec();
    all.sort();
    assert_eq!(w.contacts_of(&a), all);
    assert_eq!(w.contacts_of(&b), Vec::<String>::new());
}

/// OW2: somebody waits for the owner when the agent asks for them, and is let
/// in at once. They came to talk with the owner, and the conversation is the
/// owner's; the agent is told with the answer.
#[test]
fn ow2_waits_for_the_owner() {
    let mut w = World::new(&["bob", "carol", "dave"], 91);
    let a = w.token("a", ALONE, 600);
    let link = w.way("alice", "link.create");
    w.owner("box.reading", json!({"reading": "hourly"}))
        .expect("reads");

    // at the owner's link (A)
    w.uses("bob", &link);
    // in the box: she looked for Alice's npub (E)
    let alice = w.npub("alice");
    w.of("carol", "search.start", json!({"npub": alice}))
        .expect("search");
    // at the owner's link, as a contact that has lost Alice and whom the owner
    // removed instead of saying yes
    w.enroll("dave");
    w.loses_alice("dave");
    w.uses("dave", &link);
    assert_eq!(w.asks("alice", "dave")["again"], true);
    let dave = w.npub("dave");
    w.owner("contacts.revoke", json!({"npub": dave}))
        .expect("removed");
    assert_eq!(w.asks("alice", "carol")["by_npub"], true);

    for who in ["bob", "dave", "carol"] {
        w.asks("alice", who);
        let v = w.seeks(&a, who);
        assert_eq!(
            (&v["id"], &v["state"], &v["own"]),
            (&Value::Null, &json!("accepted"), &json!(false)),
            "{who}"
        );
    }
    w.run(HOUR);
    for who in ["bob", "dave", "carol"] {
        w.meet("alice", who);
        assert!(!w.talks(&a, who), "{who}");
    }
    assert_eq!(w.contacts_of(&a), Vec::<String>::new());
    let open = w.number("SELECT count(*) FROM agent_asked");
    assert_eq!(open, 0, "nothing is under way any more");
}

/// How the owner's way and the agent's come together for one person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Crossing {
    /// They wait at the owner's invitation; the agent uses theirs (B).
    AtInvitation,
    /// They wait at the owner's link; the agent uses their invitation (C).
    AtLink,
    /// The agent has used their invitation when they come by the owner's
    /// link (D).
    Later,
    /// The agent looks for them, the owner uses their invitation, and they say
    /// yes to the search (L).
    Sought,
}

/// OW13: the agent and the owner have both to do with somebody's coming, and
/// both enrollments are accepted. Which goes on their npubs decide, and the
/// conversation is the owner's with either: what the agent asked for is over,
/// and it is told so.
#[test]
fn ow13_crossing() {
    use Crossing::*;
    for (k, how) in [AtInvitation, AtLink, Later, Sought]
        .into_iter()
        .enumerate()
    {
        let mut w = World::new(&["bob", "carol"], 110 + k as u64);
        let a = w.token("a", ALONE, 600);
        let mut its_went_on = Vec::new();
        for who in ["bob", "carol"] {
            let what = format!("{how:?}, {who}");
            let since = w.last_event();
            let owners = match how {
                AtInvitation => w.way("alice", "invite.create"),
                _ => w.way("alice", "link.create"),
            };
            if matches!(how, AtInvitation | AtLink) {
                w.uses(who, &owners);
                w.asks("alice", who);
            }
            let sought = (how == Sought).then(|| {
                w.of(who, "box.reading", json!({"reading": "hourly"}))
                    .expect("reads");
                let s = w.seeks(&a, who)["id"].clone();
                let r = w.asks(who, "alice");
                assert_eq!((&r["id"], &r["by_npub"]), (&s, &json!(true)), "{what}");
                r
            });
            let theirs = w.way(who, "invite.create");
            let uri = json!({"uri": theirs["uri"]});
            let id = if let Some(r) = sought {
                w.owner("invite.accept", uri).expect("the owner's");
                let p = json!({"id": r["id"], "npub": r["npub"]});
                w.of(who, "requests.accept", p).expect("yes to the search");
                r["id"].clone()
            } else {
                let v = w.agent(&a, "invite.accept", uri).expect("used");
                v["id"].clone()
            };
            if how == Later {
                w.uses(who, &owners);
            }
            w.meet("alice", who);
            assert!(!w.talks(&a, who), "{what}");
            its_went_on.push(w.went_on(who) == id);
            assert_eq!(w.told(&a, who, since), std::slice::from_ref(&id), "{what}");
            let v = if how == Sought {
                let l = w.agent(&a, "search.list", json!({})).expect("searches");
                let l = l.as_array().expect("list").iter();
                let mine = l.clone().find(|s| s["id"] == id);
                assert_eq!(mine.expect("its search")["state"], "found", "{what}");
                mine.expect("its search").clone()
            } else {
                let p = json!({"id": id, "inviter": w.npub(who)});
                let v = w.agent(&a, "enrollment.state", p).expect("state");
                assert_eq!(v["state"], "established", "{what}");
                v
            };
            assert_eq!(v["own"], false, "{what}");
        }
        assert_eq!(its_went_on.iter().filter(|i| **i).count(), 1, "{how:?}");
    }
}

/// OW14: somebody has come by the agent's invitation and waits there; then the
/// owner asks for them, and they are let in without a trace of that. Or a
/// second agent does, or they wait at a second agent's link.
#[test]
fn ow14_somebody_else_asks() {
    let mut w = World::new(&["bob", "carol", "dave", "erin"], 120);
    let (a, b) = (w.token("a", ALONE, 600), w.token("b", ALONE, 600));
    let at = |w: &mut World, who: &str, way: &Value| {
        w.uses(who, way);
        assert_eq!(w.asks("alice", who)["again"], false);
    };
    let its = |w: &mut World| {
        let v = w.agent(&a, "invite.create", json!({}));
        v.expect("invitation")
    };
    let since = w.last_event();
    // F, by a search and by an invitation of theirs
    let to_bob = its(&mut w);
    at(&mut w, "bob", &to_bob);
    let p = json!({"npub": w.npub("bob")});
    let v = w.owner("search.start", p).expect("search");
    assert_eq!((&v["id"], &v["own"]), (&Value::Null, &Value::Null));
    let to_carol = its(&mut w);
    at(&mut w, "carol", &to_carol);
    let theirs = w.way("carol", "invite.create");
    w.owner("invite.accept", json!({"uri": theirs["uri"]}))
        .expect("used");
    // the same by the second agent
    let to_dave = its(&mut w);
    at(&mut w, "dave", &to_dave);
    assert_eq!(w.seeks(&b, "dave")["own"], false);
    // J
    let link = w.agent(&b, "link.create", json!({})).expect("link");
    at(&mut w, "erin", &link);
    assert_eq!(w.seeks(&a, "erin")["own"], false);
    for (who, way, of) in [
        ("bob", &to_bob, &a),
        ("carol", &to_carol, &a),
        ("dave", &to_dave, &a),
        ("erin", &link, &b),
    ] {
        w.meet("alice", who);
        assert!(!w.talks(&a, who) && !w.talks(&b, who), "{who}");
        assert_eq!(w.told(of, who, since), [way["id"].clone()], "{who}");
        let other = if *of == a { &b } else { &a };
        assert_eq!(w.told(other, who, since), Vec::<Value>::new(), "{who}");
    }
}

/// OW15: the agent looks for somebody who looks for Alice's npub meanwhile.
/// That npub is the owner's: once their request is out of the box, the
/// conversation is the owner's, whichever of the two goes on. Both have read
/// their boxes here before either can reach the other.
#[test]
fn ow15_both_look() {
    let mut w = World::new(&["bob", "carol"], 121);
    let a = w.token("a", ALONE, 600);
    let alice = w.npub("alice");
    let mut its_went_on = Vec::new();
    for who in ["bob", "carol"] {
        let since = w.last_event();
        let id = w.seeks(&a, who)["id"].clone();
        w.of(who, "search.start", json!({"npub": alice}))
            .expect("search");
        w.run(5 * MIN);
        w.net.partitions.push(Partition {
            from_ms: w.net.now,
            until_ms: w.net.now + 6 * MIN,
            side: [0].into(),
        });
        for reads in ["alice", who] {
            for (method, p) in [
                ("box.reading", json!({"reading": "hourly"})),
                ("box.screen", json!({"shown": true})),
            ] {
                w.of(reads, method, p).expect("reads now");
            }
        }
        w.run(6 * MIN);
        w.owner("box.reading", json!({"reading": "off"}))
            .expect("reads no more");
        let there = "SELECT count(*) FROM box_request WHERE state = 'used'";
        assert_eq!(w.number(there), its_went_on.len() as i64 + 1, "{who}");
        assert_eq!(w.conversations("alice", who), Vec::<String>::new());
        w.meet("alice", who);
        assert!(!w.talks(&a, who), "{who}");
        assert_eq!(w.told(&a, who, since), std::slice::from_ref(&id), "{who}");
        its_went_on.push(w.went_on(who) == id);
    }
    println!("OW15: the agent's search went on: {its_went_on:?}");
}

/// OW16: Alice's inimd ends between the agent's asking and the conversation,
/// several times: whose it is is what it would have been without that.
#[test]
fn ow16_restarts() {
    let mut w = World::new(&["bob", "carol", "dave"], 122);
    let a = w.token("a", ALONE, 600);
    let link = w.way("alice", "link.create");
    // Bob waits at the owner's link; Carol answers the agent's search; Dave
    // waits at the owner's link when the agent uses his invitation
    for who in ["bob", "dave"] {
        w.uses(who, &link);
        w.asks("alice", who);
    }
    w.of("carol", "box.reading", json!({"reading": "hourly"}))
        .expect("reads");
    w.restarts();
    assert_eq!(w.seeks(&a, "bob")["own"], false);
    w.restarts();
    let theirs = w.way("dave", "invite.create");
    w.agent(&a, "invite.accept", json!({"uri": theirs["uri"]}))
        .expect("used");
    w.restarts();
    w.seeks(&a, "carol");
    for _ in 0..6 {
        w.restarts();
        w.run(10 * MIN);
    }
    w.lets_in("carol", "alice");
    for _ in 0..12 {
        w.restarts();
        w.run(5_000);
    }
    for (who, its) in [("bob", false), ("carol", true), ("dave", false)] {
        w.meet("alice", who);
        assert_eq!(w.talks(&a, who), its, "{who}");
    }
}

/// OW3: a contact that is added again gets a new conversation, and whose it
/// is depends on who added it now. The one before stays whose it was.
#[test]
fn ow3_added_again() {
    let mut w = World::new(&["bob", "carol"], 92);
    let a = w.token("a", ALONE, 600);
    w.auto_accept(true);
    // Bob comes of the agent, then of the owner; Carol the other way round
    for (who, first) in [("bob", true), ("carol", false)] {
        let npub = w.npub(who);
        let mut groups = Vec::new();
        for its in [first, !first] {
            if !groups.is_empty() {
                w.owner("contacts.revoke", json!({"npub": npub}))
                    .expect("removed");
                let alice = w.npub("alice");
                w.of(who, "contacts.revoke", json!({"npub": alice}))
                    .expect("removed");
                w.run(5 * MIN);
            }
            let p = json!({"auto_accept": true});
            let i = if its {
                w.agent(&a, "invite.create", p)
            } else {
                w.owner("invite.create", p)
            };
            w.uses(who, &i.expect("invitation"));
            w.run(10 * MIN);
            assert_eq!(w.talks(&a, who), its, "{who}");
            let mut all = w.conversations("alice", who);
            all.retain(|g| !groups.contains(g));
            assert_eq!(all.len(), 1, "{who}: a new one");
            groups.extend(all);
        }
        for (g, its) in groups.iter().zip([first, !first]) {
            let r = w.agent(&a, "messages.list", json!({"conv": g}));
            assert_eq!(r.is_ok(), its, "{who}");
        }
        // nothing is written into the one before, whosever it was
        let r = w.agent(&a, "send_message", json!({"to": groups[0], "text": "late"}));
        assert_eq!(refusal(&r), ("permission_denied", Some("send")));
    }
}

/// OW12: a contact has lost Alice and asks, by the agent's link, to be added
/// again. The yes closes the conversation there is and takes whoever asks for
/// that person: it is the owner's, whatever way the agent says it. With it the
/// owner's contact stays the owner's, and the agent's the agent's.
#[test]
fn ow12_asks_again() {
    let mut w = World::new(&["bob", "carol", "dave"], 101);
    w.enroll("bob");
    let rights = [ALONE, &[("approvals.resolve", "")]].concat();
    let a = w.token("a", &rights, 600);
    let link = w.agent(&a, "link.create", json!({})).expect("link");
    // a stranger it lets in itself
    w.uses("carol", &link);
    let r = w.asks("alice", "carol");
    assert_eq!(r["again"], false);
    w.agent(
        &a,
        "requests.accept",
        json!({"id": r["id"], "npub": r["npub"]}),
    )
    .expect("yes");
    w.meet("alice", "carol");
    for (who, its) in [("bob", false), ("carol", true)] {
        assert_eq!(w.talks(&a, who), its, "{who}");
        w.loses_alice(who);
        w.uses(who, &link);
        let r = w.asks("alice", who);
        assert_eq!(r["again"], true, "{who}");
        let p = json!({"id": r["id"], "npub": r["npub"]});
        let s = |r: &Value, k: &str| r[k].as_str().expect("text").to_owned();
        let id = format!("request:{}:{}", s(&r, "id"), s(&r, "npub"));
        let yes = json!({"id": id, "approve": true});
        for (method, p) in [("requests.accept", &p), ("approvals.resolve", &yes)] {
            let r = w.agent(&a, method, p.clone());
            assert_eq!(
                refusal(&r),
                ("permission_denied", Some("owner")),
                "{method}"
            );
        }
        // its no is one, but it does not remove the contact with it
        let block = json!({"id": r["id"], "npub": r["npub"], "block": true});
        let r = w.agent(&a, "requests.reject", block);
        let needs = Some("contacts.manage");
        assert_eq!(refusal(&r), ("permission_denied", needs));
        assert_eq!(w.asks("alice", who)["again"], true, "nothing has happened");
        let before = w.conversations("alice", who).len();
        w.owner("requests.accept", p).expect("yes");
        w.meet_again(who, before);
        assert_eq!(w.talks(&a, who), its, "{who}");
    }
    let log = {
        let c = w.d.core.lock().expect("core");
        audit::recent(c.for_agents().expect("db"), 200).expect("log")
    };
    for method in ["requests.accept", "approvals.resolve"] {
        let owners = |d: &Option<String>| d.as_deref().is_some_and(|d| d.contains("\"owner\""));
        let mut rows = log.iter().filter(|r| r.action == method);
        assert!(rows.any(|r| owners(&r.detail)), "{method} is in the log");
    }
    // one that asks again and is told no stays the contact it was
    w.enroll("dave");
    w.loses_alice("dave");
    w.uses("dave", &link);
    let r = w.asks("alice", "dave");
    w.agent(
        &a,
        "requests.reject",
        json!({"id": r["id"], "npub": r["npub"]}),
    )
    .expect("no");
    let l = w.owner("requests.list", json!({})).expect("requests");
    assert_eq!(l, json!([]));
    assert!(!w.talks(&a, "dave"));
}

/// OW12: whoever the owner removes is the owner's contact no more: brought
/// again by the agent they are its own. If the agent removes them itself, they
/// are not: else `contacts.manage` would give it the owner's contacts.
#[test]
fn ow12_who_removed_them() {
    let mut w = World::new(&["bob", "carol", "dave", "erin"], 102);
    w.auto_accept(true);
    let rights = [ALONE, &[("contacts.manage", "")]].concat();
    let a = w.token("a", &rights, 600);
    for (who, removed_by, its) in [
        ("bob", "contacts.revoke", true),
        ("carol", "blocklist.add", true),
        ("dave", "contacts.revoke", false),
        ("erin", "blocklist.add", false),
    ] {
        w.enroll(who);
        assert!(!w.talks(&a, who), "{who}");
        let p = json!({"npub": w.npub(who)});
        let r = match its {
            true => w.owner(removed_by, p.clone()),
            false => w.agent(&a, removed_by, p.clone()),
        };
        r.expect("removed");
        w.owner("blocklist.remove", p).expect("not blocked");
        w.loses_alice(who);
        let i = w
            .agent(&a, "invite.create", json!({"auto_accept": true}))
            .expect("invitation");
        w.uses(who, &i);
        w.run(10 * MIN);
        assert_eq!(w.talks(&a, who), its, "{who}");
    }
}

/// OW3: somebody the owner has removed is found anew by the agent: its own,
/// though it had asked for them before when they waited for the owner (I).
#[test]
fn ow3_found_anew() {
    let mut w = World::new(&["bob"], 123);
    let a = w.token("a", ALONE, 600);
    let link = w.way("alice", "link.create");
    w.uses("bob", &link);
    w.asks("alice", "bob");
    w.seeks(&a, "bob");
    w.meet("alice", "bob");
    assert!(!w.talks(&a, "bob"));
    let bob = w.npub("bob");
    w.owner("contacts.revoke", json!({"npub": bob}))
        .expect("removed");
    w.loses_alice("bob");
    w.of("bob", "box.reading", json!({"reading": "hourly"}))
        .expect("reads");
    let s = w.seeks(&a, "bob");
    assert!(s["id"].is_string(), "he waits no more: {s}");
    w.run(HOUR);
    w.lets_in("bob", "alice");
    w.run(10 * MIN);
    assert!(w.talks(&a, "bob"));
    let l = w.agent(&a, "search.list", json!({})).expect("searches");
    let own: Vec<&Value> = l
        .as_array()
        .expect("list")
        .iter()
        .map(|s| &s["own"])
        .collect();
    assert_eq!(own, [&json!(true)]);
    // the conversation there was stays the owner's
    let all = w.conversations("alice", "bob");
    let may = |w: &mut World, g: &String| {
        let r = w.agent(&a, "messages.list", json!({"conv": g}));
        r.is_ok()
    };
    let may: Vec<bool> = all.iter().map(|g| may(&mut w, g)).collect();
    assert_eq!(may.iter().filter(|m| **m).count(), 1, "{may:?} of {all:?}");
}

/// What the agent hears after `since`, at once.
async fn hears(w: &World, a: &AgentId, since: u64) -> (Vec<Value>, u64) {
    let p = parse_params(Some(&raw(&json!({"since": since, "limit": 1000})))).expect("params");
    let v = events::wait(&w.d, Some(a), p).await.expect("events");
    let next = v["next"].as_u64().expect("next");
    (v["events"].as_array().expect("list").clone(), next)
}

/// OW4: whose a conversation is is known before anything of it is shown: an
/// agent that reads after every step hears no less than one that reads all at
/// the end, whatever step it is, and also when Alice's node dies in the middle.
#[tokio::test(flavor = "multi_thread")]
async fn ow4_nothing_is_missed() {
    use inim_node::CrashPoint;
    let dies = [
        None,
        Some(CrashPoint::EnrollAfterAcceptPersisted),
        Some(CrashPoint::EnrollAfterGroupCreated),
        Some(CrashPoint::EnrollAfterEstablished),
    ];
    for (k, at) in dies.into_iter().enumerate() {
        let mut w = World::new(&["bob", "carol"], 93 + k as u64);
        w.enroll("carol");
        w.auto_accept(true);
        let a = w.token("a", ALONE, 600);
        let since = w.last_event();
        let i = w
            .agent(&a, "invite.create", json!({"auto_accept": true}))
            .expect("invitation");
        if let Some(p) = at {
            w.net.n("alice").arm_crash(p);
        }
        w.uses("bob", &i);
        let (mut at_once, mut next) = (Vec::new(), since);
        let (alice, mut said, mut died) = (w.npub("alice"), 0, 0);
        for step in 0..600 {
            // it may read before the node's thread has looked
            w.net.run_for(1_000).expect("run");
            if !w.net.is_up(0) {
                w.net.start(0).expect("start");
                died += 1;
            }
            // Bob writes as soon as he can, Carol all the time
            if step % 20 == 0 {
                for who in ["bob", "carol"] {
                    let p = json!({"to": alice, "text": format!("{who} {step}")});
                    said += u32::from(w.of(who, "send_message", p).is_ok() && who == "bob");
                }
            }
            let (e, n) = hears(&w, &a, next).await;
            at_once.extend(e);
            next = n;
        }
        assert_eq!(died, u32::from(at.is_some()), "{at:?}");
        let (all, _) = hears(&w, &a, since).await;
        assert_eq!(at_once, all, "{at:?}");
        let of = |t: &str| all.iter().filter(|e| e["type"] == t).count();
        assert_eq!(of("enrollment.established"), 1, "{at:?}");
        assert!(said > 10, "{said}");
        assert_eq!(
            of("message") as u32,
            said,
            "{at:?}: Bob's and none of Carol's"
        );
    }
}

/// OW5: what the agent hears: of its own conversations what it would of one
/// it was given by its id, and nothing of any other. That a contact has come it
/// hears with `own`; of one that is not its own, though it had asked for them,
/// only that this is over.
#[tokio::test(flavor = "multi_thread")]
async fn ow5_what_it_hears() {
    let mut w = World::new(&["bob", "carol", "dave"], 97);
    w.enroll("carol");
    let a = w.token("a", ALONE, 600);
    let owners = w.way("alice", "link.create");
    let (alice, bob, carol) = (w.npub("alice"), w.npub("bob"), w.npub("carol"));
    let since = w.last_event();
    let link = w.agent(&a, "link.create", json!({})).expect("link");
    w.uses("bob", &link);
    w.lets_in("alice", "bob");
    w.meet("alice", "bob");
    // the agent looks for Dave, and he comes by the owner's link
    let s = w.seeks(&a, "dave");
    w.uses("dave", &owners);
    w.meet("alice", "dave");
    let group = w.conversations("alice", "bob").remove(0);
    for (who, to) in [
        ("bob", &alice),
        ("carol", &alice),
        ("dave", &alice),
        ("alice", &bob),
        ("alice", &carol),
    ] {
        let p = json!({"to": to, "text": format!("from {who}")});
        w.of(who, "send_message", p).expect("sent");
    }
    w.run(5 * MIN);
    // the same rights by the conversation's id
    let given = w.token("given", &[("read", &group), ("send", &group)], 600);
    let (its, _) = hears(&w, &a, since).await;
    let (same, _) = hears(&w, &given, since).await;
    let about = |l: &[Value]| -> Vec<Value> {
        let of = |e: &&Value| !e["group"].is_null();
        l.iter().filter(of).cloned().collect()
    };
    assert_eq!(about(&its), about(&same));
    assert!(about(&its).iter().all(|e| e["group"] == group.as_str()));
    assert!(about(&its).iter().any(|e| e["type"] == "message"));
    let of = |t: &str| its.iter().filter(|e| e["type"] == t).collect::<Vec<_>>();
    let here = of("enrollment.established");
    assert_eq!(here.len(), 1);
    assert_eq!(
        (&here[0]["npub"], &here[0]["invitation_id"], &here[0]["own"]),
        (&json!(bob), &link["id"], &json!(true))
    );
    let over = of(MET);
    let dave = w.npub("dave");
    assert_eq!(over.len(), 1);
    assert_eq!(
        (&over[0]["npub"], &over[0]["invitation_id"]),
        (&json!(dave), &s["id"])
    );
    let about_dave = |e: &&Value| e.to_string().contains(&dave);
    assert_eq!(its.iter().filter(about_dave).count(), 3, "with its search");
    assert!(!serde_json::to_string(&its).expect("json").contains(&carol));
    // a token whose conversation it is not hears nothing of it (`admin`
    // names contacts in what it is told of keys and lanes)
    let b = w.token("b", &ALONE[..5], 600);
    let (others, _) = hears(&w, &b, since).await;
    let others = serde_json::to_string(&others).expect("json");
    assert!(!others.contains(&bob) && !others.contains(&dave));
}

/// OW6: rights for its own conversations that ask: a text into one waits,
/// one into any other is refused, and nobody is asked.
#[test]
fn ow6_asking() {
    let mut w = World::new(&["bob", "carol"], 98);
    w.enroll("carol");
    w.auto_accept(true);
    let rights = [("?send", "own"), ("read", "own"), ("invite.create", "")];
    let a = w.token("a", &rights, 600);
    let i = w
        .agent(&a, "invite.create", json!({"auto_accept": true}))
        .expect("invitation");
    w.uses("bob", &i);
    w.meet("alice", "bob");
    let (bob, carol) = (w.npub("bob"), w.npub("carol"));
    let v = w
        .agent(&a, "send_message", json!({"to": bob, "text": "may I?"}))
        .expect("kept");
    assert_eq!(v["state"], "needs_approval");
    let r = w.agent(&a, "send_message", json!({"to": carol, "text": "may I?"}));
    assert_eq!(refusal(&r), ("permission_denied", Some("send")));
    let v = w
        .owner(
            "approvals.resolve",
            json!({"id": v["approval"], "approve": true}),
        )
        .expect("yes");
    assert_eq!(v["state"], "done");
    w.run(2 * MIN);
    let alice = w.npub("alice");
    assert_eq!(w.texts("bob", &alice), ["may I?"]);
    let open = w.number("SELECT count(*) FROM approvals");
    assert_eq!(open, 1);
}

/// OW7: an agent makes an invitation that accepts whoever uses it only while
/// the owner allows it for the profile; a call that waited meanwhile for its
/// yes is no exception.
#[test]
fn ow7_accepting_by_itself() {
    let mut w = World::new(&["bob"], 99);
    let a = w.token("a", ALONE, 600);
    let asks = w.token("asks", &[("?invite.create", "")], 600);
    let p = json!({"auto_accept": true});
    let no = |r: &Answer| assert_eq!(refusal(r), ("permission_denied", Some("owner")));
    no(&w.agent(&a, "invite.create", p.clone()));
    no(&w.agent(&asks, "invite.create", p.clone()));
    w.auto_accept(true);
    let kept = [0, 1].map(|k| {
        let p = json!({"auto_accept": true, "name": format!("{k}")});
        let v = w.agent(&asks, "invite.create", p).expect("kept");
        assert_eq!(v["state"], "needs_approval");
        v["approval"].clone()
    });
    let yes = |w: &mut World, id: &Value| {
        w.owner("approvals.resolve", json!({"id": id, "approve": true}))
            .expect("yes")
    };
    let v = w
        .owner("approvals.state", json!({"id": kept[0]}))
        .expect("state");
    assert_eq!(v["call"]["auto_accept"], true, "who decides sees it");
    assert_eq!(yes(&mut w, &kept[0])["state"], "done");
    let i = w.agent(&a, "invite.create", p.clone()).expect("invitation");
    w.uses("bob", &i);
    w.meet("alice", "bob");
    assert_eq!(
        w.owner("requests.list", json!({})).expect("list"),
        json!([])
    );
    w.auto_accept(false);
    no(&w.agent(&a, "invite.create", p));
    let v = yes(&mut w, &kept[1]);
    assert_eq!(
        (&v["state"], &v["reason"]),
        (&json!("expired"), &json!("right_ended"))
    );
    // it still invites, and the owner decides
    w.agent(&a, "invite.create", json!({})).expect("invitation");
}

/// OW8: `agents.list` shows what came of each; a right that is revoked ends
/// all of it at once, and one given later finds what there is.
#[test]
fn ow8_given_and_taken() {
    let mut w = World::new(&["bob"], 100);
    let a = w.token("a", &[("invite.create", "")], 600);
    w.auto_accept(true);
    let i = w
        .agent(&a, "invite.create", json!({"auto_accept": true}))
        .expect("invitation");
    w.uses("bob", &i);
    w.meet("alice", "bob");
    assert!(!w.talks(&a, "bob"), "it has no right to");
    let group = w.conversations("alice", "bob").remove(0);
    let list = |w: &World| {
        let mut c = w.d.core.lock().expect("core");
        let all = inim_core::agents::load(c.for_owner().expect("db"), true).expect("agents");
        crate::agents::list_json(&all, &[], w.net.now / 1000, &w.d.agents)
    };
    let own = json!([{"group": group, "npub": w.npub("bob")}]);
    assert_eq!(list(&w)[0]["own"], own);
    let rights = ["read", "send"].map(|c| {
        let c_ = w.d.core.lock().expect("core");
        let new = inim_core::agents::NewRight {
            capability: c.into(),
            scope: inim_core::agents::Scope::Own,
            ask: false,
            npub: None,
            expires_at: None,
        };
        let conn = c_.for_agents().expect("db");
        let r = inim_core::agents::grant(conn, 1, &a, &new).expect("right");
        w.d.agents.load(&c_).expect("load");
        r.id
    });
    assert!(w.talks(&a, "bob"));
    let shown = list(&w)[0]["rights"].clone();
    assert_eq!(
        (&shown[1]["capability"], &shown[1]["conversation"]),
        (&json!("read"), &json!("own"))
    );
    {
        let c = w.d.core.lock().expect("core");
        for r in rights {
            let conn = c.for_agents().expect("db");
            inim_core::agents::revoke_right(conn, 2, &a, r).expect("revoked");
        }
        w.d.agents.load(&c).expect("load");
    }
    assert!(!w.talks(&a, "bob"));
}

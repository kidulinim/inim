//! Rows of docs/plans/p6-test-matrix.md that need conversations: AG5 … AG7,
//! AG9, AG11 … AG15. The nodes are real, the network between them is
//! simulated; an agent's call takes the way it takes in inimd, from the
//! node's thread on.

use std::time::Duration;

use inim_core::agents::NewAgent;
use inim_ipc::WaitEventsParams;
use inim_ipc::agents::GiveCapability;
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_node::NodeEvent;
use inim_node::sim::SimNet;
use tempfile::TempDir;

use super::*;
use crate::agents::{Found, former, list_json, make_rights, named, wait_events};
use crate::node_api::{event_json, npub_str};

type Answer = Result<Value, RpcError>;

const MIN: u64 = 60_000;
const HOUR: u64 = 60 * MIN;

fn raw(p: &Value) -> Box<RawValue> {
    RawValue::from_string(p.to_string()).expect("raw")
}

/// Code and `needs` of a refusal.
fn refusal(r: &Answer) -> (&str, Option<&str>) {
    let e = r.as_ref().expect_err("refused");
    let d = e.data.as_ref().expect("data");
    (&d.code, d.needs.as_deref().or(d.reason.as_deref()))
}

/// The bytes a caller gets.
fn line(r: Answer) -> Vec<u8> {
    inim_ipc::response_line(&json!(1), r)
}

/// Alice's inimd, its node on a simulated network with other people's.
struct World {
    net: SimNet,
    d: Arc<Daemon>,
    _tmp: TempDir,
}

impl World {
    /// Alice and `others`, nobody knows anybody.
    fn new(others: &[&str], seed: u64) -> World {
        let tmp = tempfile::tempdir().expect("tmp");
        let names: Vec<&str> = ["alice"].iter().chain(others).copied().collect();
        let mut net = SimNet::unpaired(&names, seed).expect("net");
        net.run_for(MIN).expect("run");
        World {
            net,
            d: Daemon::for_tests(tmp.path(), None, false),
            _tmp: tmp,
        }
    }

    /// Alice with a conversation with each of `others`.
    fn with_contacts(others: &[&str], seed: u64) -> World {
        let mut w = World::new(others, seed);
        for o in others {
            w.enroll(o);
        }
        w
    }

    fn npub(&self, who: &str) -> String {
        npub_str(&self.net.npub(who))
    }

    fn run(&mut self, ms: u64) {
        self.net.run_for(ms).expect("run");
    }

    /// Somebody's own inimd calls its node.
    fn of(&mut self, who: &str, method: &str, p: Value) -> Answer {
        let job = node_job(method, Some(&raw(&p))).expect("a node method")?;
        self.net.call(who, |n, now| Ok(job(n, now))).expect("node")
    }

    /// Alice, with the owner token.
    fn owner(&mut self, method: &str, p: Value) -> Answer {
        let p = raw(&p);
        let job = node_job(method, Some(&p)).expect("a node method")?;
        let job = Gate::new(&self.d).owners(method, Some(&p), job);
        self.net
            .call("alice", |n, now| Ok(job(n, now)))
            .expect("node")
    }

    /// The agent `id` of Alice.
    fn agent(&mut self, id: &AgentId, method: &str, p: Value) -> Answer {
        let gate = Gate::new(&self.d);
        self.net
            .call("alice", |n, now| {
                Ok(gate.run(n, now, id, method, Some(&raw(&p))))
            })
            .expect("node")
    }

    /// A token for Alice's profile: `(capability, conversation)`.
    fn token(&mut self, name: &str, rights: &[(&str, &str)], sends_per_min: u32) -> AgentId {
        let give: Vec<GiveCapability> = rights
            .iter()
            .map(|(c, conv)| GiveCapability {
                capability: (*c).to_owned(),
                conv: (!conv.is_empty()).then(|| (*conv).to_owned()),
                ttl_s: None,
            })
            .collect();
        let found: Vec<Found> = named(&give)
            .expect("rights")
            .iter()
            .map(|c| {
                self.net
                    .call("alice", |n, _| Ok(for_owner(n, c)))
                    .expect("node")
                    .expect("conversation")
            })
            .collect();
        let now = self.net.now / 1000;
        let new = NewAgent {
            name: name.to_owned(),
            sends_per_min,
            expires_at: u32::MAX.into(),
            rights: make_rights(&give, found, now).expect("rights"),
        };
        let mut c = self.d.core.lock().expect("core");
        let (a, _) =
            inim_core::agents::create(c.for_owner().expect("db"), now, &new).expect("agent");
        self.d.agents.load(&c).expect("load");
        a.id
    }

    /// `who` becomes a contact of Alice's by an invitation she accepts.
    fn enroll(&mut self, who: &str) {
        let i = self
            .of("alice", "invite.create", json!({"auto_accept": true}))
            .expect("invitation");
        self.of(who, "invite.accept", json!({"uri": i["uri"]}))
            .expect("request");
        self.run(2 * MIN);
    }

    /// The 1:1 conversations of `who` with `with`, former ones too.
    fn conversations(&mut self, who: &str, with: &str) -> Vec<String> {
        let with = self.npub(with);
        self.of(who, "contacts.list", json!({}))
            .expect("contacts")
            .as_array()
            .expect("list")
            .iter()
            .filter(|c| c["npub"] == with.as_str())
            .flat_map(|c| c["conversations"].as_array().expect("list").clone())
            .map(|g| g.as_str().expect("hex").to_owned())
            .collect()
    }

    fn texts(&mut self, who: &str, conv: &str) -> Vec<String> {
        let m = self
            .of(who, "messages.list", json!({"conv": conv, "limit": 1000}))
            .expect("messages");
        m["messages"]
            .as_array()
            .expect("list")
            .iter()
            .filter_map(|m| m["text"].as_str().map(str::to_owned))
            .collect()
    }

    /// A group of Alice's with `members`.
    fn group(&mut self, members: &[&str]) -> String {
        let m: Vec<_> = members.iter().map(|w| self.net.npub(w)).collect();
        let from = self.net.nodes[0].events.len();
        self.net
            .call("alice", |n, now| n.create_group("some", &m, &[], now))
            .expect("group");
        self.run(5 * MIN);
        self.net.nodes[0].events[from..]
            .iter()
            .find_map(|e| match e {
                NodeEvent::GroupCreated { group, .. } => Some(hex::encode(group)),
                _ => None,
            })
            .expect("group.created")
    }
}

/// An npub Alice never met.
fn stranger(k: u8) -> String {
    npub_str(&inim_wire::contact::npub_of(&[k; 32]).expect("npub"))
}

fn ids(list: &Value) -> Vec<String> {
    list.as_array()
        .expect("list")
        .iter()
        .map(|r| r["id"].as_str().expect("id").to_owned())
        .collect()
}

const DENIED: &str = "permission_denied";

/// AG5: a right to read is for one conversation; everything outside it is
/// one and the same answer.
#[test]
fn ag5_read_scope() {
    let mut w = World::with_contacts(&["bob", "carol"], 5);
    let three = w.group(&["bob", "carol"]);
    let (alice, bob, carol) = (w.npub("alice"), w.npub("bob"), w.npub("carol"));
    let gb = w.conversations("alice", "bob")[0].clone();
    let gc = w.conversations("alice", "carol")[0].clone();
    for (who, to, text) in [
        ("bob", &alice, "from bob"),
        ("carol", &alice, "from carol"),
        ("alice", &bob, "to bob"),
        ("bob", &three, "to the three"),
    ] {
        w.of(who, "send_message", json!({"to": to, "text": text}))
            .expect("send");
    }
    w.run(2 * MIN);

    let reader = w.token("reader", &[("read", &bob)], 20);
    for conv in [&bob, &gb] {
        let m = w
            .agent(&reader, "messages.list", json!({"conv": conv}))
            .expect("Bob's");
        assert_eq!(m["group"], gb.as_str());
        let mut got: Vec<_> = m["messages"]
            .as_array()
            .expect("list")
            .iter()
            .map(|m| (m["text"].clone(), m["untrusted"].clone()))
            .collect();
        got.sort_by_key(|x| x.0.to_string());
        assert_eq!(
            got,
            [
                (json!("from bob"), json!(true)),
                (json!("to bob"), json!(false))
            ]
        );
    }
    // The profiles both sent are there for the owner. An agent does not get
    // them, whatever it asks for, and they do not use up its `limit`.
    let kinds = |v: &Value| -> BTreeSet<u64> {
        let m = v["messages"].as_array().expect("list");
        m.iter().filter_map(|m| m["kind"].as_u64()).collect()
    };
    let m = w
        .owner("messages.list", json!({"conv": gb}))
        .expect("owner");
    assert_eq!(kinds(&m), [9, INIM_APP_KIND].into());
    let m = w
        .owner("messages.list", json!({"conv": gb, "service": false}))
        .expect("owner");
    assert_eq!(kinds(&m), [9].into());
    for p in [json!({"conv": gb, "service": true}), json!({"conv": gb})] {
        let m = w.agent(&reader, "messages.list", p).expect("Bob's");
        assert_eq!(kinds(&m), [9].into());
    }
    w.net
        .call("bob", |n, now| {
            let g = hex::decode(&gb).expect("hex");
            let e =
                MarmotAppEvent::new(hex::encode(n.npub()), now / 1000, INIM_APP_KIND, vec![], "");
            n.send_app_event(&g, &e, now)
        })
        .expect("one more, the last");
    w.run(2 * MIN);
    let last = |w: &mut World, id: Option<&AgentId>| {
        let p = json!({"conv": gb, "limit": 1});
        let m = match id {
            Some(a) => w.agent(a, "messages.list", p),
            None => w.owner("messages.list", p),
        }
        .expect("the last");
        assert_eq!(m["messages"].as_array().map(Vec::len), Some(1), "{m}");
        m["messages"][0]["kind"].as_u64().expect("kind")
    };
    assert_eq!(
        (last(&mut w, None), last(&mut w, Some(&reader))),
        (INIM_APP_KIND, 9)
    );

    let unknown = "ab".repeat(16);
    let outside = [
        carol.clone(),
        gc.clone(),
        three.clone(),
        stranger(9),
        unknown.clone(),
    ];
    let answers: BTreeSet<Vec<u8>> = outside
        .iter()
        .map(|c| line(w.agent(&reader, "messages.list", json!({"conv": c}))))
        .collect();
    assert_eq!(answers.len(), 1, "one answer for all: {answers:?}");
    let r = w.agent(&reader, "messages.list", json!({"conv": carol}));
    assert_eq!(refusal(&r), (DENIED, Some("read")));
    let l = w
        .agent(&reader, "contacts.list", json!({}))
        .expect("contacts");
    assert_eq!(l.as_array().map(Vec::len), Some(1), "{l}");
    assert_eq!(
        (&l[0]["npub"], &l[0]["conversations"]),
        (&json!(bob), &json!([gb]))
    );
    let r = w.agent(&reader, "send_message", json!({"to": bob, "text": "x"}));
    assert_eq!(refusal(&r), (DENIED, Some("send")));

    // all of them, those that come later as well; what is not there is what
    // it is for the owner
    let auditor = w.token("auditor", &[("read", "all")], 20);
    for conv in [&bob, &carol, &gb, &gc, &three] {
        w.agent(&auditor, "messages.list", json!({"conv": conv}))
            .expect("all");
    }
    for conv in [stranger(9), unknown] {
        let p = json!({"conv": conv});
        let theirs = w.agent(&auditor, "messages.list", p.clone());
        let code = refusal(&theirs).0.to_owned();
        assert!(
            ["no_conversation", "not_found"].contains(&code.as_str()),
            "{code}"
        );
        assert_eq!(line(theirs), line(w.owner("messages.list", p)));
    }
    let l = w
        .agent(&auditor, "contacts.list", json!({}))
        .expect("contacts");
    assert_eq!(line(Ok(l)), line(w.owner("contacts.list", json!({}))));
}

/// AG6: a right to send is for one conversation; a refused text goes nowhere.
#[test]
fn ag6_send_scope() {
    let mut w = World::with_contacts(&["bob", "carol"], 6);
    let three = w.group(&["bob", "carol"]);
    let (bob, carol) = (w.npub("bob"), w.npub("carol"));
    let gb = w.conversations("alice", "bob")[0].clone();
    let gc = w.conversations("alice", "carol")[0].clone();
    let sender = w.token("sender", &[("send", &bob)], 600);
    let fields = |v: &Value| {
        v.as_object()
            .expect("object")
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    };
    let owners = w
        .owner("send_message", json!({"to": bob, "text": "the owner's"}))
        .expect("send");
    for (to, text) in [(&bob, "by npub"), (&gb, "by id")] {
        let r = w
            .agent(&sender, "send_message", json!({"to": to, "text": text}))
            .expect("send");
        assert_eq!(fields(&r), fields(&owners));
        assert_eq!((&r["group"], &r["state"]), (&json!(gb), &json!("queued")));
    }
    w.run(2 * MIN);
    assert_eq!(w.texts("bob", &gb).len(), 3);

    let before: Vec<usize> = [&gb, &gc, &three]
        .iter()
        .map(|g| w.texts("alice", g).len())
        .collect();
    let answers: BTreeSet<Vec<u8>> = [
        carol,
        gc.clone(),
        three.clone(),
        stranger(9),
        "ab".repeat(16),
    ]
    .iter()
    .map(|to| line(w.agent(&sender, "send_message", json!({"to": to, "text": "no"}))))
    .collect();
    assert_eq!(answers.len(), 1, "one answer for all: {answers:?}");
    let r = w.agent(&sender, "send_message", json!({"to": gc, "text": "no"}));
    assert_eq!(refusal(&r), (DENIED, Some("send")));
    w.run(HOUR);
    let after: Vec<usize> = [&gb, &gc, &three]
        .iter()
        .map(|g| w.texts("alice", g).len())
        .collect();
    assert_eq!(before, after);
    for (who, g) in [
        ("bob", &gb),
        ("bob", &three),
        ("carol", &gc),
        ("carol", &three),
    ] {
        assert!(!w.texts(who, g).contains(&"no".to_owned()), "{who} read it");
    }
    let r = w.agent(&sender, "messages.list", json!({"conv": bob}));
    assert_eq!(refusal(&r), (DENIED, Some("read")));
}

/// AG7: a contact that comes back is a new acquaintance. Its rights stay with
/// the conversation they were given for, and nothing is sent there any more.
#[test]
fn ag7_contact_added_again() {
    for both_removed in [true, false] {
        let mut w = World::with_contacts(&["bob"], 7);
        let (alice, bob) = (w.npub("alice"), w.npub("bob"));
        let old = w.conversations("alice", "bob")[0].clone();
        w.owner("send_message", json!({"to": bob, "text": "first life"}))
            .expect("send");
        let one = w.token("one", &[("read", &bob), ("send", &bob)], 600);
        let all = w.token("all", &[("read", "all"), ("send", "all")], 600);
        w.run(HOUR);
        if both_removed {
            w.owner("contacts.revoke", json!({"npub": bob}))
                .expect("removed");
        }
        w.of("bob", "contacts.revoke", json!({"npub": alice}))
            .expect("removed");
        w.run(2 * MIN);
        let i = w.owner("invite.create", json!({})).expect("invitation");
        w.of("bob", "invite.accept", json!({"uri": i["uri"]}))
            .expect("request");
        w.run(2 * MIN);
        let rs = w.owner("requests.list", json!({})).expect("requests");
        assert_eq!(rs[0]["npub"], bob.as_str(), "{rs}");
        w.owner("requests.accept", json!({"id": rs[0]["id"], "npub": bob}))
            .expect("accepted");

        // Bob is a contact again, his new conversation is not there yet
        let contacts = w.owner("contacts.list", json!({})).expect("contacts");
        assert_eq!(contacts[0]["npub"], bob.as_str(), "{contacts}");
        assert_eq!(w.conversations("alice", "bob"), std::slice::from_ref(&old));
        let text = |to: &str| json!({"to": to, "text": "between"});
        let r = w.agent(&all, "send_message", text(&bob));
        assert_eq!(refusal(&r).0, "no_conversation");
        let r = w.owner("send_message", text(&bob));
        assert_eq!(refusal(&r).0, "no_conversation");
        let r = w
            .net
            .call("alice", |n, _| Ok(for_owner(n, &bob)))
            .expect("node");
        assert_eq!(
            r.expect_err("no right by npub").app_code(),
            Some("no_conversation")
        );
        let r = w.agent(&all, "send_message", text(&old));
        assert_eq!(refusal(&r), ("refused", Some("former_conversation")));
        for to in [&bob, &old] {
            let r = w.agent(&one, "send_message", text(to));
            assert_eq!(refusal(&r), (DENIED, Some("send")));
        }

        w.run(10 * MIN);
        let both = w.conversations("alice", "bob");
        assert_eq!(both.len(), 2, "the former and the present one");
        let new = both.into_iter().find(|g| *g != old).expect("another one");
        for to in [&bob, &new, &old] {
            let r = w.agent(&one, "send_message", text(to));
            assert_eq!(refusal(&r), (DENIED, Some("send")), "{to}");
        }
        for conv in [&bob, &new] {
            let r = w.agent(&one, "messages.list", json!({"conv": conv}));
            assert_eq!(refusal(&r), (DENIED, Some("read")), "{conv}");
        }
        let m = w
            .agent(&one, "messages.list", json!({"conv": old}))
            .expect("what was given to read stays");
        assert!(m.to_string().contains("first life"), "{m}");
        let l = w.agent(&one, "contacts.list", json!({})).expect("contacts");
        assert_eq!(
            l[0]["conversations"],
            json!([old]),
            "no word of the new one"
        );

        // `agents.list` says so
        let states = |w: &mut World| -> Vec<Value> {
            let (d, now) = (w.d.clone(), w.net.now / 1000);
            let agents = {
                let mut c = d.core.lock().expect("core");
                inim_core::agents::load(c.for_owner().expect("db"), true).expect("agents")
            };
            let left = w
                .net
                .call("alice", |n, _| Ok(former(n, &agents)))
                .expect("node")
                .expect("former");
            let l = list_json(&agents, &left, now, &d.agents);
            l.as_array()
                .expect("list")
                .iter()
                .flat_map(|a| a["rights"].as_array().expect("rights"))
                .map(|r| r["state"].clone())
                .collect()
        };
        assert_eq!(states(&mut w), ["former", "former", "active", "active"]);

        // given anew, by npub: the present one
        let two = w.token("two", &[("read", &bob), ("send", &bob)], 600);
        for id in [&two, &all] {
            let r = w
                .agent(
                    id,
                    "send_message",
                    json!({"to": bob, "text": "second life"}),
                )
                .expect("the present one");
            assert_eq!(r["group"], new.as_str());
        }
        // for the owner as well, at both ends
        for (who, to) in [("alice", &bob), ("bob", &alice)] {
            let r = w
                .of(
                    who,
                    "send_message",
                    json!({"to": to, "text": format!("from {who}")}),
                )
                .expect("the present one");
            assert_eq!(r["group"], new.as_str(), "{who}");
        }
        w.run(2 * MIN);
        let there = w.texts("bob", &new);
        for t in ["second life", "from alice", "from bob"] {
            assert!(there.contains(&t.to_owned()), "{t}: {there:?}");
        }
        assert!(!w.texts("bob", &old).contains(&"between".to_owned()));
        assert_eq!(states(&mut w)[4..], ["active", "active"]);
    }
}

/// AG7, a larger group that came down to two: an npub names neither, not for
/// a right either; each has its id.
#[test]
fn ag7_two_present_conversations() {
    let mut w = World::with_contacts(&["bob", "carol"], 77);
    let bob = w.npub("bob");
    let first = w.conversations("alice", "bob")[0].clone();
    let one = w.token("one", &[("read", &bob), ("send", &bob)], 600);
    let all = w.token("all", &[("read", "all"), ("send", "all")], 600);
    let other = w.group(&["bob", "carol"]);
    let carol = w.net.npub("carol");
    w.net
        .call("alice", |n, now| {
            n.remove(&hex::decode(&other).expect("hex"), &[carol], now)
        })
        .expect("removed");
    w.run(10 * MIN);
    let both: BTreeSet<String> = w.conversations("alice", "bob").into_iter().collect();
    assert_eq!(both, [first.clone(), other.clone()].into());

    let text = |to: &str| json!({"to": to, "text": "to which?"});
    let r = w.owner("send_message", text(&bob));
    assert_eq!(refusal(&r).0, "ambiguous_conversation");
    let r = w
        .net
        .call("alice", |n, _| Ok(for_owner(n, &bob)))
        .expect("node");
    let e = r.expect_err("no right by npub");
    assert_eq!(e.app_code(), Some("ambiguous_conversation"));
    let r = w.agent(&all, "send_message", text(&bob));
    assert_eq!(refusal(&r).0, "ambiguous_conversation");
    // whoever may see one of them is not told of the other
    let r = w.agent(&one, "send_message", text(&bob));
    assert_eq!(refusal(&r), (DENIED, Some("send")));
    let r = w.agent(&one, "messages.list", json!({"conv": bob}));
    assert_eq!(refusal(&r), (DENIED, Some("read")));
    let r = w.agent(&one, "send_message", text(&other));
    assert_eq!(refusal(&r), (DENIED, Some("send")));
    w.agent(&one, "send_message", text(&first))
        .expect("by its id");
    // neither is a former one
    w.agent(&all, "send_message", text(&other))
        .expect("by its id");
    let two = w.token("two", &[("send", &other)], 600);
    w.agent(&two, "send_message", text(&other))
        .expect("given by its id");
}

// ---- events ----------------------------------------------------------------------

/// ADR-015 §4 once more: what may be seen with which capability.
const ANYONE: &[&str] = &["node.started", "node.stopped", "node.failed"];
const READ: &[&str] = &[
    "message",
    "group.created",
    "group.invited",
    "group.joined",
    "group.forked",
    "group.recovered",
    "group.recovery_parked",
    "group.member_recovered",
    "group.change",
    "group.ended",
    "group.returned",
];
/// They do not say which conversation they belong to.
const READ_ALL: &[&str] = &["message.invalidated", "message.restored"];
const SEND: &[&str] = &["message.delivery", "message.not_delivered"];
const CONTACTS: &[&str] = &[
    "contact.added",
    "enrollment.established",
    "enrollment.failed",
    "revocation.changed",
    "search.changed",
    "profile.updated",
    "welcome.failed",
    "welcome.unusable",
];
const APPROVALS: &[&str] = &[
    "enrollment.request",
    "link.requests",
    "box.requests",
    "offer.request",
    "offer.completed",
    "offer.expired",
];
const ADMIN: &[&str] = &[
    "link.expired",
    "lane.migrated",
    "peer.key_mismatch",
    "credential.rotated",
    "bootstrap.expired",
    "rotation.overdue",
    "card.updated",
    "op.failed",
];
/// With `invite.create`, `invite.accept`, `search`: about what they made.
const OWN_INVITE: &[&str] = &[
    "invitation.expired",
    "enrollment.request",
    "enrollment.established",
    "enrollment.failed",
];
const OWN_REQUEST: &[&str] = &["enrollment.established", "enrollment.failed"];
const OWN_SEARCH: &[&str] = &["search.changed"];
const OWNER_ONLY: &[&str] = &[
    "key_package",
    "welcome.delivered",
    "change.superseded",
    "rejoin.offer_checked",
    "rejoin.offer_changed",
    "rejoin.offered",
    "engine.trouble",
    "something.new",
];

/// Tokens with one capability each, by a name for the test; `of`: whose
/// conversation the scoped ones are for.
fn one_each(w: &mut World, of: &str) -> Vec<(&'static str, AgentId)> {
    let of = w.npub(of);
    let mut out = vec![("none", w.token("none", &[], 20))];
    for (name, capability, conv) in [
        ("read one", "read", of.as_str()),
        ("read all", "read", "all"),
        ("send one", "send", of.as_str()),
        ("send all", "send", "all"),
        ("contacts", "contacts.manage", ""),
        ("invites", "invite.create", ""),
        ("accepts", "invite.accept", ""),
        ("searches", "search", ""),
        ("approves", "approvals.resolve", ""),
        ("admin", "admin", ""),
    ] {
        out.push((name, w.token(name, &[(capability, conv)], 20)));
    }
    out
}

/// Whether the holder of `one_each`'s token `who` may see `e`; `own`: that
/// token made what the event is about.
fn may_see(who: &str, e: &Value, group: &str, own: bool) -> bool {
    let t = e["type"].as_str().expect("type");
    if e["kind"] == INIM_APP_KIND || (t == "group.change" && e["group"].is_null()) {
        // between the nodes; a group that is not there yet
        return false;
    }
    let of_one = e["group"] == group;
    ANYONE.contains(&t)
        || match who {
            "none" => false,
            "read one" => READ.contains(&t) && of_one,
            "read all" => READ.contains(&t) || READ_ALL.contains(&t),
            "send one" => SEND.contains(&t) && of_one,
            "send all" => SEND.contains(&t),
            "contacts" => CONTACTS.contains(&t),
            "invites" => OWN_INVITE.contains(&t) && own,
            "accepts" => OWN_REQUEST.contains(&t) && own,
            "searches" => OWN_SEARCH.contains(&t) && own,
            "approves" => APPROVALS.contains(&t),
            "admin" => ADMIN.contains(&t),
            other => panic!("{other}"),
        }
}

/// AG9, every type there is, also those that do not happen below.
#[test]
fn ag9_every_type_of_event() {
    let mut w = World::with_contacts(&["bob"], 9);
    let group = w.conversations("alice", "bob")[0].clone();
    let (inviter, id) = (stranger(3), "0a".repeat(16));
    let agents = one_each(&mut w, "bob");
    let by = |who: &str| agents.iter().find(|a| a.0 == who).expect("agent").1;
    let now = w.net.now / 1000;
    {
        let c = w.d.core.lock().expect("core");
        let id = hex::decode(&id).expect("hex");
        let key = [id.clone(), parse_npub(&inviter).expect("npub").to_vec()].concat();
        for (who, kind, object) in [
            ("invites", Made::Invite, &id),
            ("accepts", Made::Request, &key),
            ("searches", Made::Search, &id),
        ] {
            w.d.agents
                .note_made(&c, now, &by(who), kind, object)
                .expect("made");
        }
    }
    let mut types = BTreeSet::new();
    for t in [
        ANYONE, READ, READ_ALL, SEND, CONTACTS, APPROVALS, ADMIN, OWN_INVITE, OWN_SEARCH,
        OWNER_ONLY,
    ]
    .concat()
    {
        types.insert(t);
        // one of the conversation and the object above, one of others
        for ours in [true, false] {
            let g = if ours { group.clone() } else { "cd".repeat(16) };
            let object = if ours { id.clone() } else { "0b".repeat(16) };
            let mut e = json!({
                "type": t, "npub": inviter, "invitation_id": object, "search_id": object,
                "detail": "/home/alice/secret",
            });
            // Events about invitations and the like name no conversation;
            // these two do not say which one they belong to.
            if !READ_ALL.contains(&t) && t != "contact.added" {
                e["group"] = json!(g);
            }
            for (who, a) in &agents {
                let v = w.d.agents.view(a, now).expect("view");
                let got = shown(&e, &v, |k, o| w.d.agents.made_by(a, k, o));
                assert_eq!(
                    got.is_some(),
                    may_see(who, &e, &group, ours),
                    "{t} to {who}, of its own: {ours}"
                );
                if let Some(got) = got
                    && t == "node.failed"
                {
                    assert_eq!(got.get("detail"), None, "a detail may name files");
                }
            }
        }
    }
    println!(
        "AG9: {} types of events, {} kinds of tokens",
        types.len(),
        agents.len()
    );
}

/// AG9, on the events of a real node: each token gets those of ADR-015 §4,
/// waiting or not.
#[tokio::test]
async fn ag9_events() {
    let mut w = World::new(&["bob", "carol", "dave", "erin", "frank"], 19);
    w.enroll("bob");
    w.enroll("carol");
    let gb = w.conversations("alice", "bob")[0].clone();
    let gc = w.conversations("alice", "carol")[0].clone();
    let agents = one_each(&mut w, "bob");
    let by = |who: &str| agents.iter().find(|a| a.0 == who).expect("agent").1;
    w.net.events("alice");

    let three = w.group(&["bob", "carol"]);
    let alice = w.npub("alice");
    for (who, to) in [
        ("alice", &gb),
        ("alice", &gc),
        ("bob", &alice),
        ("carol", &alice),
    ] {
        w.of(who, "send_message", json!({"to": to, "text": "hello"}))
            .expect("send");
    }
    w.of(
        "bob",
        "send_message",
        json!({"to": three, "text": "hello, you two"}),
    )
    .expect("send");
    // an agent's invitation, used by Dave; the owner lets him in
    let its = w
        .agent(&by("invites"), "invite.create", json!({}))
        .expect("invitation");
    w.of("dave", "invite.accept", json!({"uri": its["uri"]}))
        .expect("request");
    w.run(2 * MIN);
    let dave = w.npub("dave");
    w.owner("requests.accept", json!({"id": its["id"], "npub": dave}))
        .expect("accept");
    // Erin's invitation, used by an agent
    let erins = w
        .of("erin", "invite.create", json!({"auto_accept": true}))
        .expect("invitation");
    w.agent(
        &by("accepts"),
        "invite.accept",
        json!({"uri": erins["uri"]}),
    )
    .expect("request");
    let search = w
        .agent(
            &by("searches"),
            "search.start",
            json!({"npub": stranger(1)}),
        )
        .expect("search");
    w.owner("search.start", json!({"npub": stranger(2)}))
        .expect("the owner's");
    let ends = w
        .agent(&by("invites"), "invite.create", json!({}))
        .expect("nobody uses it");
    w.owner("invite.create", json!({})).expect("nor this one");
    let link = w.owner("link.create", json!({})).expect("link");
    w.of("frank", "invite.accept", json!({"uri": link["uri"]}))
        .expect("request");
    w.run(20 * MIN);
    let carol = w.npub("carol");
    w.owner("contacts.revoke", json!({"npub": carol}))
        .expect("removed");
    w.agent(
        &by("searches"),
        "search.withdraw",
        json!({"id": search["id"]}),
    )
    .expect("withdrawn");
    w.run(2 * MIN);

    let d = w.d.clone();
    for e in w.net.events("alice") {
        d.events.push(event_json(&e));
    }
    d.events.push(json!({"type": "something.new", "group": gb}));
    // The node says nothing of these any more (Phase 5 patch 2b); should it
    // ever again, the filter is there.
    d.events
        .push(json!({"type": "message", "group": gb, "kind": INIM_APP_KIND}));
    let (all, _) = d.events.since(0, 1000);
    let own = |who: &str, e: &Value| match who {
        "invites" => e["invitation_id"] == its["id"] || e["invitation_id"] == ends["id"],
        "accepts" => e["invitation_id"] == erins["id"],
        "searches" => e["search_id"] == search["id"],
        _ => false,
    };
    for t in ["group.change", "message", "message.delivery"] {
        assert!(all.iter().any(|e| e["type"] == t), "no {t} among them");
    }
    let service = |e: &&Value| e["kind"] == INIM_APP_KIND;
    assert_eq!(all.iter().filter(service).count(), 1, "the one from here");
    let founding = |e: &Value| e["type"] == "group.change" && e["group"].is_null();
    assert!(all.iter().any(founding), "no group was being founded");
    let page = |since: u64, limit: u32, timeout_ms: u64| WaitEventsParams {
        since,
        run: None,
        timeout_ms: Some(timeout_ms),
        limit: Some(limit),
    };
    for (who, a) in &agents {
        let got = wait_events(&d, a, page(0, 1000, 0)).await.expect("events");
        let want: Vec<&Value> = all
            .iter()
            .filter(|e| may_see(who, e, &gb, own(who, e)))
            .collect();
        let got_events = got["events"].as_array().expect("list");
        assert_eq!(got_events.iter().collect::<Vec<_>>(), want, "{who}");
        assert_eq!(got["next"], d.events.last(), "{who}: beyond what is hidden");
        println!("AG9: {who}: {} of {} events", want.len(), all.len());
        // what is its own is known by the id the event carries
        let types: BTreeSet<&str> = want.iter().filter_map(|e| e["type"].as_str()).collect();
        let owns: &[&str] = match *who {
            "none" => &[],
            "invites" => &[
                "enrollment.established",
                "enrollment.request",
                "invitation.expired",
            ],
            "accepts" => &["enrollment.established"],
            "searches" => &["search.changed"],
            _ => {
                assert!(!want.is_empty(), "{who} was shown nothing");
                continue;
            }
        };
        assert_eq!(types.into_iter().collect::<Vec<_>>(), owns, "{who}");
    }

    // 500 events of others: a waiting call goes on waiting, and its number
    // passes them
    let reader = by("read one");
    let wait = |since: u64, limit: u32, ms: u64| {
        let (d, p) = (d.clone(), page(since, limit, ms));
        tokio::spawn(async move {
            let t = Instant::now();
            let v = wait_events(&d, &reader, p).await.expect("events");
            (v, t.elapsed())
        })
    };
    let last = d.events.last();
    let waiting = wait(last, 10, 3000);
    for k in 0..500 {
        d.events.push(json!({"type": "message", "group": gc}));
        if k % 50 == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    let (v, took) = waiting.await.expect("task");
    assert_eq!((&v["events"], &v["next"]), (&json!([]), &json!(last + 500)));
    assert!(took >= Duration::from_secs(3), "{took:?}");
    let waiting = wait(last, 10, 60_000);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let t = Instant::now();
    d.events.push(json!({"type": "message", "group": gc}));
    d.events.push(json!({"type": "message", "group": gb}));
    let (v, _) = waiting.await.expect("task");
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    assert_eq!(v["events"].as_array().map(Vec::len), Some(1), "{v}");
    assert_eq!(
        (&v["events"][0]["id"], &v["next"]),
        (&json!(last + 502), &json!(last + 502))
    );

    // `limit` counts what is shown
    let last = d.events.last();
    for g in [&gc, &gb, &gc, &gb, &gb] {
        d.events.push(json!({"type": "message", "group": g}));
    }
    let v = wait_events(&d, &reader, page(last, 2, 0))
        .await
        .expect("events");
    let ids: Vec<u64> = v["events"]
        .as_array()
        .expect("list")
        .iter()
        .filter_map(|e| e["id"].as_u64())
        .collect();
    assert_eq!(
        (ids, &v["next"]),
        (vec![last + 2, last + 4], &json!(last + 4))
    );

    // a right that is taken while the agent waits
    let waiting = wait(d.events.last(), 10, 3000);
    tokio::time::sleep(Duration::from_millis(300)).await;
    {
        let mut c = d.core.lock().expect("core");
        let conn = c.for_owner().expect("db");
        let a = inim_core::agents::load(conn, false).expect("agents");
        let right = a.iter().find(|a| a.id == reader).expect("reader").rights[0].id;
        inim_core::agents::revoke_right(conn, 1, &reader, right).expect("revoked");
        d.agents.load(&c).expect("load");
    }
    d.events.push(json!({"type": "message", "group": gb}));
    let (v, _) = waiting.await.expect("task");
    assert_eq!(v["events"], json!([]), "shown after the right was taken");
}

// ---- its own -----------------------------------------------------------------------

/// AG11: without the right to manage contacts an agent knows of no other's
/// invitation, request or search.
#[test]
fn ag11_its_own() {
    let mut w = World::new(&["bob", "carol", "dave"], 11);
    let rights = [("invite.create", ""), ("invite.accept", ""), ("search", "")];
    let one = w.token("one", &rights, 20);
    let two = w.token("two", &rights, 20);
    let manager = w.token("manager", &[("contacts.manage", "")], 20);
    let make = |w: &mut World, who: Option<&AgentId>, k: u8| {
        let mut call = |m: &str, p: Value| {
            match who {
                Some(a) => w.agent(a, m, p),
                None => w.owner(m, p),
            }
            .expect("made")
        };
        let i = call("invite.create", json!({}));
        let s = call("search.start", json!({"npub": stranger(k)}));
        (i, s["id"].as_str().expect("id").to_owned())
    };
    let (owners, first, second) = (
        make(&mut w, None, 1),
        make(&mut w, Some(&one), 2),
        make(&mut w, Some(&two), 3),
    );
    let id = |i: &Value| i["id"].as_str().expect("id").to_owned();
    let lists = |w: &mut World| {
        let i = w.owner("invite.list", json!({})).expect("list");
        (i, w.owner("search.list", json!({})).expect("list"))
    };
    let before = lists(&mut w);
    let unknown = json!({"id": "ab".repeat(16)});
    for (a, own, others) in [
        (&one, &first, [&owners, &second]),
        (&two, &second, [&owners, &first]),
    ] {
        let l = w.agent(a, "invite.list", json!({})).expect("list");
        assert_eq!(ids(&l), [id(&own.0)]);
        let l = w.agent(a, "search.list", json!({})).expect("list");
        assert_eq!(ids(&l), std::slice::from_ref(&own.1));
        w.agent(a, "invite.state", json!({"id": own.0["id"]}))
            .expect("its own");
        for (method, object) in [
            ("invite.state", 0),
            ("invite.revoke", 0),
            ("search.now", 1),
            ("search.withdraw", 1),
        ] {
            let nothing = line(w.agent(a, method, unknown.clone()));
            for o in others {
                let p = json!({"id": if object == 0 { id(&o.0) } else { o.1.clone() }});
                let r = w.agent(a, method, p);
                assert_eq!(refusal(&r).0, "not_found", "{method}");
                assert_eq!(line(r), nothing, "{method}: as for one that is not there");
            }
        }
        // nor is another's search replaced by one for the same person
        let r = w.agent(a, "search.start", json!({"npub": stranger(1)}));
        assert_eq!(refusal(&r), ("refused", Some("search_open")));
    }
    assert_eq!(lists(&mut w), before, "nothing has changed");
    for (method, whole) in [("invite.list", &before.0), ("search.list", &before.1)] {
        let l = w.agent(&manager, method, json!({})).expect("list");
        assert_eq!(&l, whole);
    }

    // Bob uses the first one's invitation
    w.net.events("alice");
    w.of("bob", "invite.accept", json!({"uri": first.0["uri"]}))
        .expect("request");
    w.run(2 * MIN);
    let e = w
        .net
        .events("alice")
        .iter()
        .map(event_json)
        .find(|e| e["type"] == "enrollment.request")
        .expect("Bob asks");
    w.d.events.push(e);
    let e = &w.d.events.since(0, 1).0[0];
    let sees = |a: &AgentId| {
        let v = w.d.agents.view(a, 1).expect("view");
        shown(e, &v, |k, o| w.d.agents.made_by(a, k, o)).is_some()
    };
    assert!(sees(&one) && !sees(&two));

    // the first one uses Carol's
    let carols = w
        .of("carol", "invite.create", json!({}))
        .expect("invitation");
    let p = json!({"uri": carols["uri"]});
    let r = w.agent(&one, "invite.accept", p.clone()).expect("request");
    let state = json!({"id": r["id"], "inviter": r["inviter"]});
    w.agent(&one, "enrollment.state", state.clone())
        .expect("its own");
    let nothing = json!({"id": "ab".repeat(16), "inviter": r["inviter"]});
    let r = w.agent(&two, "enrollment.state", state.clone());
    assert_eq!(refusal(&r).0, "not_found");
    let there = line(r);
    assert_eq!(there, line(w.agent(&two, "enrollment.state", nothing)));
    let r = w.agent(&two, "invite.accept", p.clone());
    assert_eq!(refusal(&r), ("refused", Some("enrollment_pending")));
    assert_eq!(
        line(w.agent(&two, "enrollment.state", state.clone())),
        there
    );
    w.agent(&one, "invite.accept", p).expect("again: the same");

    // Dave's link: whoever asks last asks
    let link = w.of("dave", "link.create", json!({})).expect("link");
    let dave = w.npub("dave");
    let p = json!({"uri": link["uri"]});
    let state = json!({"id": link["id"], "inviter": dave});
    let its =
        |w: &mut World| [one, two].map(|a| w.agent(&a, "enrollment.state", state.clone()).is_ok());
    for (who, want) in [
        (Some(&one), [true, false]),
        (None, [false, false]),
        (Some(&two), [false, true]),
        (Some(&one), [true, false]),
    ] {
        match who {
            Some(a) => w.agent(a, "invite.accept", p.clone()),
            None => w.owner("invite.accept", p.clone()),
        }
        .expect("asked");
        assert_eq!(its(&mut w), want);
        // the owner asks as well while it waits: still the first one's
        w.owner("invite.accept", p.clone())
            .expect("the same request");
        assert_eq!(its(&mut w), want);
        // Alice's owner ends it
        w.owner("blocklist.add", json!({"npub": dave}))
            .expect("block");
        w.owner("blocklist.remove", json!({"npub": dave}))
            .expect("unblock");
        w.run(MIN);
    }
}

/// AG12: who lets strangers in without a question is the owner's to say.
#[test]
fn ag12_auto_accept() {
    let mut w = World::new(&[], 12);
    let agents = one_each_capability(&mut w, 20);
    let p = json!({"auto_accept": true});
    let r = w.agent(&agents, "invite.create", p.clone());
    assert_eq!(refusal(&r), (DENIED, Some("owner")));
    let l = w.owner("invite.list", json!({})).expect("list");
    assert_eq!(l, json!([]), "none was made");
    let i = w.owner("invite.create", p).expect("the owner's");
    assert_eq!(i["auto_accept"], true);
    let i = w
        .agent(&agents, "invite.create", json!({"auto_accept": false}))
        .expect("one that asks");
    assert_eq!(i["auto_accept"], false);
}

/// A token with every capability.
fn one_each_capability(w: &mut World, sends_per_min: u32) -> AgentId {
    let rights: Vec<(&str, &str)> = inim_ipc::agents::CAPABILITIES
        .iter()
        .map(|c| (c.as_str(), if c.is_scoped() { "all" } else { "" }))
        .collect();
    w.token("every", &rights, sends_per_min)
}

// ---- limits ------------------------------------------------------------------------

/// AG13: texts, people, shares and time at the node.
#[test]
fn ag13_rates() {
    let mut w = World::with_contacts(&["bob", "carol"], 13);
    let (bob, carol) = (w.npub("bob"), w.npub("carol"));
    let a = one_each_capability(&mut w, 5);
    let b = w.token(
        "other",
        &[("send", "all"), ("search", ""), ("invite.create", "")],
        5,
    );
    let limited = |r: Answer| {
        assert_eq!(refusal(&r).0, "rate_limited");
        let d = r.expect_err("limited").data.expect("data");
        d.retry_after_s.expect("when")
    };
    let pass =
        |w: &World, s: u64| *w.d.agents.ahead.lock().expect("clock") += Duration::from_secs(s);

    // five texts a minute, whoever they go to
    let text = |to: &str, k: u32| json!({"to": to, "text": format!("text {k}")});
    for k in 0..5 {
        let to = if k % 2 == 0 { &bob } else { &carol };
        w.agent(&a, "send_message", text(to, k)).expect("five");
    }
    for to in [&bob, &carol] {
        assert!((50..=60).contains(&limited(w.agent(&a, "send_message", text(to, 5)))));
    }
    w.agent(&a, "messages.list", json!({"conv": bob}))
        .expect("no text");
    w.agent(&b, "send_message", text(&bob, 6))
        .expect("another agent");
    for k in 7..20 {
        w.owner("send_message", text(&bob, k)).expect("the owner");
    }
    // a lock forgets the rights, not the counts
    w.d.agents.clear();
    let r = w.agent(&a, "send_message", text(&bob, 5));
    assert_eq!(refusal(&r).0, "locked");
    {
        let c = w.d.core.lock().expect("core");
        w.d.agents.load(&c).expect("load");
    }
    limited(w.agent(&a, "send_message", text(&bob, 5)));
    pass(&w, 60);
    w.agent(&a, "send_message", text(&bob, 20))
        .expect("a minute later");
    w.run(2 * MIN);
    let gb = w.conversations("alice", "bob")[0].clone();
    let got = w.texts("bob", &gb);
    assert!(got.contains(&"text 20".to_owned()) && !got.contains(&"text 5".to_owned()));

    // ten people an hour, by invitation or by search
    let carols = w
        .of("carol", "invite.create", json!({}))
        .expect("invitation");
    let r = w.agent(&a, "invite.accept", json!({"uri": carols["uri"]}));
    assert_eq!(refusal(&r), ("refused", Some("already_contact")));
    let search = |k: u8| json!({"npub": stranger(k)});
    for k in 1..10 {
        w.agent(&a, "search.start", search(k)).expect("nine more");
    }
    assert!(limited(w.agent(&a, "search.start", search(10))) > 3000);
    limited(w.agent(&a, "invite.accept", json!({"uri": carols["uri"]})));
    // also for what would be refused anyhow: each refusal says something
    limited(w.agent(&a, "search.start", json!({"npub": bob})));
    w.agent(&b, "search.start", search(10))
        .expect("another agent");

    // 24 searches of all agents, the other 8 are the owner's
    let mut k = 11;
    while k <= 24 {
        pass(&w, 3600);
        for _ in 0..10 {
            if k <= 24 {
                w.agent(&a, "search.start", search(k)).expect("up to 24");
                k += 1;
            }
        }
    }
    pass(&w, 3600);
    for id in [&a, &b] {
        let r = w.agent(id, "search.start", search(25));
        assert_eq!(refusal(&r), ("refused", Some("searches_full")));
    }
    w.agent(&a, "search.start", search(1))
        .expect("in place of its own");
    for k in 25..33 {
        w.owner("search.start", search(k))
            .expect("the owner's eight");
    }
    let r = w.owner("search.start", search(33));
    assert_eq!(refusal(&r), ("refused", Some("searches_full")));

    // 6 invitations of all agents, the other two are the owner's
    let mut made = Vec::new();
    for id in [&a, &b, &a, &b, &a, &b] {
        made.push(w.agent(id, "invite.create", json!({})).expect("six"));
    }
    for id in [&a, &b] {
        let r = w.agent(id, "invite.create", json!({}));
        assert_eq!(refusal(&r), ("refused", Some("invitations_full")));
        let row = audit_rows(&w, 1).remove(0);
        assert_eq!(
            (row.actor, row.outcome),
            (audit::agent_actor(id), "refused".into())
        );
        let d: Value = serde_json::from_str(&row.detail.expect("detail")).expect("json");
        assert_eq!(d, json!({"reason": "invitations_full", "times": 1}));
    }
    for _ in 0..2 {
        w.owner("invite.create", json!({}))
            .expect("the owner's two");
    }
    let r = w.owner("invite.create", json!({}));
    assert_eq!(refusal(&r), ("refused", Some("invitations_full")));
    w.agent(&a, "invite.revoke", json!({"id": made[0]["id"]}))
        .expect("its own");
    w.agent(&b, "invite.create", json!({})).expect("room again");
}

// ---- audit -------------------------------------------------------------------------

fn audit_rows(w: &World, last: u32) -> Vec<audit::AuditEntry> {
    let c = w.d.core.lock().expect("core");
    let mut rows = audit::recent(c.for_agents().expect("db"), last).expect("audit");
    rows.reverse();
    rows
}

/// AG14: what is written down of every call that changes something, an
/// agent's and the owner's, and what is not.
#[tokio::test]
async fn ag14_audit() {
    const MARK: &str = "zq7";
    let others = [
        "bob", "carol", "dave", "erin", "frank", "gina", "hal", "ivan",
    ];
    let mut w = World::new(&others, 14);
    w.enroll("bob");
    w.enroll("carol");
    let a = one_each_capability(&mut w, 600);
    let from = audit_rows(&w, 1000).len();
    let mut want: Vec<(String, String, &str, Vec<&str>)> = Vec::new();
    let mut methods = BTreeSet::new();
    // (contact, inviter, one let in, one turned away)
    for (actor, [contact, inviter, welcome, unwelcome], k) in [
        (Some(a), ["bob", "erin", "frank", "gina"], 40),
        (None, ["carol", "dave", "hal", "ivan"], 60),
    ] {
        let name = actor.map_or("owner".to_owned(), |a| audit::agent_actor(&a));
        let who = w.npub(contact);
        // texts and petnames of the owner are nobody's business
        let quiet = ["send_message", "contacts.rename"];
        let mut step = |w: &mut World, method: &'static str, p: Value, keys: &[&'static str]| {
            let r = match actor {
                Some(a) => w.agent(&a, method, p.clone()),
                None => w.owner(method, p.clone()),
            };
            if actor.is_none()
                && let Some((outcome, detail)) = owner_row(method, Some(&raw(&p)), &r)
            {
                // as `server` does
                let mut c = w.d.core.lock().expect("core");
                let conn = c.for_owner().expect("db");
                audit::record(conn, 1, method, outcome, Some(detail)).expect("audit");
            }
            let outcome = if r.is_ok() { "ok" } else { "refused" };
            assert!(r.is_ok() || refusal(&r).0 == outcome, "{method}: {r:?}");
            methods.insert(method);
            if actor.is_some() || !quiet.contains(&method) {
                let mut keys = keys.to_vec();
                keys.sort_unstable();
                want.push((name.clone(), method.to_owned(), outcome, keys));
            }
            (r.unwrap_or_default(), p)
        };
        // asked first: two people who want to be let in
        let mut asked = Vec::new();
        for them in [welcome, unwelcome] {
            let (i, _) = step(
                &mut w,
                "invite.create",
                json!({"name": format!("{MARK} name {them}")}),
                &["auto_accept", "expires_at", "id"],
            );
            let note = format!("{MARK} note of {them}");
            w.of(
                them,
                "invite.accept",
                json!({"uri": i["uri"], "name": them, "note": note}),
            )
            .expect("request");
            asked.push(json!({"id": i["id"], "npub": w.npub(them)}));
        }
        let theirs = w.of(inviter, "invite.create", json!({})).expect("theirs");
        w.run(2 * MIN);
        let words = |what: &str| format!("{MARK} {what} {k}");
        let friend = json!({"npub": who});
        step(
            &mut w,
            "send_message",
            json!({"to": who, "text": words("text")}),
            &["bytes", "conversation", "message"],
        );
        step(
            &mut w,
            "contacts.rename",
            json!({"npub": who, "petname": words("petname")}),
            &["npub"],
        );
        step(&mut w, "requests.accept", asked[0].clone(), &["id", "npub"]);
        // turned away: the id alone
        step(&mut w, "requests.reject", asked[1].clone(), &["id"]);
        step(
            &mut w,
            "invite.accept",
            json!({"uri": theirs["uri"], "name": words("name"), "note": words("note")}),
            &["id", "link", "npub"],
        );
        let (i, _) = step(
            &mut w,
            "invite.create",
            json!({}),
            &["auto_accept", "expires_at", "id"],
        );
        step(&mut w, "invite.revoke", json!({"id": i["id"]}), &["id"]);
        step(
            &mut w,
            "invite.revoke",
            json!({"id": i["id"]}),
            &["code", "id", "reason"],
        );
        let (s, _) = step(
            &mut w,
            "search.start",
            json!({"npub": stranger(k), "name": words("name"), "note": words("note")}),
            &["id", "npub", "state"],
        );
        let search = json!({"id": s["id"]});
        step(&mut w, "search.now", search.clone(), &["id"]);
        step(&mut w, "search.withdraw", search, &["id"]);
        let (l, _) = step(
            &mut w,
            "link.create",
            json!({"name": words("link")}),
            &["id"],
        );
        step(&mut w, "link.revoke", json!({"id": l["id"]}), &["id"]);
        let nobody = json!({"npub": stranger(k + 1)});
        step(&mut w, "blocklist.add", nobody.clone(), &["npub"]);
        step(&mut w, "blocklist.remove", nobody, &["npub"]);
        step(
            &mut w,
            "box.reading",
            json!({"reading": "daily"}),
            &["reading"],
        );
        step(
            &mut w,
            "offers.policy",
            json!({"policy": "ask"}),
            &["policy"],
        );
        for m in ["offers.accept", "offers.refuse"] {
            step(&mut w, m, friend.clone(), &["code", "npub", "reason"]);
        }
        step(&mut w, "contacts.revoke", friend, &["npub"]);
        // reading leaves nothing
        for m in [
            "contacts.list",
            "invite.list",
            "box.reading",
            "offers.policy",
        ] {
            let r = match actor {
                Some(a) => w.agent(&a, m, json!({})),
                None => w.owner(m, json!({})),
            };
            r.as_ref().expect("read");
            assert!(owner_row(m, Some(&raw(&json!({}))), &r).is_none(), "{m}");
        }
    }
    // nor does what is on the owner's screen, nor a call the node never got
    for m in ["box.screen", "box.npub_copied"] {
        assert!(owner_row(m, None, &Ok(Value::Null)).is_none(), "{m}");
    }
    let locked = Err(crate::agents::locked());
    assert!(owner_row("invite.create", None, &locked).is_none());
    // none is missing, also not one that comes later
    for m in inim_ipc::METHODS {
        let node = node_job(m.name, None).is_some();
        if m.mutating && node && need(m.name) != inim_ipc::agents::Need::Owner {
            assert!(methods.contains(m.name), "{} is not looked at here", m.name);
        }
    }

    let rows = audit_rows(&w, 1000).split_off(from);
    let got: Vec<_> = rows
        .iter()
        .map(|r| {
            let d: Value =
                serde_json::from_str(r.detail.as_deref().expect("detail")).expect("json");
            let keys = d.as_object().expect("object").keys().cloned().collect();
            (r.actor.clone(), r.action.clone(), r.outcome.clone(), keys)
        })
        .collect();
    let want: Vec<(String, String, String, Vec<String>)> = want
        .into_iter()
        .map(|(a, m, o, k)| {
            (
                a,
                m,
                o.to_owned(),
                k.into_iter().map(str::to_owned).collect(),
            )
        })
        .collect();
    assert_eq!(got, want);
    let all = serde_json::to_string(&rows).expect("json");
    for not in [MARK, "npub1", "inim://", "inim-agent-v1", "nsec"] {
        assert!(!all.contains(not), "{not} is in the audit log");
    }
    for who in others {
        let npub = hex::encode(w.net.npub(who));
        assert!(
            !all.contains(&npub),
            "the npub of {who} is in the audit log"
        );
    }

    // equal refusals are one row, two when a minute ends among them
    let none = w.token("none", &[], 20);
    let from = audit_rows(&w, 1000).len();
    for _ in 0..100 {
        let r = w.agent(&none, "messages.list", json!({"conv": "ab"}));
        assert_eq!(refusal(&r), (DENIED, Some("read")));
    }
    let rows = audit_rows(&w, 1000).split_off(from);
    let times: u64 = rows
        .iter()
        .map(|r| {
            let d: Value =
                serde_json::from_str(r.detail.as_deref().expect("detail")).expect("json");
            assert_eq!(
                (r.outcome.as_str(), &d["needs"]),
                ("refused", &json!("read"))
            );
            d["times"].as_u64().expect("times")
        })
        .sum();
    assert!(rows.len() <= 2 && times == 100, "{rows:?}");
}

/// AG15: without its row nothing happens, and a row says what it knows.
#[test]
fn ag15_row_before_the_action() {
    let mut w = World::with_contacts(&["bob"], 15);
    let bob = w.npub("bob");
    let a = w.token("a", &[("send", &bob)], 600);
    let last = |w: &World| {
        let r = audit_rows(w, 1).remove(0);
        (r.action, r.outcome, r.detail.expect("detail"))
    };
    let begun = (
        "send_message".to_owned(),
        "failed".to_owned(),
        json!({"interrupted": true}).to_string(),
    );
    let gate = Gate::new(&w.d);
    gate.written_down(1, &a, "send_message", None, || {
        assert_eq!(last(&w), begun);
        Ok(json!({"group": "ab", "app_event_id": "cd"}))
    })
    .expect("done");
    assert_eq!(last(&w).1, "ok");
    let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        gate.written_down(1, &a, "send_message", None, || panic!("on purpose"))
    }));
    assert!(died.is_err());
    assert_eq!(last(&w), begun);

    // no room for a row
    {
        let mut c = w.d.core.lock().expect("core");
        let conn = c.for_owner().expect("db");
        conn.pragma_update(None, "max_page_count", 1)
            .expect("pragma");
        while audit::record(conn, 1, "fill", Outcome::Ok, None).is_ok() {}
    }
    let gb = w.conversations("alice", "bob")[0].clone();
    let before = w.texts("alice", &gb);
    let text = json!({"to": bob, "text": "unheard of"});
    let r = w.agent(&a, "send_message", text.clone());
    assert_eq!(refusal(&r).0, "storage");
    let mut ran = false;
    let r = gate.written_down(1, &a, "send_message", None, || {
        ran = true;
        Ok(Value::Null)
    });
    assert_eq!((refusal(&r).0, ran), ("storage", false));
    w.run(2 * MIN);
    assert_eq!(w.texts("alice", &gb), before);
    {
        let c = w.d.core.lock().expect("core");
        let conn = c.for_agents().expect("db");
        conn.pragma_update(None, "max_page_count", 1 << 30)
            .expect("pragma");
    }
    w.agent(&a, "send_message", text).expect("room again");
}

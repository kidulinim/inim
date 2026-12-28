//! Rows SF6 and SF19 of docs/plans/p6-test-matrix.md: the whole API of the
//! node, in the world of `world.rs`. What the core answers itself:
//! `tests/api.rs`.

use std::collections::{BTreeMap, BTreeSet};

use inim_ipc::api::EVENTS;
use inim_ipc::schema::{Field, MethodSpec, Ty, answer_fields, check_event, event_fields};
use inim_node::{
    ChangeKind, ChangeState, DeliveryState, NodeEvent, OfferCheck, ProtocolMismatch,
    RevocationState, RevocationStatus, Rift, RiftKind, SearchState,
};
use serde_json::{Map, Value, json};

use inim_core::agents::AgentId;
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_node::profile::{INIM_APP_KIND, ProfileFields};
use inim_wire::contact::{D_TAG_CARD_UPDATE, b64url_encode};

use crate::agent_gate::Gate;
use crate::node_api::event_json;
use crate::world::*;

/// One of every event the node has, two where a field may be empty. Whoever
/// adds one to the node finds this by the compiler.
fn every_event() -> Vec<NodeEvent> {
    let (group, npub) = (vec![7u8; 32], [2u8; 32]);
    let (app_event_id, message_id) = ("ab".repeat(32), vec![9u8; 32]);
    let id = [3u8; 16];
    let status = RevocationStatus {
        state: RevocationState::Applied,
        applied: true,
        sessions_closed: 1,
        router_confirmed: false,
        pending: true,
    };
    let kinds = [RiftKind::Split, RiftKind::Behind, RiftKind::Removed];
    let rifts = kinds.map(|kind| NodeEvent::GroupRift {
        group: group.clone(),
        rift: Rift {
            npub,
            kind,
            leads: true,
        },
    });
    use NodeEvent as E;
    let first = E::GroupCreated {
        op: 1,
        group: group.clone(),
    };
    let next = |e: &NodeEvent| -> Vec<NodeEvent> {
        let (group, app_event_id) = (group.clone(), app_event_id.clone());
        let message_id = message_id.clone();
        match e {
            E::GroupCreated { .. } => vec![E::Invited { op: 2, group }],
            E::Invited { .. } => vec![E::KeyPackage {
                op: 3,
                peer: npub,
                key_package: vec![1; 300],
            }],
            E::KeyPackage { .. } => vec![E::OpFailed {
                op: 4,
                reason: "timeout",
            }],
            E::OpFailed { .. } => vec![E::WelcomeDelivered { group, to: npub }],
            E::WelcomeDelivered { .. } => [Some(npub), None]
                .map(|welcomer| E::Joined {
                    group: group.clone(),
                    welcomer,
                })
                .to_vec(),
            E::Joined { .. } => vec![E::Message {
                group,
                author: npub,
                app_event_id,
                kind: 9,
            }],
            E::Message { .. } => vec![E::MessageInvalidated {
                group,
                app_event_id,
                message_id,
            }],
            E::MessageInvalidated { .. } => vec![E::MessageRestored {
                group,
                app_event_id,
                message_id,
            }],
            E::MessageRestored { .. } => vec![E::NotDelivered {
                group,
                app_event_id,
                message_id,
                reason: "left",
            }],
            E::NotDelivered { .. } => [
                (DeliveryState::Delivered, None),
                (DeliveryState::Failed, Some("expired".to_owned())),
            ]
            .map(|(state, reason)| E::Delivery {
                group: group.clone(),
                app_event_id: app_event_id.clone(),
                npub,
                state,
                reason,
            })
            .to_vec(),
            E::Delivery { .. } => [(Some(group), None), (None, Some("left".to_owned()))]
                .map(|(group, reason)| E::Change {
                    change: 5,
                    group,
                    kind: ChangeKind::Found,
                    state: ChangeState::Gathering,
                    reason,
                })
                .to_vec(),
            E::Change { .. } => vec![E::WelcomeFailed { group, to: npub }],
            E::WelcomeFailed { .. } => vec![E::WelcomeUnusable {
                from: npub,
                reason: "expired".to_owned(),
            }],
            E::WelcomeUnusable { .. } => vec![E::GroupEnded { group }],
            E::GroupEnded { .. } => vec![E::GroupReturned { group }],
            E::GroupReturned { .. } => rifts.to_vec(),
            E::GroupRift { .. } => [Some(npub), None]
                .map(|npub| E::GroupMended {
                    group: group.clone(),
                    npub,
                })
                .to_vec(),
            E::GroupMended { .. } => vec![E::EngineTrouble {
                group,
                what: "a commit",
                reason: "no such epoch".to_owned(),
            }],
            E::EngineTrouble { .. } => vec![E::ProfileUpdated { npub }],
            E::ProfileUpdated { .. } => vec![E::ChangeSuperseded {
                group,
                kind: "invite".to_owned(),
                outcome: "made_again".to_owned(),
            }],
            E::ChangeSuperseded { .. } => [
                OfferCheck::Current,
                OfferCheck::Withdrawn,
                OfferCheck::Unconfirmed,
            ]
            .map(|state| E::OfferChecked {
                group: group.clone(),
                welcome_id: vec![1; 32],
                state,
                copy_ahead: false,
            })
            .to_vec(),
            E::OfferChecked { .. } => vec![E::GroupForked { group }],
            E::GroupForked { .. } => [Some(npub), None]
                .map(|coordinator| E::GroupRecovered {
                    group: group.clone(),
                    coordinator,
                })
                .to_vec(),
            E::GroupRecovered { .. } => vec![E::RecoveryParked { group }],
            E::RecoveryParked { .. } => vec![E::MemberRecovered {
                group,
                member: npub,
            }],
            E::MemberRecovered { .. } => vec![E::RejoinOfferChanged {
                group,
                welcome_id: vec![1; 32],
                current: true,
            }],
            E::RejoinOfferChanged { .. } => [Some(npub), None]
                .map(|welcomer| E::RejoinOffered {
                    group: group.clone(),
                    welcome_id: vec![1; 32],
                    welcomer,
                    epoch: 6,
                })
                .to_vec(),
            E::RejoinOffered { .. } => vec![E::EnrollRequest { id, npub }],
            E::EnrollRequest { .. } => vec![E::ContactAdded { npub, local: 1 }],
            E::ContactAdded { .. } => vec![E::EnrollmentEstablished { id, npub }],
            E::EnrollmentEstablished { .. } => vec![E::EnrollmentFailed {
                id,
                npub,
                reason: "timeout",
            }],
            E::EnrollmentFailed { .. } => vec![E::InvitationExpired { id }],
            E::InvitationExpired { .. } => vec![E::PeerKeyMismatch {
                local: 1,
                remote: [4; 32],
            }],
            E::PeerKeyMismatch { .. } => vec![E::LinkRequests {
                link_id: id,
                waiting: 2,
            }],
            E::LinkRequests { .. } => vec![E::LinkExpired { link_id: id }],
            E::LinkExpired { .. } => vec![E::BoxRequests { waiting: 1 }],
            E::BoxRequests { .. } => vec![E::SearchChanged {
                id,
                npub,
                state: SearchState::TodayOnly,
            }],
            E::SearchChanged { .. } => vec![E::RevocationChanged { npub, status }],
            E::RevocationChanged { .. } => vec![E::CredentialRotated { npub }],
            E::CredentialRotated { .. } => vec![E::BootstrapExpired { npub }],
            E::BootstrapExpired { .. } => vec![E::RotationOverdue { npub }],
            E::RotationOverdue { .. } => vec![E::LaneMigrated {
                n: 3,
                old: 1,
                new: 2,
            }],
            E::LaneMigrated { .. } => vec![E::CardUpdated { npub }],
            E::CardUpdated { .. } => vec![E::OfferRequest { group, npub }],
            E::OfferRequest { .. } => vec![E::OfferCompleted { npub, local: 1 }],
            E::OfferCompleted { .. } => vec![E::OfferExpired { npub }],
            E::OfferExpired { .. } => vec![E::MessageQueued {
                group,
                app_event_id,
            }],
            E::MessageQueued { .. } => vec![E::MessageWithdrawn {
                group,
                app_event_id,
                gone: true,
            }],
            E::MessageWithdrawn { .. } => vec![E::GroupDamaged {
                group,
                reason: "state",
            }],
            E::GroupDamaged { .. } => {
                let mismatch = ProtocolMismatch {
                    theirs: vec![2],
                    needs: vec!["a feature".into()],
                };
                [Some(mismatch), None]
                    .map(|mismatch| E::ContactProtocol { npub, mismatch })
                    .to_vec()
            }
            E::ContactProtocol { .. } => vec![],
        }
    };
    let mut all = vec![first];
    loop {
        let mut more = next(all.last().expect("one"));
        if more.is_empty() {
            return all;
        }
        all.append(&mut more);
    }
}

/// Events that do not come of the node.
const OF_INIMD: &[&str] = &[
    "approval.required",
    "approval.resolved",
    "enrollment.met",
    "node.started",
    "node.stopped",
    "node.failed",
    "resync",
];

/// SF6: every event of the node is as the table says, and the table knows no
/// event, and no field of one, that there is not.
#[test]
fn sf6_every_event() {
    let mut seen = BTreeSet::new();
    let mut known = BTreeSet::new();
    for e in every_event() {
        let mut e = event_json(&e);
        (e["id"], e["at"]) = (json!(1), json!(2));
        check_event(&e).expect("as described");
        let kind = e["type"].as_str().expect("type").to_owned();
        known.append(&mut event_fields(&kind, None));
        seen.append(&mut event_fields(&kind, Some(&e)));
    }
    // for an agent inimd says more
    assert!(seen.is_subset(&known));
    let more: Vec<&String> = known.difference(&seen).collect();
    assert_eq!(more, ["enrollment.established.own"]);
    let mut others: BTreeSet<&str> = EVENTS.iter().map(|e| e.name).collect();
    others.retain(|k| !seen.contains(*k));
    assert_eq!(others, OF_INIMD.iter().copied().collect());
}

impl World {
    /// A call that has to be good; `None`: of the owner.
    #[track_caller]
    fn ok(&mut self, by: Option<AgentId>, method: &str, p: Value) -> Value {
        let r = match by {
            None => self.owner(method, p),
            Some(a) => self.agent(&a, method, p),
        };
        r.unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    /// A call of `by` that waits, and what comes of the owner's yes.
    #[track_caller]
    fn after_a_yes(&mut self, by: AgentId, method: &str, p: Value) -> Value {
        let id = self.ok(Some(by), method, p)["approval"].clone();
        self.ok(None, "approvals.list", json!({}));
        let v = self.ok(
            None,
            "approvals.resolve",
            json!({"id": id, "approve": true}),
        );
        self.ok(None, "approvals.state", json!({"id": id}));
        v
    }

    /// The methods the node or the list of what waits answers.
    fn of_node(&self) -> BTreeSet<&'static str> {
        let gate = Gate::new(&self.d);
        let all = inim_ipc::METHODS.iter().map(|m| m.name);
        all.filter(|m| gate.owner_job(m, None).is_some()).collect()
    }
}

/// SF6: every method of the node is called, by the owner or an agent, and
/// between them the answers have every field there is in the table.
#[test]
fn sf6_every_answer() {
    let mut w = World::new(
        &["bob", "carol", "dave", "erin", "frank", "gina", "hal"],
        906,
    );
    let mut known: BTreeSet<String> = w
        .of_node()
        .iter()
        .flat_map(|m| answer_fields(m, None))
        .collect();
    let [alice, bob, carol, dave, erin, frank, gina, hal] = [
        "alice", "bob", "carol", "dave", "erin", "frank", "gina", "hal",
    ]
    .map(|n| w.npub(n));
    let a = w.token_for_all("all", 600);
    let asks: Vec<(&str, &str)> = vec![
        ("?send", "all"),
        ("?contacts.manage", ""),
        ("?invite.create", ""),
        ("?invite.accept", ""),
        ("?search", ""),
        ("?admin", ""),
        ("?identity.export", ""),
    ];
    let asks = w.token("asks", &asks, 600);
    w.auto_accept(true);

    // settings
    for m in ["box.reading", "offers.policy"] {
        w.ok(None, m, json!({}));
    }
    w.ok(None, "box.reading", json!({"reading": "daily"}));
    w.ok(None, "box.screen", json!({"shown": true}));
    w.ok(None, "box.npub_copied", json!({}));
    w.after_a_yes(asks, "box.reading", json!({"reading": "daily"}));
    w.after_a_yes(asks, "offers.policy", json!({"policy": "ask"}));

    // Bob uses an invitation, and is let in
    let p = json!({"name": "Alice", "ttl_s": 3_600});
    let i = w.ok(None, "invite.create", p);
    w.ok(None, "invite.preview", json!({"uri": i["uri"]}));
    let p = json!({"uri": i["uri"], "name": "Bob", "note": "it is me"});
    let used = w.of("bob", "invite.accept", p).expect("request");
    w.run(2 * MIN);
    w.ok(None, "requests.list", json!({}));
    w.ok(None, "approvals.list", json!({}));
    w.ok(
        None,
        "approvals.state",
        json!({"id": format!("request:{}:{bob}", hex_of(&i))}),
    );
    w.ok(None, "requests.accept", json!({"id": i["id"], "npub": bob}));
    w.run(2 * MIN);
    let p = json!({"id": used["id"], "inviter": alice});
    w.of("bob", "enrollment.state", p).expect("state");
    w.ok(None, "enrollment.sas", json!({"npub": bob}));
    w.ok(
        None,
        "contacts.rename",
        json!({"npub": bob, "petname": "Bobby"}),
    );
    // Carol by an agent's link, Dave by an invitation of his that an agent used
    let l = w.ok(
        Some(a),
        "link.create",
        json!({"name": "all of you", "ttl_s": 86_400}),
    );
    w.ok(None, "invite.preview", json!({"uri": l["uri"]}));
    let p = json!({"uri": l["uri"], "name": "Carol", "note": "hello"});
    w.of("carol", "invite.accept", p).expect("request");
    w.run(5 * MIN);
    w.ok(None, "link.list", json!({}));
    w.ok(None, "requests.list", json!({}));
    let p = json!({"id": format!("request:{}:{carol}", hex_of(&l)), "approve": true});
    w.ok(None, "approvals.resolve", p);
    let his = w.of("dave", "invite.create", json!({"auto_accept": true}));
    let his = his.expect("invitation");
    let p = json!({"uri": his["uri"], "name": "A", "note": "hello"});
    let v = w.after_a_yes(asks, "invite.accept", p);
    w.run(2 * MIN);
    w.ok(
        Some(asks),
        "enrollment.state",
        json!({"id": v["invitation_id"], "inviter": dave}),
    );
    // Erin looks for Alice by npub, and is refused; Alice for Frank and nobody
    w.of("erin", "box.reading", json!({"reading": "daily"}))
        .expect("on");
    let p = json!({"npub": alice, "name": "Erin", "note": "remember me?"});
    w.of("erin", "search.start", p).expect("search");
    let p = json!({"npub": stranger(1), "name": "A", "note": "hello", "ttl_s": 5 * 86_400});
    let v = w.after_a_yes(asks, "search.start", p);
    let its = json!({"id": v["search_id"]});
    // Frank as well: whom an agent looks for and who waits is let in at once
    w.of("frank", "box.reading", json!({"reading": "daily"}))
        .expect("on");
    w.of("frank", "search.start", json!({"npub": alice}))
        .expect("search");
    w.run(26 * HOUR);
    w.ok(None, "requests.list", json!({"limit": 1}));
    w.ok(Some(a), "search.start", json!({"npub": frank}));
    w.ok(None, "box.reading", json!({}));
    w.ok(None, "box.npub_copied", json!({}));
    w.ok(None, "box.screen", json!({"shown": false}));
    w.ok(None, "requests.list", json!({}));
    let l = w.ok(None, "approvals.list", json!({}));
    let erins = rows(&l).iter().find(|r| r["npub"] == erin.as_str());
    let id = erins.expect("she asks")["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let id = id.split(':').nth(1).expect("its id").to_owned();
    let p = json!({"id": id, "npub": erin, "block": true});
    w.ok(None, "requests.reject", p);
    w.ok(None, "search.list", json!({}));
    w.ok(Some(asks), "search.list", json!({}));
    w.ok(Some(asks), "search.now", its.clone());
    w.ok(Some(asks), "search.withdraw", its);
    let p = json!({"npub": stranger(2)});
    let s = w.ok(None, "search.start", p);
    w.ok(None, "search.now", json!({"id": s["id"]}));
    w.ok(None, "search.withdraw", json!({"id": s["id"]}));

    // Bob says who he is
    let who = ProfileFields {
        name: Some("Bob".to_owned()),
        automated: Some(false),
        ..ProfileFields::default()
    };
    w.net
        .call("bob", |n, now| n.set_profile(&who, now))
        .expect("profile");
    // and what his program says of him is of a later version: {"v": 3}
    let conv = w.conversations("alice", "bob").remove(0);
    let card = MarmotAppEvent::new(
        hex::encode(w.net.npub("bob")),
        w.net.now / 1000,
        INIM_APP_KIND,
        vec![vec!["d".into(), D_TAG_CARD_UPDATE.into()]],
        b64url_encode(&[0xa1, 0x61, b'v', 3]),
    );
    let g = hex::decode(&conv).expect("hex");
    w.net
        .call("bob", |n, now| n.send_app_event(&g, &card, now))
        .expect("a card");
    w.run(MIN);
    let l = w.ok(None, "contacts.list", json!({}));
    let his = rows(&l).iter().find(|c| c["npub"] == bob.as_str());
    assert_eq!(his.expect("Bob")["protocol"]["theirs"], json!([3]));

    // texts
    let sent = w.ok(None, "send_message", json!({"to": bob, "text": "hello"}));
    let p = json!({"to": bob, "text": "x".repeat(600)});
    let v = w.after_a_yes(asks, "send_message", p.clone());
    w.run(MIN);
    w.of("bob", "send_message", json!({"to": alice, "text": "hello"}))
        .expect("sent");
    w.run(MIN);
    w.ok(None, "messages.list", json!({"conv": bob, "limit": 2}));
    for (all, one) in [("on", "off"), ("off", "on")] {
        w.ok(None, "receipts.policy", json!({"receipts": all}));
        let p = json!({"receipts": one, "npub": bob});
        w.ok(None, "receipts.policy", p);
    }
    w.ok(None, "messages.read", json!({"conv": bob}));
    let one = json!({"conv": bob, "app_event_id": v["app_event_id"]});
    w.ok(None, "messages.get", one);
    let three = w.group(&["bob", "carol"]);
    let bobs = w.net.idx("bob");
    w.net.crash(bobs);
    let half = w.ok(None, "send_message", json!({"to": three, "text": "to one"}));
    let half2 = w.ok(
        None,
        "send_message",
        json!({"to": three, "text": "to one, too"}),
    );
    w.run(15 * 24 * HOUR);
    w.ok(
        None,
        "messages.get",
        json!({"conv": three, "app_event_id": half["app_event_id"]}),
    );
    let p = json!({"conv": three, "app_event_id": half["app_event_id"]});
    w.ok(None, "messages.send_again", p);
    let p = json!({"conv": three, "app_event_id": half2["app_event_id"]});
    w.ok(None, "messages.withdraw", p);
    w.net.start(bobs).expect("start");
    w.ok(
        None,
        "messages.withdraw",
        json!({"conv": bob, "app_event_id": sent["app_event_id"]}),
    );

    // what the agents' calls come to, and what they fail at
    w.after_a_yes(
        asks,
        "invite.create",
        json!({"name": "A", "ttl_s": 600, "auto_accept": true}),
    );
    w.after_a_yes(
        asks,
        "contacts.rename",
        json!({"npub": bob, "petname": "B"}),
    );
    let v = w.after_a_yes(asks, "link.create", json!({"name": "A"}));
    w.after_a_yes(asks, "link.revoke", json!({"id": v["link_id"]}));
    let l = w.ok(None, "link.create", json!({}));
    w.ok(None, "link.list", json!({"limit": 1}));
    w.ok(None, "link.revoke", json!({"id": l["id"]}));
    // the key is not kept with the answer: the agent asks again after the yes
    let r = w.agent(&asks, "export_identity", json!({"confirm": true}));
    let e = r.expect_err("a yes first").data.expect("data");
    let id = json!(e.approval.expect("what waits"));
    w.ok(None, "approvals.list", json!({}));
    w.ok(
        None,
        "approvals.resolve",
        json!({"id": id, "approve": true}),
    );
    let p = json!({"npub": stranger(3)});
    let id = w.ok(Some(asks), "search.start", p.clone())["approval"].clone();
    w.ok(None, "blocklist.add", p.clone());
    w.ok(None, "blocklist.list", json!({}));
    w.ok(
        None,
        "approvals.resolve",
        json!({"id": id, "approve": true}),
    );
    w.ok(None, "approvals.state", json!({"id": id}));
    w.ok(None, "blocklist.remove", p);
    let p = json!({"to": bob, "text": "or not"});
    let id = w.ok(Some(asks), "send_message", p)["approval"].clone();
    w.ok(Some(asks), "approvals.withdraw", json!({"id": id}));
    w.ok(None, "approvals.list", json!({"settled": true, "limit": 3}));

    // two members of a group who offer to write directly
    for who in ["gina", "hal"] {
        let g = w.of("bob", "invite.create", json!({"auto_accept": true}));
        let p = json!({"uri": g.expect("invitation")["uri"]});
        w.of(who, "invite.accept", p).expect("request");
        w.run(5 * MIN);
    }
    let members = ["alice", "gina", "hal"].map(|n| w.net.npub(n));
    w.net
        .call("bob", |n, now| n.create_group("four", &members, &[], now))
        .expect("group");
    w.run(HOUR);
    w.ok(None, "offers.list", json!({}));
    w.ok(None, "approvals.list", json!({}));
    w.ok(None, "offers.list", json!({"limit": 1}));
    w.ok(None, "offers.accept", json!({"npub": gina}));
    w.ok(None, "offers.refuse", json!({"npub": hal}));

    // the ends
    let i = w.ok(None, "invite.create", json!({}));
    w.ok(None, "invite.state", json!({"id": i["id"]}));
    w.ok(None, "invite.revoke", json!({"id": i["id"]}));
    w.ok(None, "invite.list", json!({"limit": 2}));
    w.ok(None, "invite.list", json!({}));
    w.ok(None, "contacts.revoke", json!({"npub": carol}));
    w.ok(None, "contacts.revocation", json!({"npub": carol}));
    w.ok(None, "blocklist.add", json!({"npub": dave}));
    w.run(HOUR);
    w.ok(None, "contacts.list", json!({"limit": 1}));
    w.ok(None, "contacts.list", json!({}));
    for who in [&frank, &stranger(4)] {
        w.ok(None, "blocklist.add", json!({"npub": who}));
        w.ok(None, "search.start", json!({"npub": stranger(5)}));
    }
    w.ok(None, "blocklist.list", json!({"limit": 1}));
    w.ok(None, "search.list", json!({"limit": 1}));

    // `agents.list` is the core's; of whom an agent brought only this knows
    let agents = {
        let mut c = w.d.core.lock().expect("core");
        let all = inim_core::agents::load(c.for_owner().expect("db"), true).expect("agents");
        crate::agents::list_json(&all, &[], w.net.now / 1000, &w.d.agents)
    };
    let l = as_described("agents.list", Ok(json!({"agents": agents, "next": null})));
    w.seen
        .append(&mut answer_fields("agents.list", Some(&l.expect("agents"))));
    known.extend(["CameOfIt.group", "CameOfIt.npub"].map(str::to_owned));

    let left: Vec<&String> = known.difference(&w.seen).collect();
    assert!(left.is_empty(), "nobody has seen {left:#?}");
}

/// The id of an answer.
fn hex_of(v: &Value) -> String {
    v["id"].as_str().expect("id").to_owned()
}

// ---- calls made after the schema -----------------------------------------------------

/// Makes parameters: mostly what a method takes, with values there are here
/// (`pool`) or could be, and now and then what it does not take.
struct Maker {
    r: Rng,
    pool: Vec<String>,
    convs: Vec<String>,
    /// What there is here to do something with, by the first word of the
    /// methods that do.
    rows: BTreeMap<String, Vec<Value>>,
}

impl Maker {
    fn one_of<T: Clone>(&mut self, l: &[T]) -> T {
        l[self.r.below(l.len())].clone()
    }

    /// Text there is here, or any.
    fn text(&mut self) -> Value {
        match self.r.below(8) {
            0..=4 => {
                let k = self.r.below(self.pool.len());
                json!(self.pool[k])
            }
            5 => {
                json!(self.one_of(&["", " ", "npub1", "inim://i/", "\u{0}\u{202e}", "own", "all"]))
            }
            6 => json!("п".repeat(self.r.below(5_000))),
            _ => json!(String::from_utf8_lossy(&self.r.bytes(9))),
        }
    }

    fn value(&mut self, ty: &Ty) -> Value {
        if self.r.below(30) == 0 {
            // of another type, or none
            return self.one_of(&[
                json!(null),
                json!([]),
                json!({"a": [1]}),
                json!(-1),
                json!(1.5),
                json!(true),
                json!("x"),
            ]);
        }
        match ty {
            Ty::Num => self.one_of(&[
                json!(0),
                json!(1),
                json!(2),
                json!(600),
                json!(86_400),
                json!(u32::MAX),
                json!(i64::MAX),
                json!(u64::MAX),
            ]),
            Ty::Bool => json!(self.r.below(2) == 0),
            Ty::Word(words) if self.r.below(9) > 0 => json!(self.one_of(words)),
            Ty::Npub | Ty::Hex(_) | Ty::Str | Ty::Word(_) => {
                // one of this kind, if there is one
                let fits: Vec<String> = match ty {
                    Ty::Npub => self.those(|s| s.starts_with("npub1")),
                    Ty::Hex(n) => self.those(|s| s.len() == 2 * n && hex::decode(s).is_ok()),
                    _ => Vec::new(),
                };
                match fits.is_empty() || self.r.below(12) == 0 {
                    true => self.text(),
                    false => json!(self.one_of(&fits)),
                }
            }
            Ty::List(t) => (0..self.r.below(4)).map(|_| self.value(t)).collect(),
            Ty::Or(t) => self.value(t),
            Ty::Obj(fields) | Ty::Open(fields) => self.object(fields),
            Ty::Shape(s) => self.value(&s.ty),
            Ty::Any(all) => self.value(&all[0]),
            Ty::Free => json!(null),
        }
    }

    fn those(&self, f: impl Fn(&String) -> bool) -> Vec<String> {
        self.pool.iter().filter(|s| f(s)).cloned().collect()
    }

    fn object(&mut self, fields: &[Field]) -> Value {
        let mut o = Map::new();
        for f in fields {
            let odds = if f.must { 39 } else { 16 };
            if self.r.below(40) < odds {
                // of a text what it is good for says its name
                let like = match f.name {
                    "to" | "conv" => self.convs.clone(),
                    "uri" => self.those(|s| s.starts_with("inim://")),
                    _ => Vec::new(),
                };
                let v = match like.is_empty() || self.r.below(6) == 0 {
                    true => self.value(&f.ty),
                    false => json!(self.one_of(&like)),
                };
                o.insert(f.name.to_owned(), v);
            }
        }
        if self.r.below(20) == 0 {
            o.insert("more".to_owned(), json!(1));
        }
        Value::Object(o)
    }

    /// The parameters of a call.
    fn params(&mut self, m: &MethodSpec) -> Value {
        if self.r.below(40) == 0 {
            return self.one_of(&[json!(null), json!([]), json!(["x"]), json!(7), json!("x")]);
        }
        let mut p = self.object(m.takes);
        let rows = self.rows.get(family(m.name)).cloned().unwrap_or_default();
        if !rows.is_empty() && self.r.below(2) == 0 {
            // about something there is
            let row = self.one_of(&rows);
            for f in m.takes {
                if let Some(v) = row.get(f.name) {
                    p[f.name] = v.clone();
                }
            }
        }
        p
    }
}

/// `requests` of `requests.accept`.
fn family(method: &str) -> &str {
    method.split('.').next().unwrap_or_default()
}

/// All strings in `v`.
fn strings(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::String(s) => {
            out.insert(s.clone());
        }
        Value::Array(l) => l.iter().for_each(|v| strings(v, out)),
        Value::Object(o) => o.values().for_each(|v| strings(v, out)),
        _ => {}
    }
}

/// SF19: whatever is called, by whomever, with whatever parameters: the answer
/// is one the schema knows, nothing breaks, and the node goes on.
#[test]
fn sf19_calls_after_the_schema() {
    let mut w = World::before_much(919);
    let a = w.token_for_all("all", 600);
    let asks = [
        ("?send", "all"),
        ("?contacts.manage", ""),
        ("?invite.create", ""),
        ("?search", ""),
        ("?admin", ""),
    ];
    let asks = w.token("asks", &asks, 600);
    w.much([a, a, a]);
    let of_node = w.of_node();
    let methods: Vec<&MethodSpec> = inim_ipc::METHODS
        .iter()
        .filter(|m| of_node.contains(m.name))
        .collect();
    let bob = w.npub("bob");
    let conv = w.conversations("alice", "bob").remove(0);
    let link = w.ok(None, "link.create", json!({}));
    let mut make = Maker {
        r: Rng(919),
        pool: Vec::new(),
        convs: vec![bob.clone(), conv.clone()],
        rows: BTreeMap::new(),
    };
    let (mut good, mut codes) = (BTreeMap::new(), BTreeMap::new());
    for k in 0..2_500 {
        if k % 125 == 0 {
            // what there is at Alice's by now, by its names
            let mut all: Vec<Value> = Vec::new();
            for m in methods.iter().filter(|m| m.name.ends_with(".list")) {
                if m.name != "messages.list" {
                    let l = rows(&w.ok(None, m.name, json!({}))).clone();
                    all.extend(l.clone());
                    make.rows.insert(family(m.name).to_owned(), l);
                }
            }
            let mut l = w.messages("alice", &conv);
            all.extend(l.clone());
            l.iter_mut().for_each(|m| m["conv"] = json!(conv));
            make.rows.insert("messages".to_owned(), l);
            for who in ["dave", "erin", "frank"] {
                let i = w.of(who, "invite.create", json!({})).expect("invitation");
                all.push(i.clone());
                let its = make.rows.entry("invite".to_owned()).or_default();
                its.push(json!({"uri": i["uri"]}));
                w.of(who, "invite.accept", json!({"uri": link["uri"]})).ok();
            }
            let mut pool = BTreeSet::from([bob.clone(), conv.clone()]);
            all.iter().for_each(|v| strings(v, &mut pool));
            make.pool = pool.into_iter().collect();
            w.run(5 * MIN);
        }
        // every fourth call is one of those that nobody has made yet
        let new = methods.iter().filter(|m| !good.contains_key(m.name));
        let new: Vec<_> = new.copied().collect();
        let m = match new.is_empty() || make.r.below(4) > 0 {
            true => methods[make.r.below(methods.len())],
            false => new[make.r.below(new.len())],
        };
        let p = make.params(m);
        // somebody has to stay
        if ["contacts.revoke", "blocklist.add"].contains(&m.name) && p["npub"] == bob.as_str() {
            continue;
        }
        let by = make.one_of(&[None, Some(a), Some(asks)]);
        let r = match by {
            None => w.owner(m.name, p.clone()),
            Some(a) => w.agent(&a, m.name, p.clone()),
        };
        match &r {
            Ok(v) => {
                *good.entry(m.name).or_insert(0) += 1;
                if m.name == "invite.accept" {
                    let its = make.rows.entry("enrollment".to_owned()).or_default();
                    its.push(v.clone());
                }
            }
            Err(e) => {
                let code = e.app_code().expect("a code").to_owned();
                let broken = ["internal", "node_failed", "engine", "storage", "io"];
                assert!(!broken.contains(&&*code), "{} {p}: {e:?}", m.name);
                *codes.entry(code).or_insert(0) += 1;
            }
        }
        assert!(line(r).len() < inim_ipc::MAX_LINE);
    }
    report(&format!(
        "SF19 of 2500 calls {} were carried out, of {} of {} methods; the others heard {} kinds of errors",
        good.values().sum::<u32>(),
        good.len(),
        methods.len(),
        codes.len()
    ));
    let never: Vec<&str> = methods.iter().map(|m| m.name).collect();
    let never: Vec<&str> = never
        .into_iter()
        .filter(|m| !good.contains_key(m))
        .collect();
    // of 41 there were 34 at least, whatever the seed
    assert!(never.len() * 4 < methods.len(), "never good: {never:?}");
    assert!(codes.len() >= 3, "{codes:?}");
    // and the node goes on
    let alice = w.npub("alice");
    let last = |w: &mut World, who: &str, conv: &str| w.texts(who, conv).pop();
    w.ok(
        None,
        "send_message",
        json!({"to": bob, "text": "all is well"}),
    );
    w.run(HOUR);
    assert_eq!(last(&mut w, "bob", &alice).as_deref(), Some("all is well"));
    w.of(
        "bob",
        "send_message",
        json!({"to": alice, "text": "here too"}),
    )
    .expect("sent");
    w.run(HOUR);
    assert_eq!(last(&mut w, "alice", &conv).as_deref(), Some("here too"));
}

//! Row GF4 of docs/plans/p5-test-matrix.md (Phase 5 patch P5.6): what is the
//! matter with a conversation is found by who looks later, not only by who
//! heard the event (AC-MVP-08).

use inim_mls::cgka_traits::GroupStorage;
use inim_mls::cgka_traits::types::GroupId;
use inim_node::GroupStatus;
use inim_node::sim::{Sent, spoil_group};
use inim_wire::{Frame, FrameType};
use serde_json::{Value, json};

use crate::node_api::conversation_state;
use crate::world::{World, refusal, rows};

const MIN: u64 = 60_000;

/// `field` of the contact `npub`, as Alice's `contacts.list` has it.
fn of(w: &mut World, npub: &str, field: &str) -> Value {
    let l = w.owner("contacts.list", json!({})).expect("list");
    let c = rows(&l)
        .iter()
        .find(|c| c["npub"] == npub)
        .expect("contact");
    c[field].clone()
}

/// What the engine keeps of a group is not what it was.
fn spoil(w: &mut World, conv: &str) {
    w.away("alice");
    let o = &w.net.nodes[0].opts;
    let g = hex::decode(conv).expect("hex");
    spoil_group(&o.engine_db, &o.root, &g, false);
    w.back("alice");
}

/// Alice uses an invitation of `who`, a contact, who says yes: they have a new
/// conversation.
fn again(w: &mut World, who: &str) {
    let i = w.of(who, "invite.create", json!({})).expect("invitation");
    let p = json!({"uri": i["uri"], "again": true});
    w.owner("invite.accept", p).expect("again");
    w.run(2 * MIN);
    let alice = w.npub("alice");
    let p = json!({"id": i["id"], "npub": alice});
    w.of(who, "requests.accept", p).expect("yes");
    w.run(10 * MIN);
}

#[test]
fn gf4_who_looks_later() {
    let mut w = World::new(&["bob", "carol", "dave"], 5_604);
    w.enroll("carol");
    w.enroll("dave");
    // (Bob invites, so that he may change the group, and can help her)
    let i = w
        .of("bob", "invite.create", json!({"auto_accept": true}))
        .expect("invitation");
    w.owner("invite.accept", json!({"uri": i["uri"]}))
        .expect("request");
    w.run(2 * MIN);
    let [bob, carol, dave] = ["bob", "carol", "dave"].map(|n| w.npub(n));
    for n in [&bob, &carol, &dave] {
        assert_eq!(of(&mut w, n, "conversation_state"), "ok");
    }

    // Bob's: the engine has halted, as in V11 (it keeps that in its row), and
    // nobody helps her yet
    let conv = of(&mut w, &bob, "conversation");
    let gid = GroupId::new(hex::decode(conv.as_str().expect("group")).expect("hex"));
    let me = w.net.idx("alice");
    w.net.drop_filter = Some(Box::new(move |s: &Sent| {
        s.from == me && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::Recovery)
    }));
    let storage = &w.net.n("alice").host().storage;
    let mut row = storage.get_group(&gid).expect("group");
    row.unrecoverable = true;
    storage.put_group_keeping_roster(&row).expect("halted");
    w.away("alice");
    w.back("alice");
    w.run(2 * MIN);
    assert_eq!(of(&mut w, &bob, "conversation_state"), "forked");
    let text = json!({"to": bob, "text": "there?"});
    let r = w.owner("send_message", text.clone());
    assert_eq!(refusal(&r), ("refused", Some("group_forked")));

    // Carol's: its state cannot be read
    let conv = of(&mut w, &carol, "conversation");
    spoil(&mut w, conv.as_str().expect("group"));
    // Dave's card is of a version to come
    let conv = of(&mut w, &dave, "conversation");
    let g = hex::decode(conv.as_str().expect("group")).expect("hex");
    let card = crate::world::card_to_come(&w, "dave");
    let sent = w
        .net
        .call("dave", |n, now| n.send_app_event(&g, &card, now));
    sent.expect("card");
    w.run(2 * MIN);

    // whoever looks now finds each; also after another start, and when the
    // events have been read long ago
    for again in [false, true] {
        if again {
            w.away("alice");
            w.back("alice");
            w.run(MIN);
        }
        let state = [&bob, &carol, &dave].map(|n| of(&mut w, n, "conversation_state"));
        assert_eq!(state, ["forked", "damaged", "ok"], "again: {again}");
        let p = [&bob, &carol, &dave].map(|n| of(&mut w, n, "protocol"));
        assert_eq!((&p[0], &p[1]), (&Value::Null, &Value::Null));
        assert_eq!(p[2]["theirs"], json!([3]), "again: {again}");
    }

    // a former conversation is none of this; the new one is whole
    w.net.drop_filter = None;
    w.run(60 * MIN);
    assert_eq!(of(&mut w, &bob, "conversation_state"), "ok");
    w.owner("send_message", text).expect("sent");
    again(&mut w, "carol");
    assert_eq!(of(&mut w, &carol, "conversation_state"), "ok");
    assert_eq!(
        of(&mut w, &carol, "former").as_array().map(Vec::len),
        Some(1)
    );

    // the engine of today is never seen repairing: the word for it
    let all = [
        GroupStatus::Ok,
        GroupStatus::Recovering,
        GroupStatus::Forked,
        GroupStatus::Damaged,
    ];
    let words = all.map(conversation_state);
    assert_eq!(words, ["ok", "recovering", "forked", "damaged"]);
}

/// An agent that may not see the conversation does not hear of its state.
#[test]
fn gf4_an_agent() {
    let mut w = World::with_contacts(&["bob", "carol"], 5_605);
    let [bob, carol] = ["bob", "carol"].map(|n| w.npub(n));
    let of_bob = of(&mut w, &bob, "conversation");
    let a = w.token("bobs", &[("read", &bob)], 600);
    let l = w.agent(&a, "contacts.list", json!({})).expect("list");
    assert_eq!(rows(&l).len(), 1, "{l:#}");
    assert_eq!(rows(&l)[0]["conversation_state"], "ok");
    // Bob comes again with another device: the agent keeps the former one
    again(&mut w, "bob");
    assert_ne!(of(&mut w, &bob, "conversation"), of_bob);
    let r = w.agent(&a, "contacts.list", json!({})).expect("list");
    let r = &rows(&r)[0];
    assert_eq!(
        (&r["conversation"], &r["conversation_state"]),
        (&Value::Null, &Value::Null),
        "{r:#}"
    );
    assert_eq!(of(&mut w, &carol, "conversation_state"), "ok");
}

//! Phase 5 patch 2b: a contact's conversation, and those of before it was
//! added again (rows FC), and the events that are kept (rows EV) of
//! docs/plans/p5-test-matrix.md.
#![cfg(feature = "sim")]
mod support;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::cgka_traits::types::GroupId;
use inim_node::db::MessageRow;
use inim_node::profile::{INIM_APP_KIND, ProfileFields};
use inim_node::sim::{Rng, SimNet, kept_events};
use inim_node::{
    ChangeState, CrashPoint, DeliveryState, EventRow, InviteOptions, MakeRow, NodeError, NodeEvent,
    OpId,
};
use inim_wire::contact::{D_TAG_ROTATE, Rotate, RotateStep};
use inim_wire::{Frame, FrameType};
use support::*;

const SEC: u64 = 1_000;
const MIN: u64 = 60 * SEC;
const HOUR: u64 = 60 * MIN;
const DAY: u64 = 24 * HOUR;

const CLOSED: &str = "conversation_closed";

/// `asks` uses an invitation `whose` has just made; it is asked.
fn ask(net: &mut SimNet, asks: &str, whose: &str) -> [u8; 16] {
    let (id, uri) = net
        .call(whose, |n, now| {
            n.create_invitation(&InviteOptions::default(), now)
        })
        .expect("create_invitation");
    net.run_for(MIN).expect("run");
    net.call(asks, |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use_invitation");
    let p = net.npub(asks);
    assert!(
        run_until(net, 5 * MIN, |n| {
            let q = n.n(whose).enrollment_requests().expect("requests");
            q.iter().any(|q| q.id == id && q.npub == p)
        }),
        "{whose} is not asked"
    );
    id
}

fn agree(net: &mut SimNet, who: &str, id: &[u8; 16], whom: &str) {
    let p = net.npub(whom);
    net.call(who, |n, now| n.accept_request(id, &p, now))
        .expect("accept_request");
}

/// The conversation of the two, if both say the same one.
fn present(net: &mut SimNet, a: &str, b: &str) -> Option<Vec<u8>> {
    let (na, nb) = (net.npub(a), net.npub(b));
    let one = net.n(a).conversation_with(&nb).expect("conversation");
    let other = net.n(b).conversation_with(&na).expect("conversation");
    one.filter(|g| other.as_ref() == Some(g))
}

/// What is left of an enrollment under way (a request that was refused is
/// kept until its term ends).
fn open_ends(net: &mut SimNet, who: &str, peer: &str) -> Vec<String> {
    let mut v = loose_ends(net, who, peer);
    v.retain(|l| !l.ends_with(" rejected"));
    v
}

/// Waits for their conversation, and that nothing of an enrollment is open.
fn conversation(net: &mut SimNet, a: &str, b: &str) -> Vec<u8> {
    assert!(
        run_until(net, 10 * MIN, |n| {
            present(n, a, b).is_some()
                && open_ends(n, a, b).is_empty()
                && open_ends(n, b, a).is_empty()
        }),
        "{}",
        say_why(net, "no conversation", a, b)
    );
    present(net, a, b).expect("one")
}

/// Contacts by an invitation of `b`; their conversation.
fn befriend(net: &mut SimNet, a: &str, b: &str) -> Vec<u8> {
    let id = ask(net, a, b);
    agree(net, b, &id, a);
    conversation(net, a, b)
}

fn drop_contact(net: &mut SimNet, who: &str, whom: &str) {
    let p = net.npub(whom);
    net.call(who, |n, now| n.revoke_contact(&p, now))
        .expect("revoke_contact");
}

fn has(net: &mut SimNet, who: &str, g: &[u8], text: &str) -> bool {
    texts(net, who, g).iter().any(|(_, t)| t == text)
}

/// A text each way.
fn talks(net: &mut SimNet, a: &str, b: &str, g: &[u8], tag: &str) {
    let (ta, tb) = (format!("{tag} {a}"), format!("{tag} {b}"));
    say_now(net, a, g, &ta);
    say_now(net, b, g, &tb);
    assert!(
        run_until(net, 10 * MIN, |n| has(n, b, g, &ta) && has(n, a, g, &tb)),
        "{tag}: messages"
    );
}

fn restart(net: &mut SimNet, who: &str) {
    let i = net.idx(who);
    net.restart(i).expect("restart");
}

fn former(net: &mut SimNet, who: &str) -> Vec<Vec<u8>> {
    let all = net.n(who).former_conversations().expect("former");
    all.into_iter().map(|(g, _)| g).collect()
}

/// Whatever `who` tries in `g`, a conversation of before, is refused, and
/// nothing is left of it.
fn only_read(net: &mut SimNet, who: &str, g: &[u8], whom: &str, other: &str) {
    let (p, o) = (net.npub(whom), net.npub(other));
    let before = (rows(net, who, g), net.n(who).changes().expect("changes"));
    let app = before.0.first().map(|m| m.app_event_id.clone());
    let me = hex::encode(net.npub(who));
    let mut tries: Vec<(&str, Result<(), NodeError>)> = Vec::new();
    let t = net.now / SEC;
    tries.push((
        "text",
        net.call(who, |n, now| n.send_text(g, "still there?", t, now))
            .map(|_| ()),
    ));
    let ev = MarmotAppEvent::new(me, t, 7, vec![], "+");
    tries.push((
        "event",
        net.call(who, |n, now| n.send_app_event(g, &ev, now)),
    ));
    if let Some(app) = app {
        tries.push(("again", net.call(who, |n, now| n.send_again(g, &app, now))));
    }
    tries.push((
        "rename",
        net.call(who, |n, now| n.rename(g, "x", now)).map(|_| ()),
    ));
    tries.push((
        "remove",
        net.call(who, |n, now| n.remove(g, &[p], now)).map(|_| ()),
    ));
    tries.push((
        "invite",
        net.call(who, |n, now| n.invite(g, &[o], now)).map(|_| ()),
    ));
    for (what, r) in tries {
        assert!(
            matches!(r, Err(NodeError::Refused(CLOSED))),
            "{who}: {what}: {r:?}"
        );
    }
    let after = (rows(net, who, g), net.n(who).changes().expect("changes"));
    assert_eq!(before, after, "{who}: nothing is left of it");
}

/// How many are in `g`, as `who` has it.
fn members(net: &mut SimNet, who: &str, g: &[u8]) -> usize {
    let g = GroupId::new(g.to_vec());
    net.n(who).host().engine.members(&g).map_or(0, |m| m.len())
}

/// What `g` holds at both.
fn both(net: &mut SimNet, g: &[u8]) -> [(Vec<MessageRow>, u64); 2] {
    ["alice", "bob"].map(|who| (rows(net, who, g), epoch(net, who, g)))
}

// ------------------------------------------------------------------ FC

/// FC1: a contact added again, whoever had removed whom: one conversation
/// goes on, the same for both; those of before are read and not written to,
/// and nothing leaves in them.
#[test]
fn fc1_added_again() {
    for removed in [&["alice"][..], &["alice", "bob"]] {
        let what = format!("removed by {removed:?}");
        let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 61).expect("net");
        let (na, nb) = (net.npub("alice"), net.npub("bob"));
        befriend(&mut net, "carol", "alice");
        befriend(&mut net, "carol", "bob");
        let mut old = vec![befriend(&mut net, "alice", "bob")];
        talks(&mut net, "alice", "bob", &old[0], "first");
        let mut kept = Vec::new();
        for round in 0..2 {
            let g = old.last().expect("one").clone();
            for who in removed {
                let whom = if *who == "alice" { "bob" } else { "alice" };
                drop_contact(&mut net, who, whom);
            }
            // Until the new one begins, nothing has changed.
            for (who, p) in [("alice", nb), ("bob", na)] {
                let n = net.n(who);
                assert_eq!(n.conversation_with(&p).expect("one"), Some(g.clone()));
                assert!(!n.is_former(&g), "{what}: {who}");
            }
            let id = ask(&mut net, "alice", "bob");
            let q = net.n("bob").enrollment_requests().expect("requests");
            assert_eq!((q.len(), q[0].again), (1, removed.len() == 1), "{what}");
            assert!(!net.n("bob").is_former(&g), "{what}: only asked");
            // Bob agrees: the one so far is closed at once, at her side when
            // she hears of it; there is no other before the new group is
            // there (FC5).
            agree(&mut net, "bob", &id, "alice");
            assert!(net.n("bob").is_former(&g), "{what}");
            assert_eq!(net.n("bob").conversation_with(&na).expect("one"), None);
            only_read(&mut net, "bob", &g, "alice", "carol");
            assert!(
                run_until(&mut net, 5 * MIN, |n| n.n("alice").is_former(&g)),
                "{what}"
            );
            assert_eq!(net.n("alice").conversation_with(&nb).expect("one"), None);
            let new = conversation(&mut net, "alice", "bob");
            assert!(!old.contains(&new), "{what}: a new one");
            talks(&mut net, "alice", "bob", &new, &format!("round {round}"));
            kept.push(both(&mut net, &g));
            for who in ["alice", "bob"] {
                assert_eq!(former(&mut net, who), old, "{what}: {who}");
                restart(&mut net, who);
                assert_eq!(former(&mut net, who), old, "{what}: {who}, open again");
            }
            for g in &old {
                only_read(&mut net, "alice", g, "bob", "carol");
                only_read(&mut net, "bob", g, "alice", "carol");
            }
            old.push(new);
        }
        // A name goes to the present conversation, and so does an address;
        // for 35 days nothing moves in the others, not even their keys.
        let since = net.log.len();
        for who in ["alice", "bob"] {
            net.call(who, |n, now| {
                n.set_profile(
                    &ProfileFields {
                        name: Some(format!("{who} the second")),
                        ..ProfileFields::default()
                    },
                    now,
                )
            })
            .expect("set_profile");
        }
        net.call("alice", |n, now| n.migrate_lane(1, now))
            .expect("migrate_lane");
        net.run_for(35 * DAY).expect("run");
        for (who, of, p) in [("alice", "bob", nb), ("bob", "alice", na)] {
            let name = net.n(who).profile(&p).expect("profile").expect("one");
            assert_eq!(
                name.fields.name.as_deref(),
                Some(format!("{of} the second").as_str()),
                "{what}"
            );
        }
        for (g, k) in old.iter().zip(&kept) {
            assert_eq!(&both(&mut net, g), k, "{what}: as it was");
        }
        assert!(net.log.len() > since);
        talks(&mut net, "alice", "bob", &old[2], "after 35 days");
        // carol was never part of it
        assert!(former(&mut net, "carol").is_empty());
        for (a, b) in [("carol", "alice"), ("carol", "bob")] {
            let g = present(&mut net, a, b).expect("hers");
            talks(&mut net, a, b, &g, "as before");
        }
        assert!(net.refusals.is_empty(), "{what}: {:?}", net.refusals);
        g0(&net, "fc1");
    }
}

fn change(net: &mut SimNet, who: &str, id: OpId) -> (ChangeState, Option<String>) {
    let all = net.n(who).changes().expect("changes");
    let c = all.into_iter().find(|c| c.id == id).expect("the change");
    (c.state, c.reason)
}

fn fate(net: &mut SimNet, who: &str, g: &[u8], app: &str) -> (DeliveryState, Option<String>) {
    let d = net.n(who).deliveries(g, app).expect("deliveries");
    assert_eq!(d.len(), 1, "{d:?}");
    (d[0].state, d[0].reason.clone())
}

/// FC2: what waited in the conversation when it was closed has failed for
/// that reason, is told once, and never arrives; what of it was on its way
/// is stored if it still comes.
#[test]
fn fc2_what_waited() {
    let mut runs = 0;
    // what Bob did last: only texts; a change under way with texts behind
    // it; a change that waits behind another one
    for last in ["texts", "a change", "two changes"] {
        for restarts in [false, true] {
            let what = format!("{last}, restarted {restarts}");
            let mut net = SimNet::unpaired(&["alice", "bob"], 62).expect("net");
            let (na, nb) = (net.npub("alice"), net.npub("bob"));
            let g = befriend(&mut net, "alice", "bob");
            talks(&mut net, "alice", "bob", &g, "before");
            let first = epoch(&mut net, "alice", &g);
            // Nothing of Bob's gets to her from here on, in this
            // conversation; she removes him.
            let from = net.log.len();
            let lost = Rc::new(Cell::new(true));
            let (flag, b) = (lost.clone(), net.idx("bob"));
            net.drop_filter = Some(Box::new(move |s| flag.get() && s.from == b));
            let mut apps = vec![say_now(&mut net, "bob", &g, "on its way")];
            // (as whoever has the device Bob had before could have it say:
            // "my key is another one")
            let key = Rotate {
                seq: 9,
                step: RotateStep::NewKey { key: [5; 32] },
            };
            let ev = MarmotAppEvent::new(
                hex::encode(nb),
                net.now / SEC,
                INIM_APP_KIND,
                vec![vec!["d".into(), D_TAG_ROTATE.into()]],
                key.to_content().expect("content"),
            );
            net.call("bob", |n, now| n.send_app_event(&g, &ev, now))
                .expect("send_app_event");
            net.run_for(MIN).expect("run");
            let mut ops = Vec::new();
            if last != "texts" {
                let op = net.call("bob", |n, now| n.rename(&g, "ours", now));
                ops.push(op.expect("rename"));
            }
            if last == "two changes" {
                let op = net.call("bob", |n, now| n.rename(&g, "ours too", now));
                ops.push(op.expect("rename"));
            }
            apps.push(say_now(&mut net, "bob", &g, "one more"));
            net.run_for(MIN).expect("run");
            apps.push(say_now(&mut net, "bob", &g, "and another"));
            let late: Vec<Vec<u8>> = net.log[from..]
                .iter()
                .filter(|s| {
                    s.from == b && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::Event)
                })
                .map(|s| s.bytes.clone())
                .collect();
            assert!(!late.is_empty(), "{what}: it did leave");
            drop_contact(&mut net, "alice", "bob");
            lost.set(false);
            let id = ask(&mut net, "alice", "bob");
            for app in &apps {
                // (none yet for one that waits behind a change)
                let d = net.n("bob").deliveries(&g, app).expect("deliveries");
                let waits = [DeliveryState::Queued, DeliveryState::Sent];
                assert!(d.iter().all(|d| waits.contains(&d.state)), "{what}: {d:?}");
            }
            net.events("bob");
            agree(&mut net, "bob", &id, "alice");
            let evs = net.events("bob");
            for app in &apps {
                assert_eq!(
                    fate(&mut net, "bob", &g, app),
                    (DeliveryState::Failed, Some(CLOSED.into())),
                    "{what}"
                );
                let told = evs.iter().filter(|e| {
                    matches!(e, NodeEvent::Delivery { app_event_id, state, reason, .. }
                        if app_event_id == app && *state == DeliveryState::Failed
                            && reason.as_deref() == Some(CLOSED))
                });
                assert_eq!(told.count(), 1, "{what}: {evs:?}");
            }
            for op in &ops {
                let c = change(&mut net, "bob", *op);
                assert_eq!(c, (ChangeState::Failed, Some(CLOSED.into())), "{what}");
            }
            if restarts {
                restart(&mut net, "bob");
            }
            let new = conversation(&mut net, "alice", "bob");
            talks(&mut net, "alice", "bob", &new, "new");
            net.run_for(2 * DAY).expect("run");
            for t in ["on its way", "one more", "and another"] {
                for h in [&g, &new] {
                    assert!(!has(&mut net, "alice", h, t), "{what}: {t}");
                }
            }
            // (his copy of the group may have the name he gave it last)
            assert_eq!(epoch(&mut net, "alice", &g), first, "{what}: no change");
            assert_eq!(net.n("bob").waiting_for_test(&na), 0, "{what}");
            // What did leave comes after all, by the way that is open now:
            // she has each text once, in the conversation it was written in;
            // what is said there about a key counts for nothing.
            let (to, my) = (net.idx("alice"), net.n("alice").lane_of(&nb).expect("lane"));
            let his = net.n("bob").lane_of(&na).expect("lane");
            let dests = net.n("bob").db().local_dests().expect("dests");
            let hash = dests.iter().find(|d| d.id == his).expect("lane").hash;
            for bytes in late.iter().chain(&late) {
                net.inject_at(to, my, hash, bytes).expect("inject");
            }
            net.run_for(MIN).expect("run");
            assert!(net.n("alice").stat("rotate_not_one_to_one") > 0, "{what}");
            let there = texts(&mut net, "alice", &g);
            let n = there.iter().filter(|(_, t)| t == "on its way").count();
            assert_eq!(n, 1, "{what}: {there:?}");
            net.run_for(DAY).expect("run");
            only_read(&mut net, "alice", &g, "bob", "bob");
            talks(&mut net, "alice", "bob", &new, "still");
            g0(&net, "fc2");
            runs += 1;
        }
    }
    report(&format!(
        "FC2 what waited fails when the conversation is closed ({runs} runs)"
    ));
}

/// FC3: a crash between the closing and what follows from it, at either
/// side: closed all the same, and what waited has failed.
#[test]
fn fc3_crash_at_the_closing() {
    for (who, point, still_asked) in [
        ("bob", CrashPoint::RevokeAfterPersisted, true),
        ("bob", CrashPoint::AgainAfterOldRevoked, true),
        ("bob", CrashPoint::EnrollAfterAcceptPersisted, false),
        ("alice", CrashPoint::EnrollAfterResponseStored, false),
    ] {
        let mut net = SimNet::unpaired(&["alice", "bob"], 63).expect("net");
        let (na, nb) = (net.npub("alice"), net.npub("bob"));
        let g = befriend(&mut net, "alice", "bob");
        talks(&mut net, "alice", "bob", &g, "before");
        drop_contact(&mut net, "alice", "bob");
        let app = say_now(&mut net, "bob", &g, "waits");
        let op = net
            .call("bob", |n, now| n.rename(&g, "ours", now))
            .expect("rename");
        let id = ask(&mut net, "alice", "bob");
        net.n(who).arm_crash(point);
        let r = net.call("bob", |n, now| n.accept_request(&id, &na, now));
        if who == "bob" {
            assert!(matches!(r, Err(NodeError::Crashed(_))), "{r:?}");
        } else {
            r.expect("accept");
            let i = net.idx(who);
            assert!(run_until(&mut net, 5 * MIN, |n| !n.is_up(i)));
        }
        net.run_for(20 * SEC).expect("run");
        let i = net.idx(who);
        net.start(i).expect("start");
        // before anything else is done
        assert!(net.n(who).is_former(&g), "{point:?}");
        let p = if who == "bob" { na } else { nb };
        assert_eq!(net.n(who).conversation_with(&p).expect("one"), None);
        assert_eq!(
            fate(&mut net, "bob", &g, &app),
            (DeliveryState::Failed, Some(CLOSED.into())),
            "{point:?}"
        );
        let c = change(&mut net, "bob", op);
        assert_eq!(c, (ChangeState::Failed, Some(CLOSED.into())), "{point:?}");
        let q = net.n("bob").enrollment_requests().expect("requests");
        assert_eq!(q.len(), usize::from(still_asked), "{point:?}");
        if still_asked {
            agree(&mut net, "bob", &id, "alice");
        }
        let new = conversation(&mut net, "alice", "bob");
        assert_ne!(new, g);
        talks(&mut net, "alice", "bob", &new, "new");
        net.run_for(DAY).expect("run");
        assert!(!has(&mut net, "alice", &g, "waits"), "{point:?}");
        for who in ["alice", "bob"] {
            assert_eq!(former(&mut net, who), std::slice::from_ref(&g), "{point:?}");
        }
        g0(&net, "fc3");
    }
}

/// FC4: a group is no conversation because two are left in it, and stays
/// one to write to when the contact is added again; a conversation others
/// were invited to is a group like any other.
#[test]
fn fc4_groups_stay() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 64).expect("net");
    let (nb, nc) = (net.npub("bob"), net.npub("carol"));
    befriend(&mut net, "carol", "bob");
    befriend(&mut net, "carol", "alice");
    let one = befriend(&mut net, "alice", "bob");
    let three = found(&mut net, "alice", &["bob", "carol"], &[]);
    net.call("alice", |n, now| n.remove(&three, &[nc], now))
        .expect("remove");
    assert!(run_until(&mut net, 10 * MIN, |n| {
        groups_with(n, "bob", "alice").len() == 2 && groups_with(n, "alice", "bob").len() == 2
    }));
    assert_eq!(present(&mut net, "alice", "bob"), Some(one.clone()));

    let again = |net: &mut SimNet| {
        drop_contact(net, "alice", "bob");
        let id = ask(net, "alice", "bob");
        agree(net, "bob", &id, "alice");
        conversation(net, "alice", "bob")
    };
    let two = again(&mut net);
    for who in ["alice", "bob"] {
        assert_eq!(former(&mut net, who), std::slice::from_ref(&one), "{who}");
    }
    talks(&mut net, "alice", "bob", &three, "the group of three");
    talks(&mut net, "alice", "bob", &two, "the conversation");

    // Carol comes to the conversation: it is no conversation of the two, and
    // no closed one after they were added again.
    // (the group is Bob's, whom she had asked)
    net.call("bob", |n, now| n.invite(&two, &[nc], now))
        .expect("invite");
    assert!(run_until(&mut net, 10 * MIN, |n| {
        ["alice", "bob", "carol"]
            .iter()
            .all(|who| members(n, who, &two) == 3)
    }));
    assert_eq!(net.n("alice").conversation_with(&nb).expect("one"), None);
    let new = again(&mut net);
    assert!(new != two && new != three && new != one);
    for who in ["alice", "bob"] {
        assert_eq!(former(&mut net, who), std::slice::from_ref(&one), "{who}");
        only_read(
            &mut net,
            who,
            &one,
            if who == "bob" { "alice" } else { "bob" },
            "carol",
        );
    }
    talks(&mut net, "alice", "bob", &two, "with carol");
    assert!(run_until(&mut net, 10 * MIN, |n| {
        has(n, "carol", &two, "with carol alice") && has(n, "carol", &two, "with carol bob")
    }));
    talks(&mut net, "alice", "bob", &new, "the new one");
    g0(&net, "fc4");
}

// ------------------------------------------------------------------ EV

fn kinds(net: &mut SimNet, who: &str) -> Vec<String> {
    let all = kept_events(net.n(who));
    all.into_iter().map(|(k, _, _)| k).collect()
}

/// EV2: whatever moment a node dies at, the events of its messages are what
/// its messages are: none missing, none twice, although the application was
/// never told of some.
#[test]
fn ev2_as_the_state_after_any_crash() {
    let points = [
        CrashPoint::AfterSendBeforeFreeze,
        CrashPoint::AfterFreezeBeforeTransmit,
        CrashPoint::BetweenFragments,
        CrashPoint::AfterIngestBeforeAck,
        CrashPoint::AfterIngestBeforeStored,
        CrashPoint::AfterDeliveredBeforeConfirm,
        CrashPoint::MessageAfterStored,
        CrashPoint::MessageAfterUnreadable,
        CrashPoint::ChangeAfterStored,
    ];
    let mut hit = 0;
    for (k, point) in points.into_iter().enumerate() {
        for (j, who) in ["alice", "bob"].into_iter().enumerate() {
            let seed = 6_500 + 10 * k as u64 + j as u64;
            let mut net = SimNet::new(&["alice", "bob", "carol"], seed).expect("net");
            let g = found(&mut net, "alice", &["bob", "carol"], &[]);
            net.faults.loss = 0.1;
            let mut rng = Rng::new(seed);
            let i = net.idx(who);
            for n in 0..12 {
                if n % 3 == 0 && net.is_up(i) {
                    net.n(who).arm_crash(point);
                }
                let by = ["alice", "bob", "carol"][rng.below(3) as usize];
                if net.is_up(net.idx(by)) {
                    let t = net.now / SEC;
                    let _ = net.call(by, |x, now| x.send_text(&g, &format!("{n}"), t, now));
                }
                if n % 4 == 1 && net.is_up(net.idx("alice")) {
                    let _ = net.call("alice", |x, now| x.rename(&g, &format!("{n}"), now));
                }
                net.run_for(rng.below(20 * SEC)).expect("run");
                if !net.is_up(i) {
                    hit += 1;
                    net.start(i).expect("start");
                    let bad = net.check_events();
                    assert!(bad.is_empty(), "{point:?} at {who}: {bad:?}");
                }
            }
            net.faults.loss = 0.0;
            assert!(net.settle(2 * HOUR).expect("settle"), "{point:?} at {who}");
            g0(&net, "ev2");
        }
    }
    assert!(hit > 20, "only {hit} crashes");
    report(&format!(
        "EV2 the kept events after {hit} crashes at {} points",
        points.len()
    ));
}

/// EV4 (AC-T-30): a request that is refused leaves none of its events, nor
/// does one that another of the same person took the place of.
#[test]
fn ev4_refused_leaves_nothing() {
    // the events that name her, and those of requests
    let of_her = |net: &mut SimNet| {
        let her = format!("{:?}", net.npub("alice"));
        kept_events(net.n("bob"))
            .iter()
            .filter(|(k, _, b)| k == "EnrollRequest" || b.iter().any(|x| x.contains(&her)))
            .count()
    };
    for block in [false, true] {
        let mut net = SimNet::unpaired(&["alice", "bob"], 66).expect("net");
        let (na, nb) = (net.npub("alice"), net.npub("bob"));
        let refuse = |net: &mut SimNet, id: &[u8; 16]| {
            net.call("bob", |n, now| {
                if block {
                    n.block(&na, now)?;
                    n.unblock(&na, now)
                } else {
                    n.reject_request(id, &na, now)
                }
            })
            .expect("refuse");
        };
        // her requests she gives up herself: she may ask by another
        let give_up = |net: &mut SimNet| {
            net.call("alice", |n, now| {
                n.block(&nb, now)?;
                n.unblock(&nb, now)
            })
            .expect("give up");
        };
        let id = ask(&mut net, "alice", "bob");
        assert_eq!(of_her(&mut net), 1);
        refuse(&mut net, &id);
        assert_eq!(of_her(&mut net), 0, "block {block}");
        restart(&mut net, "bob");
        assert_eq!(of_her(&mut net), 0, "block {block}");
        give_up(&mut net);

        // Of a contact that asks to be added again, by one invitation and
        // then by another.
        befriend(&mut net, "alice", "bob");
        drop_contact(&mut net, "alice", "bob");
        net.run_for(MIN).expect("run");
        let before = of_her(&mut net);
        ask(&mut net, "alice", "bob");
        assert_eq!(of_her(&mut net), before + 1);
        give_up(&mut net);
        let id = ask(&mut net, "alice", "bob");
        assert_eq!(of_her(&mut net), before + 1, "in the place of the first");
        refuse(&mut net, &id);
        if !block {
            assert_eq!(of_her(&mut net), before, "none of either");
        }
        // (a contact that is blocked is one whose access ends: that is told)
        let asked = kinds(&mut net, "bob");
        let asked = asked.iter().filter(|k| *k == "EnrollRequest").count();
        assert_eq!(asked, 1, "only the one accepted, block {block}");
    }
}

/// EV5: without a function that makes the rows none is kept, nor what it
/// makes none of; the application is told all the same.
#[test]
fn ev5_kept_only_as_asked() {
    let nothing: MakeRow = Arc::new(|_| None);
    let messages: MakeRow = Arc::new(|ev| match ev {
        NodeEvent::Message {
            group,
            app_event_id,
            ..
        } => Some(EventRow {
            kind: "message".into(),
            conversation: Some(group.clone()),
            body: format!("[{app_event_id:?}]"),
        }),
        _ => None,
    });
    for (row, keeps) in [(None, 0), (Some(nothing), 0), (Some(messages), 2)] {
        let mut net = SimNet::new(&["alice", "bob"], 67).expect("net");
        let g = found(&mut net, "alice", &["bob"], &[]);
        let i = net.idx("bob");
        net.crash(i);
        net.nodes[i].opts.event_row = row;
        net.nodes[i].keeps_all = false;
        net.start(i).expect("start");
        net.events("bob");
        let before = kept_events(net.n("bob"));
        talks(&mut net, "alice", "bob", &g, "one");
        let apps = ["two", "three"].map(|t| say_now(&mut net, "alice", &g, t));
        assert!(net.settle(HOUR).expect("settle"));
        let told = net.events("bob");
        let came = told.iter().filter(
            |e| matches!(e, NodeEvent::Message { app_event_id, .. } if apps.contains(app_event_id)),
        );
        assert_eq!(came.count(), 2, "{told:?}");
        let new = kept_events(net.n("bob")).split_off(before.len());
        assert!(
            new.iter()
                .all(|(k, h, _)| k == "message" && h.as_ref() == Some(&g))
        );
        let kept = new.iter().filter(|(_, _, b)| apps.contains(&b[0]));
        assert_eq!(kept.count(), keeps, "{new:?}");
    }
}

/// EV6: INIM's own payloads are no messages for the application.
#[test]
fn ev6_own_payloads_are_silent() {
    let mut net = SimNet::new(&["alice", "bob"], 68).expect("net");
    let g = found(&mut net, "alice", &["bob"], &[]);
    net.events("bob");
    let before = kinds(&mut net, "bob")
        .iter()
        .filter(|k| *k == "Message")
        .count();
    net.call("alice", |n, now| {
        n.set_profile(
            &ProfileFields {
                name: Some("Alice".into()),
                ..ProfileFields::default()
            },
            now,
        )
    })
    .expect("set_profile");
    net.run_for(10 * MIN).expect("run");
    let theirs = rows(&mut net, "bob", &g);
    assert!(theirs.iter().any(|m| m.kind == INIM_APP_KIND), "it came");
    let told = net.events("bob");
    assert!(
        !told.iter().any(|e| matches!(e, NodeEvent::Message { .. })),
        "{told:?}"
    );
    assert_eq!(
        kinds(&mut net, "bob")
            .iter()
            .filter(|k| *k == "Message")
            .count(),
        before
    );
    g0(&net, "ev6");
}

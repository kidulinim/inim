//! Phase 5 patch P5.4, sync (rows SY of docs/plans/p5-test-matrix.md).
#![cfg(feature = "sim")]
mod support;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_node::db::{Direction, MessageState};
use inim_node::profile::{BLANK_D_TAG, INIM_APP_KIND};
use inim_node::sim::{Faults, Partition, Rng, SimNet};
use inim_node::{DeliveryState, InviteOptions, NodeEvent, RiftKind, SYNC_PER_MIN};
use inim_wire::{
    AckBody, AckLevel, EventBody, EventKind, Frame, FrameType, OfferState, OfferStateBody, SyncAsk,
    SyncFrom, SyncOutcome, SyncReq, SyncResp, frame_id_of, group_message_id,
};
use support::*;

const SEC: u64 = 1_000;
const MIN: u64 = 60_000;
const HOUR: u64 = 60 * MIN;
const DAY: u64 = 24 * HOUR;

fn group_of(names: &[&str], admins: &[&str], seed: u64) -> (SimNet, Vec<u8>) {
    let mut net = SimNet::new(names, seed).expect("net");
    let g = found(&mut net, names[0], &names[1..], admins);
    net.run_for(10 * MIN).expect("run");
    assert!(net.settle(HOUR).expect("settle"));
    (net, g)
}

fn off(net: &mut SimNet, who: &[&str]) {
    for w in who {
        let i = net.idx(w);
        net.crash(i);
    }
}

fn on(net: &mut SimNet, who: &[&str]) {
    for w in who {
        let i = net.idx(w);
        net.start(i).expect("start");
    }
}

fn apart(net: &mut SimNet, side: &[&str], ms: u64) {
    let side = side.iter().map(|w| net.idx(w)).collect();
    net.partitions.push(Partition {
        from_ms: net.now,
        until_ms: net.now + ms,
        side,
    });
}

fn rename(net: &mut SimNet, who: &str, g: &[u8], name: &str) {
    net.call(who, |n, now| n.rename(g, name, now))
        .expect("rename");
}

fn read(net: &mut SimNet, name: &str, g: &[u8]) -> Vec<String> {
    texts(net, name, g).into_iter().map(|(_, t)| t).collect()
}

/// SY1: Alice writes, changes the group and writes on; Bob has it all; she is
/// gone for good; Carol, who was away, gets all of it from Bob, in the order
/// in which it can be read.
#[test]
fn sy1_the_author_is_gone() {
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice"], 54_010);
    off(&mut net, &["carol"]);
    let mut want = Vec::new();
    for e in 0..9 {
        for k in 0..3 {
            let t = format!("e{e} m{k}");
            say_now(&mut net, "alice", &g, &t);
            want.push(t);
            net.run_for(2 * SEC).expect("run");
        }
        rename(&mut net, "alice", &g, &format!("name {e}"));
        net.run_for(30 * SEC).expect("run");
    }
    net.run_for(MIN).expect("run");
    assert_eq!(read(&mut net, "bob", &g), want);
    let there = epoch(&mut net, "bob", &g);
    off(&mut net, &["alice"]);
    net.run_for(HOUR).expect("run");
    let t = net.now;
    on(&mut net, &["carol"]);
    let ok = run_until(&mut net, HOUR, |net| {
        read(net, "carol", &g).len() >= want.len()
    });
    report(&format!(
        "SY1 {ok}: {} of {} texts over 9 changes from another member in {} s; stats {:?}",
        read(&mut net, "carol", &g).len(),
        want.len(),
        (net.now - t) / 1000,
        net.n("carol").stats(),
    ));
    assert!(ok);
    net.run_for(10 * MIN).expect("run");
    assert_eq!(read(&mut net, "carol", &g), want, "in order");
    assert_eq!(epoch(&mut net, "carol", &g), there);
    assert_snapshots_equal(&mut net, &["bob", "carol"], &g);
    g0(&net, "SY1");
}

/// SY2: Dave writes on a branch nobody keeps, and is removed on the other.
/// He learns of it, and what he wrote is not said to be on its way for ever.
#[test]
fn sy2_a_removed_member_learns_of_it() {
    let names = ["alice", "bob", "carol", "dave"];
    let (mut net, g) = group_of(&names, &["alice", "dave"], 54_020);
    let dave = net.npub("dave");
    apart(&mut net, &["dave"], 20 * MIN);
    net.call("alice", |n, now| n.remove(&g, &[dave], now))
        .expect("remove");
    rename(&mut net, "dave", &g, "by dave");
    let id = say_now(&mut net, "dave", &g, "to nobody");
    net.run_for(MIN).expect("run");
    for k in 0..2 {
        rename(&mut net, "alice", &g, &format!("later {k}"));
        net.run_for(MIN).expect("run");
    }
    // the one who removed him is gone when he is back
    off(&mut net, &["alice"]);
    net.run_for(20 * MIN).expect("run");
    let t = net.now;
    // what he sees of the other branch is one change, as long as his own: his
    // copy has no reason to follow, and he is told what the others say
    let bob_and_carol = ["bob", "carol"].map(|w| net.npub(w));
    let out = run_until(&mut net, 2 * HOUR, |net| {
        let r = net.n("dave").rifts(&g).expect("rifts");
        bob_and_carol.iter().all(|n| {
            r.iter()
                .any(|r| r.npub == *n && r.kind == RiftKind::Removed)
        })
    });
    let f = net.n("dave").deliveries(&g, &id).expect("deliveries");
    report(&format!(
        "SY2 {out}: dave knows after {} s; his text: {:?}; stats {:?}",
        (net.now - t) / 1000,
        f.iter()
            .map(|d| (d.state, d.reason.clone()))
            .collect::<Vec<_>>(),
        net.n("dave").stats(),
    ));
    assert!(out);
    for d in f.iter().filter(|d| bob_and_carol.contains(&d.npub)) {
        assert_eq!(d.state, DeliveryState::Failed);
        assert_eq!(d.reason.as_deref(), Some("not_a_member"));
    }
    // what he writes next is not left hanging either
    let id = say_now(&mut net, "dave", &g, "anybody?");
    net.run_for(MIN).expect("run");
    let f = net.n("dave").deliveries(&g, &id).expect("deliveries");
    for d in f.iter().filter(|d| bob_and_carol.contains(&d.npub)) {
        assert_eq!(d.reason.as_deref(), Some("not_a_member"));
    }
    for who in ["bob", "carol"] {
        assert!(net.n(who).stat("sync_served") > 0 || net.n(who).stat("sync_answered") > 0);
    }
}

/// The frames of messages and changes from `from` to `to` are lost for `ms`;
/// everything else passes.
fn no_events(net: &mut SimNet, from: &[&str], to: &[&str], ms: u64) {
    let from: BTreeSet<usize> = from.iter().map(|w| net.idx(w)).collect();
    let to: BTreeSet<usize> = to.iter().map(|w| net.idx(w)).collect();
    let until = net.now + ms;
    net.drop_filter = Some(Box::new(move |s| {
        s.at < until
            && from.contains(&s.from)
            && s.to.is_some_and(|t| to.contains(&t))
            && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::Event)
    }));
}

/// SY1: each of two has one that the other has not, of the same epoch: as many,
/// but others.
#[test]
fn sy1_as_many_but_others() {
    let (mut net, g) = group_of(&["alice", "bob", "carol", "dave"], &["alice"], 54_013);
    let [a, b, c, d] = ["alice", "bob", "carol", "dave"].map(|n| net.idx(n));
    net.drop_filter = Some(Box::new(move |s| {
        (s.from == a && s.to == Some(d)) || (s.from == b && s.to == Some(c))
    }));
    say_now(&mut net, "alice", &g, "one");
    say_now(&mut net, "bob", &g, "other");
    net.run_for(10 * SEC).expect("run");
    off(&mut net, &["alice", "bob"]);
    let ok = run_until(&mut net, HOUR, |net| {
        ["carol", "dave"]
            .iter()
            .all(|w| read(net, w, &g).len() == 2)
    });
    assert!(ok);
}

/// SY2: Dave was removed on a branch that is about to lose. Whoever he asks
/// first has not seen the other one yet and says that he is out: that is not
/// told, for he is not.
#[test]
fn sy2_not_told_too_soon() {
    let names = ["alice", "bob", "carol", "dave"];
    let (mut net, g) = group_of(&names, &["alice", "carol"], 54_022);
    let dave = net.npub("dave");
    apart(&mut net, &["alice", "bob"], 10 * MIN);
    net.call("alice", |n, now| n.remove(&g, &[dave], now))
        .expect("remove");
    for k in 0..3 {
        rename(&mut net, "carol", &g, &format!("c{k}"));
        net.run_for(MIN).expect("run");
    }
    say_now(&mut net, "dave", &g, "still here");
    net.run_for(7 * MIN).expect("run");
    // (what got lost comes with the next try or the one after it, up to two
    // minutes later. Longer than five minutes of the same answer is what one
    // is told of)
    no_events(&mut net, &["carol", "dave"], &["alice", "bob"], 2 * MIN);
    for w in names {
        net.events(w);
    }
    net.run_for(HOUR).expect("run");
    // (Alice's removal is made again on the branch that won)
    let first = net.n("dave").stat("sync_wanted");
    let told: Vec<_> = net
        .events("dave")
        .into_iter()
        .filter(|e| matches!(e, NodeEvent::GroupRift { .. }))
        .collect();
    report(&format!(
        "SY2 out on a branch that loses: asked {} times, took {first} frames, told of {} rifts",
        net.n("dave").stat("sync_asked"),
        told.len()
    ));
    assert!(told.is_empty(), "{told:?}");
}

/// SY2: Dave was invited, and his invitation does not get through for twenty
/// minutes. He cannot tell anything of the group, and that is no word of the
/// one who asks being out of it, neither for Alice, who invited him, nor for
/// Carol, who is alone with him after that.
#[test]
fn sy2_not_there_yet() {
    for (asks, gone, seed) in [("alice", "carol", 54_023), ("carol", "alice", 54_024)] {
        let mut net = SimNet::new(&["alice", "carol", "dave"], seed).expect("net");
        let g = found(&mut net, "alice", &["carol"], &["alice"]);
        net.run_for(10 * MIN).expect("run");
        let dave = net.npub("dave");
        // (an invitation is the only thing of that size that goes to him)
        let (d, until) = (net.idx("dave"), net.now + 20 * MIN);
        net.drop_filter = Some(Box::new(move |s| {
            s.at < until && s.to == Some(d) && s.bytes.len() > 1_000
        }));
        net.call("alice", |n, now| n.invite(&g, &[dave], now))
            .expect("invite");
        net.run_for(5 * SEC).expect("run");
        // (what somebody else writes is what makes one compare)
        say_now(&mut net, gone, &g, "off now");
        net.run_for(5 * SEC).expect("run");
        off(&mut net, &[gone]);
        let id = say_now(&mut net, asks, &g, "for dave too");
        if asks == "alice" {
            // (her invitation is still on its way after a start)
            off(&mut net, &[asks]);
            on(&mut net, &[asks]);
        }
        net.run_for(19 * MIN).expect("run");
        let n = net.n(asks);
        assert!(n.stat("sync_cannot_tell") >= 1, "this tests nothing");
        assert!(n.rifts(&g).expect("rifts").is_empty(), "{asks}");
        let at = |net: &mut SimNet| {
            let all = net.n(asks).deliveries(&g, &id).expect("deliveries");
            all.into_iter()
                .find(|d| d.npub == dave)
                .map(|d| (d.state, d.reason))
        };
        let waits = at(&mut net).expect("dave is one of them");
        assert!(waits.0 != DeliveryState::Failed, "{asks}: {waits:?}");
        on(&mut net, &[gone]);
        net.run_for(HOUR).expect("run");
        assert_snapshots_equal(&mut net, &["alice", "carol", "dave"], &g);
        let got = read(&mut net, "dave", &g);
        assert!(got.contains(&"for dave too".to_owned()), "{asks}: {got:?}");
        assert_eq!(at(&mut net), Some((DeliveryState::Delivered, None)));
        assert!(
            !net.events(asks)
                .iter()
                .any(|e| matches!(e, NodeEvent::GroupRift { .. })),
            "{asks} was told"
        );
    }
}

/// SY13: whoever has no copy of the group yet, or none with me in it,
/// says that it cannot tell, and nobody takes that for the word that it was
/// removed.
#[test]
fn sy13_who_cannot_tell() {
    let names = ["alice", "bob", "carol", "dave"];
    let told = |net: &mut SimNet, who: &str| -> usize {
        let e = net.events(who);
        e.iter()
            .filter(|e| matches!(e, NodeEvent::GroupRift { .. }))
            .count()
    };
    // Dave is invited, the change is there, and Alice goes before she could
    // bring him the invitation
    let mut net = SimNet::new(&names, 54_130).expect("net");
    let g = found(&mut net, "alice", &["bob", "carol"], &["alice"]);
    let dave = net.npub("dave");
    net.run_for(10 * MIN).expect("run");
    let (ai, di) = (net.idx("alice"), net.idx("dave"));
    net.drop_filter = Some(Box::new(move |s| {
        s.from == ai
            && s.to == Some(di)
            && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::Event)
    }));
    net.call("alice", |n, now| n.invite(&g, &[dave], now))
        .expect("invite");
    net.run_for(MIN).expect("run");
    off(&mut net, &["alice"]);
    net.drop_filter = None;
    let id = say_now(&mut net, "carol", &g, "for dave too");
    net.run_for(20 * MIN).expect("run");
    say_now(&mut net, "bob", &g, "and this");
    net.run_for(3 * HOUR).expect("run");
    let asked = net.n("dave").stat("sync_not_known_here");
    assert!(asked >= 2, "this tests nothing: {asked}");
    assert_eq!(net.n("dave").stat("sync_stranger"), 0);
    for w in ["bob", "carol"] {
        assert_eq!(told(&mut net, w), 0, "{w}");
    }
    let state = |net: &mut SimNet, who: &str, of: &str, id: &str| {
        let p = net.npub(of);
        let all = net.n(who).deliveries(&g, id).expect("deliveries");
        all.into_iter().find(|d| d.npub == p).expect("one").state
    };
    assert_ne!(state(&mut net, "carol", "dave", &id), DeliveryState::Failed);
    on(&mut net, &["alice"]);
    net.run_for(HOUR).expect("run");
    assert_snapshots_equal(&mut net, &names, &g);
    // (each as its author sends it to him)
    let mut got = read(&mut net, "dave", &g);
    got.sort();
    assert_eq!(got, ["and this", "for dave too"]);

    // Dave joined while Bob was away, and Alice goes before he is back
    let mut net = SimNet::new(&names, 54_131).expect("net");
    let g = found(&mut net, "alice", &["bob", "carol"], &["alice"]);
    net.run_for(10 * MIN).expect("run");
    off(&mut net, &["bob"]);
    net.call("alice", |n, now| n.invite(&g, &[dave], now))
        .expect("invite");
    net.run_for(10 * MIN).expect("run");
    off(&mut net, &["alice", "carol"]);
    let id = say_now(&mut net, "dave", &g, "hello");
    on(&mut net, &["bob"]);
    net.run_for(20 * MIN).expect("run");
    say_now(&mut net, "dave", &g, "anybody?");
    net.run_for(3 * HOUR).expect("run");
    let too = net.n("bob").stat("sync_not_known_here");
    assert!(too >= 1, "this tests nothing");
    assert_eq!(told(&mut net, "dave"), 0);
    let g2 = g.clone();
    let p = net.npub("bob");
    let all = net.n("dave").deliveries(&g2, &id).expect("deliveries");
    assert!(
        all.iter()
            .any(|d| d.npub == p && d.state != DeliveryState::Failed),
        "{all:?}"
    );
    on(&mut net, &["alice"]);
    net.run_for(HOUR).expect("run");
    assert_eq!(read(&mut net, "bob", &g), ["hello", "anybody?"]);
    report(&format!(
        "SY13 invited and not joined yet, asked {asked} times in three hours; one who has not the change that added a member, asked {too} times: nobody is told that it was removed, no text has failed, and each arrives when the one with the change is back"
    ));
}

/// SY3: two sides that both went further than the engine goes back never
/// meet (p5-results, P5.2, finding 1). Both are told; an admin of the longer
/// side brings the others back, if they agree; and what they wrote in the
/// meantime is there for all.
#[test]
fn sy3_a_split_and_the_way_back() {
    let names = ["alice", "bob", "carol", "dave"];
    let (mut net, g) = group_of(&names, &["alice", "carol"], 54_030);
    let before = say_now(&mut net, "carol", &g, "before");
    net.run_for(10 * MIN).expect("run");
    apart(&mut net, &["alice", "bob"], 2 * HOUR);
    for k in 0..8 {
        rename(&mut net, "alice", &g, &format!("a{k}"));
        if k < 7 {
            rename(&mut net, "carol", &g, &format!("c{k}"));
        }
        net.run_for(MIN).expect("run");
    }
    say_now(&mut net, "bob", &g, "on the one side");
    say_now(&mut net, "dave", &g, "on the other");
    net.run_for(MIN).expect("run");
    let there = names.map(|w| epoch(&mut net, w, &g));
    for w in names {
        net.events(w);
    }
    net.run_for(4 * HOUR).expect("run");
    assert_eq!(names.map(|w| epoch(&mut net, w, &g)), there, "for good");
    let npubs = names.map(|w| net.npub(w));
    for (k, w) in names.iter().enumerate() {
        let r = net.n(w).rifts(&g).expect("rifts");
        report(&format!("SY3 {w} in {}: {r:?}", there[k]));
        assert!(!r.is_empty(), "{w}");
        for r in &r {
            assert_eq!(r.kind, RiftKind::Split);
            assert_eq!(r.leads, k < 2);
            assert_eq!(
                npubs.iter().position(|n| *n == r.npub).map(|o| o < 2),
                Some(k >= 2)
            );
        }
        let told = net
            .events(w)
            .iter()
            .filter(|e| matches!(e, NodeEvent::GroupRift { .. }))
            .count();
        assert_eq!(told, r.len(), "{w} is told once of each");
    }
    let [alice, _, carol, dave] = npubs;
    let no = net.call("carol", |n, now| n.bring_back(&g, alice, now));
    assert!(no.is_err(), "the shorter side does not");
    for who in [carol, dave] {
        net.call("alice", |n, now| n.bring_back(&g, who, now))
            .expect("bring back");
    }
    net.run_for(20 * MIN).expect("run");
    for w in ["carol", "dave"] {
        let offers = net.n(w).rejoin_offers(&g).expect("offers");
        assert_eq!(offers.len(), 1, "{w}: {offers:?}");
        let id = offers[0].welcome_id.clone();
        net.call(w, |n, now| n.confirm_rejoin(&g, &id, now))
            .expect("rejoin");
        net.run_for(MIN).expect("run");
        for e in net.events(w) {
            if let NodeEvent::MessageInvalidated { app_event_id, .. } = e {
                assert_ne!(app_event_id, before, "{w}: that was before they parted");
            }
        }
    }
    net.run_for(HOUR).expect("run");
    assert_snapshots_equal(&mut net, &names, &g);
    // (each reads what others wrote; what was said on the longer side while
    // they were not on it, the two who came back cannot read)
    let want: [&[&str]; 4] = [
        &["before", "on the one side", "on the other"],
        &["before", "on the other"],
        &["on the other"],
        &["before"],
    ];
    for (w, want) in names.iter().zip(want) {
        let got = read(&mut net, w, &g);
        report(&format!("SY3 {w} reads {got:?}"));
        assert!(net.n(w).rifts(&g).expect("rifts").is_empty(), "{w}");
        assert_eq!(
            got.iter().map(String::as_str).collect::<BTreeSet<_>>(),
            want.iter().copied().collect(),
            "{w}"
        );
    }
}

/// SY3: whoever came back says nothing, and asks nobody: the others see for
/// themselves that it is over.
#[test]
fn sy3_back_without_a_word() {
    let names = ["alice", "bob", "carol", "dave"];
    let (mut net, g) = group_of(&names, &["alice", "carol"], 54_037);
    apart(&mut net, &["alice", "bob"], 2 * HOUR);
    for k in 0..8 {
        rename(&mut net, "alice", &g, &format!("a{k}"));
        if k < 7 {
            rename(&mut net, "carol", &g, &format!("c{k}"));
        }
        net.run_for(MIN).expect("run");
    }
    net.run_for(4 * HOUR).expect("run");
    let back = [net.npub("carol"), net.npub("dave")];
    for who in back {
        net.call("alice", |n, now| n.bring_back(&g, who, now))
            .expect("bring back");
    }
    // (something new, so that bob compares with all of them)
    net.run_for(10 * MIN).expect("run");
    say_now(&mut net, "alice", &g, "they may come back");
    net.run_for(20 * MIN).expect("run");
    let listed = |net: &mut SimNet| ["alice", "bob"].map(|w| net.n(w).rifts(&g).expect("r").len());
    // (their copies are what they were until they agree)
    let before = listed(&mut net);
    assert!(before[1] > 0, "{before:?}");
    for w in ["carol", "dave"] {
        let id = net.n(w).rejoin_offers(&g).expect("offers")[0]
            .welcome_id
            .clone();
        net.call(w, |n, now| {
            n.no_sync_for_test();
            n.confirm_rejoin(&g, &id, now)
        })
        .expect("rejoin");
    }
    net.events("bob");
    let t = net.now;
    let over = run_until(&mut net, 2 * HOUR, |net| listed(net) == [0, 0]);
    let took = (net.now - t) / MIN;
    let told = net
        .events("bob")
        .iter()
        .filter(|e| matches!(e, NodeEvent::GroupMended { .. }))
        .count();
    report(&format!(
        "SY3 back without a word: bob lists nobody after {took} min, and was told so {told} times"
    ));
    assert!(over && told == before[1], "{:?} {told}", listed(&mut net));
    assert!(took <= 45, "{took} min");
}

/// SY1: she was there all the time, and nothing tells her that she missed
/// something: Bob, who got it, compares with her, and she sees in his question
/// that he has more.
#[test]
fn sy1_missed_without_knowing() {
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice"], 54_012);
    let (a, c) = (net.idx("alice"), net.idx("carol"));
    net.drop_filter = Some(Box::new(move |s| s.from == a && s.to == Some(c)));
    say_now(&mut net, "alice", &g, "to both");
    rename(&mut net, "alice", &g, "by alice");
    net.run_for(10 * SEC).expect("run");
    off(&mut net, &["alice"]);
    let t = net.now;
    let ok = run_until(&mut net, HOUR, |net| !read(net, "carol", &g).is_empty());
    let took = (net.now - t) / 1000;
    report(&format!(
        "SY1 missed by one who was there: {ok}, she has it {took} s after bob"
    ));
    assert!(ok && took <= 300, "{took}");
    net.run_for(MIN).expect("run");
    assert_snapshots_equal(&mut net, &["bob", "carol"], &g);
}

/// SY2b: the same with nothing on the other branch but what he wrote: his copy
/// takes the removal as soon as it gets it, from somebody who did not make it.
#[test]
fn sy2_removed_while_away() {
    let names = ["alice", "bob", "carol", "dave"];
    let (mut net, g) = group_of(&names, &["alice"], 54_021);
    let dave = net.npub("dave");
    off(&mut net, &["dave"]);
    say_now(&mut net, "bob", &g, "he may read this");
    net.run_for(MIN).expect("run");
    net.call("alice", |n, now| n.remove(&g, &[dave], now))
        .expect("remove");
    net.run_for(MIN).expect("run");
    say_now(&mut net, "carol", &g, "and not this");
    rename(&mut net, "alice", &g, "without him");
    net.run_for(MIN).expect("run");
    off(&mut net, &["alice", "bob"]);
    let t = net.now;
    on(&mut net, &["dave"]);
    let out = run_until(&mut net, HOUR, |net| {
        net.events("dave")
            .iter()
            .any(|e| matches!(e, NodeEvent::GroupEnded { .. }))
    });
    report(&format!(
        "SY2 {out}: removed while he was away, dave knows after {} s from carol; he reads {:?}",
        (net.now - t) / 1000,
        read(&mut net, "dave", &g)
    ));
    assert!(out);
    assert_eq!(read(&mut net, "dave", &g), ["he may read this"]);
    net.run_for(HOUR).expect("run");
    assert_eq!(net.n("carol").stat("sync_served"), 2, "no more than that");
    // nor if he asks for the rest by its ids
    let left = net.n("carol").db().left_at(&g, &dave).expect("left");
    let ids: Vec<[u8; 16]> = net
        .n("carol")
        .db()
        .log_from(&g, left.expect("known"))
        .expect("log")
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids.len(), 2, "a text and a change without him");
    let ask = SyncReq {
        group: g.clone(),
        ask: SyncAsk::Send(ids),
    };
    let f = Frame::new(FrameType::SyncReq, [9; 16], ask.encode().expect("body"));
    let (carol, bytes) = (net.npub("carol"), f.encode().expect("frame"));
    net.call("dave", |n, _| {
        assert!(n.emit_raw_for_test(&carol, bytes));
        Ok(())
    })
    .expect("send");
    net.run_for(MIN).expect("run");
    assert_eq!(net.n("carol").stat("sync_served"), 2);
    assert!(net.settle(MIN).expect("settle"));
}

/// SY4: a withdrawn message is not passed on by those who have it.
#[test]
fn sy4_withdrawn_is_not_passed_on() {
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice"], 54_040);
    off(&mut net, &["carol"]);
    let id = say_now(&mut net, "alice", &g, "not for carol");
    say_now(&mut net, "alice", &g, "for all");
    net.run_for(20 * SEC).expect("run");
    let w = net
        .call("alice", |n, now| n.cancel_message(&g, &id, now))
        .expect("cancel");
    assert_eq!((w.gone, w.has.len()), (false, 1));
    net.run_for(MIN).expect("run");
    // the same, the group having moved on: said in the new epoch
    let late = say_now(&mut net, "alice", &g, "nor this");
    say_now(&mut net, "alice", &g, "this too");
    net.run_for(20 * SEC).expect("run");
    rename(&mut net, "alice", &g, "later");
    net.run_for(20 * SEC).expect("run");
    net.call("alice", |n, now| n.cancel_message(&g, &late, now))
        .expect("cancel");
    net.run_for(MIN).expect("run");
    off(&mut net, &["alice"]);
    on(&mut net, &["carol"]);
    net.run_for(HOUR).expect("run");
    assert_eq!(read(&mut net, "carol", &g), ["for all", "this too"]);
    assert_eq!(read(&mut net, "bob", &g).len(), 4, "he keeps them");
}

/// SY1: what the author said of it is as true as before: when she is back,
/// each text is delivered at once, none is made again, none is read twice.
#[test]
fn sy1_the_author_comes_back() {
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice"], 54_011);
    off(&mut net, &["carol"]);
    let mut ids = Vec::new();
    for e in 0..3 {
        for k in 0..4 {
            ids.push(say_now(&mut net, "alice", &g, &format!("e{e} m{k}")));
            net.run_for(2 * SEC).expect("run");
        }
        rename(&mut net, "alice", &g, &format!("name {e}"));
        net.run_for(30 * SEC).expect("run");
    }
    off(&mut net, &["alice"]);
    // what he keeps for others he has after a start, too
    let b = net.idx("bob");
    net.restart(b).expect("restart");
    let c = net.idx("carol");
    net.start(c).expect("start");
    // and she stops in the middle of it, twice
    let mut stops = 0;
    for _ in 0..600 {
        net.run_for(SEC).expect("run");
        let n = read(&mut net, "carol", &g).len();
        if n < ids.len() && n > 5 * stops {
            net.restart(c).expect("restart");
            stops += 1;
        }
    }
    assert!(stops > 0, "this tests nothing");
    assert_eq!(read(&mut net, "carol", &g).len(), ids.len());
    net.events("alice");
    on(&mut net, &["alice"]);
    net.run_for(10 * MIN).expect("run");
    let (carol, bob) = (net.npub("carol"), net.npub("bob"));
    for id in &ids {
        for d in net.n("alice").deliveries(&g, id).expect("deliveries") {
            assert_eq!(d.state, DeliveryState::Delivered);
            assert!(d.npub == carol || d.npub == bob);
        }
    }
    assert_eq!(net.n("alice").stat("encrypted_again"), 0);
    let told = net
        .events("carol")
        .iter()
        .filter(|e| matches!(e, NodeEvent::Message { kind: 9, .. }))
        .count();
    assert_eq!(told, ids.len(), "of each once");
    assert!(net.settle(HOUR).expect("settle"));
    report(&format!(
        "SY1 {} texts from bob after his start, carol stopped {stops} times meanwhile; alice, back, sees each delivered once",
        ids.len()
    ));
}

/// SY3: brought back, she is a change behind for a while. She is on the way of
/// the others, and that is what counts: the split is over for them.
#[test]
fn sy3_back_and_behind() {
    let names = ["alice", "bob", "carol", "dave"];
    let (mut net, g) = group_of(&names, &["alice", "carol"], 54_039);
    let carol = net.npub("carol");
    apart(&mut net, &["alice", "bob"], HOUR);
    for k in 0..8 {
        rename(&mut net, "alice", &g, &format!("a{k}"));
        if k < 7 {
            rename(&mut net, "carol", &g, &format!("c{k}"));
        }
        net.run_for(MIN).expect("run");
    }
    net.run_for(3 * HOUR).expect("run");
    let apart_from_her = |net: &mut SimNet| -> usize {
        ["alice", "bob"]
            .into_iter()
            .filter(|w| {
                let r = net.n(w).rifts(&g).expect("rifts");
                r.iter().any(|r| r.npub == carol)
            })
            .count()
    };
    assert_eq!(apart_from_her(&mut net), 2);
    net.call("alice", |n, now| n.bring_back(&g, carol, now))
        .expect("bring back");
    net.run_for(20 * MIN).expect("run");
    assert_eq!(apart_from_her(&mut net), 2, "she has not agreed yet");
    let offers = net.n("carol").rejoin_offers(&g).expect("offers");
    let id = offers[0].welcome_id.clone();
    no_events(&mut net, &["alice", "bob", "dave"], &["carol"], DAY);
    rename(&mut net, "alice", &g, "one more");
    net.run_for(MIN).expect("run");
    net.call("carol", |n, now| n.confirm_rejoin(&g, &id, now))
        .expect("rejoin");
    net.run_for(HOUR).expect("run");
    let (at, hers) = (epoch(&mut net, "bob", &g), epoch(&mut net, "carol", &g));
    report(&format!(
        "SY3 brought back and {} behind: still told of as apart by {}",
        at - hers,
        apart_from_her(&mut net)
    ));
    assert_eq!(at, hers + 1);
    assert_eq!(apart_from_her(&mut net), 0);
}

/// SY3, by the numbers: two sides that parted `x` and `y` changes ago come
/// together by themselves unless both went more than five, and those that do
/// not are told, and no others.
#[test]
fn sy3_who_meets_again() {
    let names = ["alice", "bob", "carol", "dave"];
    for (k, (x, y)) in [(4, 8), (5, 5), (5, 9), (6, 6), (6, 9), (9, 6)]
        .into_iter()
        .enumerate()
    {
        let (mut net, g) = group_of(&names, &["alice", "carol"], 54_100 + k as u64);
        apart(&mut net, &["alice", "bob"], HOUR);
        for i in 0..x.max(y) {
            if i < x {
                rename(&mut net, "alice", &g, &format!("a{i}"));
            }
            if i < y {
                rename(&mut net, "carol", &g, &format!("c{i}"));
            }
            net.run_for(MIN).expect("run");
        }
        net.run_for(4 * HOUR).expect("run");
        let states: BTreeSet<_> = names
            .iter()
            .map(|w| {
                let s = snapshot(&mut net, w, &g);
                (s.epoch, s.group_name.clone())
            })
            .collect();
        let rifts: Vec<usize> = names
            .iter()
            .map(|w| net.n(w).rifts(&g).expect("rifts").len())
            .collect();
        report(&format!(
            "SY3 {x} and {y} changes: {states:?}, rifts {rifts:?}"
        ));
        if x > 5 && y > 5 {
            assert_eq!(states.len(), 2);
            assert!(rifts.iter().all(|r| *r > 0), "each of them knows");
        } else {
            assert_eq!(states.len(), 1);
            assert_eq!(rifts, [0; 4]);
        }
        let s = net.log.len();
        net.run_for(2 * DAY).expect("run");
        assert!(
            net.log.len() - s <= 40,
            "{}: next to nothing",
            net.log.len() - s
        );
    }
}

/// SY3: a copy that began on the branch that lost. The others know its user as
/// a member, by a copy it has no more; and two changes are too many to go back.
#[test]
fn sy3_a_copy_that_began_there() {
    let names = ["alice", "bob", "carol", "dave", "erin"];
    let (mut net, g) = group_of(&names, &["alice", "bob"], 54_035);
    let erin = net.npub("erin");
    apart(&mut net, &["alice", "carol", "erin"], 10 * MIN);
    net.call("alice", |n, now| n.bring_back(&g, erin, now))
        .expect("bring back");
    for k in 0..4 {
        rename(&mut net, "bob", &g, &format!("b{k}"));
        net.run_for(MIN).expect("run");
    }
    net.run_for(MIN).expect("run");
    // (her copy took the change that removed her: nothing to consent to)
    assert!(net.n("erin").rejoin_offers(&g).expect("offers").is_empty());
    let erins = net.n("erin");
    assert_eq!(erins.stat("in_joined") + erins.stat("rejoined_removed"), 2);
    off(&mut net, &["alice"]);
    net.run_for(10 * MIN).expect("run");
    say_now(&mut net, "erin", &g, "hello?");
    net.run_for(HOUR).expect("run");
    assert_snapshots_equal(&mut net, &["bob", "carol", "dave"], &g);
    let r = net.n("erin").rifts(&g).expect("rifts");
    report(&format!(
        "SY3 a copy that began on the branch that lost: {:?}",
        r.iter().map(|r| (r.kind, r.leads)).collect::<Vec<_>>()
    ));
    assert!(!r.is_empty());
    assert!(r.iter().all(|r| r.kind == RiftKind::Split && !r.leads));
}

/// SY3: the invitation is there before the change it follows, which waits on
/// another lane: once the change has come she is in by it, as she would have
/// been the other way round. What she would have to consent to is gone.
#[test]
fn sy3_the_invitation_first() {
    let names = ["alice", "bob", "carol"];
    let (mut net, g) = group_of(&names, &["alice"], 54_036);
    let (c, npub) = (net.idx("carol"), net.npub("carol"));
    net.drop_filter = Some(Box::new(move |s| {
        s.to == Some(c)
            && Frame::decode(&s.bytes).is_ok_and(|f| {
                f.t == FrameType::Event
                    && EventBody::decode(&f.body)
                        .is_ok_and(|e| matches!(e.kind, EventKind::Group { .. }))
            })
    }));
    net.call("alice", |n, now| n.bring_back(&g, npub, now))
        .expect("bring back");
    let held = run_until(&mut net, 10 * MIN, |net| {
        !net.n("carol").rejoin_offers(&g).expect("offers").is_empty()
    });
    assert!(held, "the invitation waits for her word");
    net.drop_filter = None;
    let t = net.now;
    let ok = run_until(&mut net, HOUR, |net| {
        net.n("carol").stat("rejoined_removed") == 1
    });
    report(&format!(
        "SY3 the invitation before the change that removed her: {ok}, in after {} s",
        (net.now - t) / 1000
    ));
    assert!(ok);
    assert!(net.n("carol").rejoin_offers(&g).expect("offers").is_empty());
    net.run_for(10 * MIN).expect("run");
    assert_snapshots_equal(&mut net, &names, &g);
    say_now(&mut net, "carol", &g, "back");
    say_now(&mut net, "bob", &g, "welcome");
    net.run_for(MIN).expect("run");
    assert_eq!(read(&mut net, "alice", &g), ["back", "welcome"]);
    assert!(read(&mut net, "carol", &g).contains(&"welcome".to_owned()));
}

/// SY3: the same, but the one who invited says meanwhile that the invitation
/// is taken back: it is no way in, until it is said to stand again.
#[test]
fn sy3_taken_back_meanwhile() {
    let names = ["alice", "bob", "carol"];
    let (mut net, g) = group_of(&names, &["alice"], 54_037);
    let (c, npub) = (net.idx("carol"), net.npub("carol"));
    let held = Rc::new(Cell::new(true));
    let hold = held.clone();
    net.drop_filter = Some(Box::new(move |s| {
        hold.get()
            && s.to == Some(c)
            && Frame::decode(&s.bytes).is_ok_and(|f| {
                f.t == FrameType::Event
                    && EventBody::decode(&f.body)
                        .is_ok_and(|e| matches!(e.kind, EventKind::Group { .. }))
            })
    }));
    net.call("alice", |n, now| n.bring_back(&g, npub, now))
        .expect("bring back");
    let ok = run_until(&mut net, 10 * MIN, |net| {
        !net.n("carol").rejoin_offers(&g).expect("offers").is_empty()
    });
    assert!(ok);
    let offer = net.n("carol").rejoin_offers(&g).expect("offers").remove(0);
    let says = |net: &mut SimNet, n: u64, state: OfferState| {
        let body = OfferStateBody {
            welcome: offer.welcome_id.as_slice().try_into().expect("id"),
            state: Some((n, state)),
        };
        let f = Frame::new(
            FrameType::OfferState,
            [n as u8; 16],
            body.encode().expect("body"),
        );
        let bytes = f.encode().expect("frame");
        net.call("alice", |n, _| {
            assert!(n.emit_raw_for_test(&npub, bytes));
            Ok(())
        })
        .expect("say");
    };
    says(&mut net, 100, OfferState::Withdrawn);
    net.run_for(10 * SEC).expect("run");
    held.set(false);
    net.run_for(30 * MIN).expect("run");
    assert_eq!(net.n("carol").stat("rejoined_removed"), 0);
    says(&mut net, 101, OfferState::Current);
    net.run_for(MIN).expect("run");
    assert_eq!(net.n("carol").stat("rejoined_removed"), 1);
    assert_snapshots_equal(&mut net, &names, &g);
}

/// SY3: some went away without her and far; the rest know her. She is told by
/// whom she was removed, and is a member of the others like before. Whoever
/// only came there after that has never known her: that is no word of it.
#[test]
fn sy3_none_of_the_other_side() {
    let names = ["alice", "bob", "carol", "dave", "erin", "frank"];
    let (mut net, g) = group_of(&names, &["alice", "bob"], 54_038);
    let (carol, dave) = (net.npub("carol"), net.npub("dave"));
    apart(&mut net, &["bob", "dave", "frank"], HOUR);
    for who in [dave, carol] {
        net.call("bob", |n, now| n.remove(&g, &[who], now))
            .expect("remove");
        net.run_for(MIN).expect("run");
    }
    net.call("bob", |n, now| n.invite(&g, &[dave], now))
        .expect("invite");
    for k in 0..8 {
        net.run_for(MIN).expect("run");
        rename(&mut net, "bob", &g, &format!("b{k}"));
        rename(&mut net, "alice", &g, &format!("a{k}"));
    }
    net.run_for(5 * HOUR).expect("run");
    assert_snapshots_equal(&mut net, &["alice", "carol", "erin"], &g);
    assert_snapshots_equal(&mut net, &["bob", "dave", "frank"], &g);
    say_now(&mut net, "carol", &g, "still here");
    net.run_for(HOUR).expect("run");
    assert_eq!(read(&mut net, "alice", &g), ["still here"]);
    let r = net.n("carol").rifts(&g).expect("rifts");
    let who: Vec<&str> = names
        .into_iter()
        .filter(|w| r.iter().any(|r| r.npub == net.npub(w)))
        .collect();
    report(&format!(
        "SY3 three of six went on without carol: asked {} times, told that she was removed by {who:?}",
        net.n("carol").stat("sync_asked"),
    ));
    assert!(r.iter().all(|r| r.kind == RiftKind::Removed), "{r:?}");
    assert_eq!(who, ["bob", "frank"]);
}

/// SY3: a side that went far does not say that there is a split while the
/// other can still come to it: what leads there takes four minutes, or
/// twelve, and the answers to questions come through all the while.
#[test]
fn sy3_not_told_too_soon() {
    let names = ["alice", "bob", "carol", "dave"];
    for (late, seed) in [(4 * MIN, 54_032), (12 * MIN, 54_039), (12 * MIN, 54_040)] {
        let (mut net, g) = group_of(&names, &["alice", "carol"], seed);
        apart(&mut net, &["alice", "bob"], 10 * MIN);
        for i in 0..8 {
            if i < 3 {
                rename(&mut net, "alice", &g, &format!("a{i}"));
            }
            rename(&mut net, "carol", &g, &format!("c{i}"));
            net.run_for(MIN).expect("run");
        }
        net.run_for(2 * MIN).expect("run");
        no_events(&mut net, &["carol", "dave"], &["alice", "bob"], late);
        net.run_for(HOUR).expect("run");
        assert_snapshots_equal(&mut net, &names, &g);
        for w in names {
            assert_eq!(net.n(w).stat("rift"), 0, "{w}, {} min", late / MIN);
        }
    }
}

/// SY3: somebody who was invited on the branch that lost cannot go back
/// behind the state it came with, however few changes that is. The one who
/// invited her is gone, so nobody invites her again: she is told, and any
/// other admin can.
#[test]
fn sy3_invited_on_the_wrong_side() {
    let names = ["alice", "bob", "carol", "dave", "erin"];
    let mut net = SimNet::new(&names, 54_033).expect("net");
    let g = found(
        &mut net,
        "alice",
        &["bob", "carol", "dave"],
        &["alice", "bob"],
    );
    net.run_for(10 * MIN).expect("run");
    let erin = net.npub("erin");
    apart(&mut net, &["alice", "carol", "erin"], 5 * MIN);
    rename(&mut net, "bob", &g, "there");
    rename(&mut net, "bob", &g, "and on");
    // (carol makes it count, and goes over to the others later)
    net.call("alice", |n, now| n.invite(&g, &[erin], now))
        .expect("invite");
    net.run_for(MIN).expect("run");
    let joined = net
        .events("erin")
        .iter()
        .any(|e| matches!(e, NodeEvent::Joined { .. }));
    report(&format!("SY3 erin joined on the wrong side: {joined}"));
    assert!(joined, "this tests nothing");
    off(&mut net, &["alice"]);
    net.run_for(HOUR).expect("run");
    assert_snapshots_equal(&mut net, &["bob", "carol", "dave"], &g);
    // she writes, and learns that nobody knows her there
    let id = say_now(&mut net, "erin", &g, "hello?");
    let told = run_until(&mut net, HOUR, |net| {
        net.n("erin").rifts(&g).expect("rifts").len() == 3
    });
    let r = net.n("erin").rifts(&g).expect("rifts");
    report(&format!(
        "SY3 invited on the side that lost: {told}, {:?}",
        r.iter().map(|r| r.kind).collect::<Vec<_>>()
    ));
    assert!(told);
    assert!(
        r.iter().all(|r| r.kind == RiftKind::Removed && !r.leads),
        "{r:?}"
    );
    let alice = net.npub("alice");
    for d in net.n("erin").deliveries(&g, &id).expect("deliveries") {
        assert!(
            d.npub == alice || d.reason.as_deref() == Some("not_a_member"),
            "{d:?}"
        );
    }
    // another admin invites her
    net.call("bob", |n, now| n.invite(&g, &[erin], now))
        .expect("invite");
    net.run_for(10 * MIN).expect("run");
    let offers = net.n("erin").rejoin_offers(&g).expect("offers");
    let w = offers[0].welcome_id.clone();
    net.call("erin", |n, now| n.confirm_rejoin(&g, &w, now))
        .expect("rejoin");
    net.run_for(HOUR).expect("run");
    assert_snapshots_equal(&mut net, &["bob", "carol", "dave", "erin"], &g);
    assert!(net.n("erin").rifts(&g).expect("rifts").is_empty());
    assert_eq!(read(&mut net, "bob", &g), ["hello?"], "after all");
}

/// SY3: the same without a word from her: she is told all the same, within
/// two or three days.
#[test]
fn sy3_and_says_nothing() {
    let names = ["alice", "bob", "carol", "dave", "erin"];
    let mut net = SimNet::new(&names, 54_034).expect("net");
    let g = found(
        &mut net,
        "alice",
        &["bob", "carol", "dave"],
        &["alice", "bob"],
    );
    net.run_for(10 * MIN).expect("run");
    let erin = net.npub("erin");
    apart(&mut net, &["alice", "carol", "erin"], 5 * MIN);
    rename(&mut net, "bob", &g, "there");
    rename(&mut net, "bob", &g, "and on");
    net.call("alice", |n, now| n.invite(&g, &[erin], now))
        .expect("invite");
    net.run_for(MIN).expect("run");
    off(&mut net, &["alice"]);
    net.run_for(HOUR).expect("run");
    let t = net.now;
    let told = run_until(&mut net, 5 * DAY, |net| {
        !net.n("erin").rifts(&g).expect("rifts").is_empty()
    });
    report(&format!(
        "SY3 without a word from her: {told}, after {} h",
        (net.now - t) / HOUR
    ));
    assert!(told);
}

/// SY4: nobody can withdraw what another one wrote: it is passed on all the
/// same.
#[test]
fn sy4_only_ones_own() {
    let (mut net, g) = group_of(&["alice", "bob", "carol", "mallory"], &["alice"], 54_041);
    off(&mut net, &["carol"]);
    let id = say_now(&mut net, "alice", &g, "for all");
    net.run_for(20 * SEC).expect("run");
    let wires = net.n("alice").db().own_wires(&g, &id).expect("wires");
    let says = MarmotAppEvent::new(
        hex::encode(net.npub("mallory")),
        net.now / 1000,
        INIM_APP_KIND,
        vec![vec!["d".into(), BLANK_D_TAG.into()]],
        hex::encode(wires[0]),
    );
    net.call("mallory", |n, now| n.send_app_event(&g, &says, now))
        .expect("send");
    net.run_for(MIN).expect("run");
    off(&mut net, &["alice", "mallory"]);
    on(&mut net, &["carol"]);
    net.run_for(HOUR).expect("run");
    assert_eq!(read(&mut net, "carol", &g), ["for all"]);
}

/// SY4: what is encrypted and has not left for anybody is nobody's yet: it is
/// not named to others, so it can still be withdrawn without a trace.
#[test]
fn sy4_what_never_left() {
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice"], 54_042);
    off(&mut net, &["bob", "carol"]);
    let a = net.idx("alice");
    let s = net.log.len();
    let mut all = vec![say_now(&mut net, "alice", &g, "the first")];
    net.run_for(10 * MIN).expect("run");
    all.extend((0..80).map(|k| say_now(&mut net, "alice", &g, &format!("m{k}"))));
    net.run_for(MIN).expect("run");
    let went: BTreeSet<[u8; 16]> = net.log[s..]
        .iter()
        .filter(|x| x.from == a)
        .filter_map(|x| Frame::decode(&x.bytes).ok())
        .map(|f| f.id)
        .collect();
    let db = net.n("alice").db();
    let encrypted: usize = all
        .iter()
        .map(|id| db.own_wires(&g, id).expect("wires").len())
        .sum();
    let named: Vec<[u8; 16]> = db
        .log_from(&g, 0)
        .expect("log")
        .into_iter()
        .filter(|e| e.app)
        .map(|e| e.id)
        .collect();
    report(&format!(
        "SY4 of 81 texts for two who are away {encrypted} are encrypted, {} left and are named to others",
        named.len()
    ));
    assert!(!named.is_empty() && named.len() < encrypted);
    assert!(named.iter().all(|id| went.contains(id)));
}

/// SY5: what it costs. Ten members talk for two hours: a few datagrams of
/// sync for each text; and nothing at all when they are silent. A small
/// group whose members have everything says next to nothing.
#[test]
fn sy5_what_it_costs() {
    let names = [
        "alice", "bob", "carol", "dave", "erin", "frank", "grace", "heidi", "ivan", "judy",
    ];
    let (mut net, g) = group_of(&names, &["alice"], 54_050);
    net.faults = Faults {
        loss: 0.05,
        dup: 0.02,
        base_delay_ms: 500,
        jitter_ms: 1_500,
    };
    let s = net.log.len();
    let n = 360;
    for k in 0..n {
        let who = names[net.rng.below(10) as usize];
        say_now(&mut net, who, &g, &format!("m{k}"));
        net.run_for(20 * SEC).expect("run");
    }
    net.run_for(HOUR).expect("run");
    let mut by: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for x in &net.log[s..] {
        let f = Frame::decode(&x.bytes).expect("frame");
        let e = by.entry(f.t.name()).or_default();
        *e = (e.0 + 1, e.1 + x.bytes.len());
    }
    let relayed: u64 = names.iter().map(|w| net.n(w).stat("sync_served")).sum();
    let sync: usize = ["SYNC_REQ", "SYNC_RESP"]
        .iter()
        .map(|t| by.get(t).map_or(0, |x| x.0))
        .sum();
    report(&format!(
        "SY5 {n} texts among ten in two hours: {sync} datagrams of sync, {relayed} texts passed on; all by type (count, bytes): {by:?}"
    ));
    assert!(sync <= 5 * n, "{sync}");
    assert!(
        relayed <= n as u64 / 4,
        "{relayed}: what is on its way anyway"
    );
    for w in names {
        let mine = net.npub(w);
        let own = rows(&mut net, w, &g)
            .into_iter()
            .filter(|r| r.kind == 9 && r.author == mine)
            .count();
        assert_eq!(read(&mut net, w, &g).len() + own, n, "{w}");
    }
    let s = net.log.len();
    net.run_for(4 * DAY).expect("run");
    let quiet = net.log.len() - s;
    report(&format!(
        "SY5 {quiet} datagrams in four silent days, of all ten"
    ));
    assert!(
        quiet <= 100,
        "each asks one other every day or two: {quiet}"
    );
}

/// SY6: a member that was away for long, the author gone: thirty changes and
/// what was said in between, in steps, each no further than can be read.
#[test]
fn sy6_far_behind() {
    let (mut net, g) = group_of(&["alice", "bob", "carol", "dave"], &["alice"], 54_060);
    off(&mut net, &["carol"]);
    let mut n = 0;
    for e in 0..30 {
        for _ in 0..4 {
            say_now(&mut net, "alice", &g, &format!("m{n}"));
            n += 1;
            net.run_for(SEC).expect("run");
        }
        rename(&mut net, "alice", &g, &format!("name {e}"));
        net.run_for(20 * SEC).expect("run");
    }
    off(&mut net, &["alice"]);
    net.run_for(3 * DAY).expect("run");
    net.faults = Faults {
        loss: 0.2,
        dup: 0.05,
        base_delay_ms: 400,
        jitter_ms: 1_600,
    };
    let t = net.now;
    on(&mut net, &["carol"]);
    let ok = run_until(&mut net, 2 * HOUR, |net| read(net, "carol", &g).len() == n);
    report(&format!(
        "SY6 {n} texts over 30 changes after three days, every fifth datagram lost: {ok}, {} read after {} s; asked {} times",
        read(&mut net, "carol", &g).len(),
        (net.now - t) / 1000,
        net.n("carol").stat("sync_asked")
    ));
    assert!(ok);
    net.run_for(HOUR).expect("run");
    assert_snapshots_equal(&mut net, &["bob", "carol", "dave"], &g);
    assert_eq!(net.n("carol").stat("rift"), 0);
}

/// SY6: whoever is asked first may have come later than she fell behind, and
/// has nothing for her. She asks on, and nobody is alarmed.
#[test]
fn sy6_one_who_came_later() {
    for seed in 0..3 {
        let names = ["alice", "bob", "carol", "dave", "erin", "frank"];
        let mut net = SimNet::new(&names, 54_062 + seed).expect("net");
        let g = found(&mut net, "alice", &["bob", "carol"], &["alice"]);
        net.run_for(10 * MIN).expect("run");
        off(&mut net, &["carol"]);
        for e in 0..7 {
            rename(&mut net, "alice", &g, &format!("name {e}"));
            net.run_for(20 * SEC).expect("run");
        }
        let late = ["dave", "erin", "frank"].map(|w| net.npub(w));
        net.call("alice", |n, now| n.invite(&g, &late, now))
            .expect("invite");
        net.run_for(2 * MIN).expect("run");
        say_now(&mut net, "alice", &g, "to all");
        net.run_for(2 * MIN).expect("run");
        off(&mut net, &["alice"]);
        // (bob, who has it, says nothing at first)
        let (b, until) = (net.idx("bob"), net.now + 10 * MIN);
        net.drop_filter = Some(Box::new(move |s| s.at < until && s.from == b));
        on(&mut net, &["carol"]);
        net.run_for(3 * HOUR).expect("run");
        // any word from him will do
        say_now(&mut net, "bob", &g, "here I am");
        net.run_for(HOUR).expect("run");
        assert_snapshots_equal(&mut net, &["bob", "carol", "dave", "erin", "frank"], &g);
        assert_eq!(read(&mut net, "carol", &g).len(), 2);
        assert_eq!(net.n("carol").stat("rift"), 0);
    }
}

/// SY6: a change that nobody has any more. She is told, once, and an admin
/// brings her back.
#[test]
fn sy6_too_far_behind() {
    let names = ["alice", "bob", "carol", "dave"];
    let (mut net, g) = group_of(&names, &["alice", "dave"], 54_061);
    off(&mut net, &["carol"]);
    // alice alone owes carol her changes, and is gone for good
    for e in 0..8 {
        rename(&mut net, "alice", &g, &format!("name {e}"));
        net.run_for(20 * SEC).expect("run");
    }
    off(&mut net, &["alice"]);
    for w in ["bob", "dave"] {
        net.call(w, |n, now| n.log_ages_for_test(&g, now))
            .expect("age");
    }
    on(&mut net, &["carol"]);
    net.run_for(12 * HOUR).expect("run");
    // (alice may have it, and may come back)
    assert_eq!(net.n("carol").stat("rift"), 0, "not at once");
    net.run_for(4 * DAY).expect("run");
    let r = net.n("carol").rifts(&g).expect("rifts");
    let (bob, carol, dave) = (net.npub("bob"), net.npub("carol"), net.npub("dave"));
    assert_eq!(
        r.iter().map(|r| r.kind).collect::<Vec<_>>(),
        [RiftKind::Behind; 2]
    );
    assert!(r.iter().all(|r| [bob, dave].contains(&r.npub) && !r.leads));
    let told = net
        .events("carol")
        .iter()
        .filter(|e| matches!(e, NodeEvent::GroupRift { .. }))
        .count();
    assert_eq!(told, 2, "each once");
    net.call("dave", |n, now| n.bring_back(&g, carol, now))
        .expect("bring back");
    net.run_for(10 * MIN).expect("run");
    let offers = net.n("carol").rejoin_offers(&g).expect("offers");
    let id = offers[0].welcome_id.clone();
    net.call("carol", |n, now| n.confirm_rejoin(&g, &id, now))
        .expect("rejoin");
    net.run_for(10 * MIN).expect("run");
    assert_snapshots_equal(&mut net, &["bob", "carol", "dave"], &g);
    assert!(net.n("carol").rifts(&g).expect("rifts").is_empty());
    report(
        "SY6 a change nobody has any more: told of both others, once; brought back by an admin who did not make it",
    );
}

/// SY7: with contacts made by invitation, as they are: a start says `HELLO`
/// to each, and the first who answers is asked. What an author who is gone
/// left behind is there half a minute after somebody is heard.
#[test]
fn sy7_after_a_start() {
    let took: Vec<u64> = (0..4).map(|k| after_a_start(54_070 + 100 * k)).collect();
    report(&format!(
        "SY7 carol starts; {took:?} ms after bob is heard she has what alice, who is gone, wrote"
    ));
    assert!(took.iter().all(|t| *t <= 35 * SEC), "{took:?}");
}

fn after_a_start(seed: u64) -> u64 {
    let names = ["alice", "bob", "carol"];
    let mut net = SimNet::unpaired(&names, seed).expect("net");
    for (a, b) in [("alice", "bob"), ("alice", "carol"), ("bob", "carol")] {
        let (_, uri) = net
            .call(a, |n, now| {
                let o = InviteOptions {
                    lifetime_s: 600,
                    auto_accept: true,
                    name: None,
                };
                n.create_invitation(&o, now)
            })
            .expect("invitation");
        net.call(b, |n, now| n.use_invitation(&uri, None, None, now))
            .expect("use");
        assert!(meet(&mut net, 10 * MIN, a, b));
    }
    let g = found(&mut net, "alice", &["bob", "carol"], &["alice"]);
    net.run_for(10 * MIN).expect("run");
    off(&mut net, &["carol"]);
    for k in 0..3 {
        say_now(&mut net, "alice", &g, &format!("m{k}"));
    }
    net.run_for(MIN).expect("run");
    off(&mut net, &["alice"]);
    net.run_for(HOUR).expect("run");
    // (it is she who asks: he has nothing to ask her for)
    net.call("bob", |n, _| {
        n.no_sync_for_test();
        Ok(())
    })
    .expect("off");
    let c = net.idx("carol");
    let s = net.log.len();
    on(&mut net, &["carol"]);
    let mut heard = None;
    let mut read_at = None;
    while read_at.is_none() && heard.is_none_or(|t| net.now < t + 5 * MIN) {
        net.run_for(100).expect("run");
        if heard.is_none() && net.log[s..].iter().any(|x| x.to == Some(c)) {
            heard = Some(net.now);
        }
        if read(&mut net, "carol", &g).len() == 3 {
            read_at = Some(net.now);
        }
    }
    read_at.expect("read") - heard.expect("heard")
}

/// SY7: a message that cannot be opened: the change before it is gone with
/// its author, but whoever wrote the message has it.
#[test]
fn sy7_a_held_one() {
    let took: Vec<u64> = (0..4)
        .map(|k| {
            let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice"], 54_075 + k);
            no_events(&mut net, &["alice"], &["carol"], HOUR);
            rename(&mut net, "alice", &g, "on");
            net.run_for(5 * SEC).expect("run");
            off(&mut net, &["alice"]);
            say_now(&mut net, "bob", &g, "seen?");
            let t = net.now;
            let ok = run_until(&mut net, HOUR, |net| !read(net, "carol", &g).is_empty());
            assert!(ok);
            net.now - t
        })
        .collect();
    report(&format!(
        "SY7 a message of an epoch that she lacks: opened after {took:?} ms"
    ));
    assert!(took.iter().all(|t| *t <= 45 * SEC), "{took:?}");
}

/// SY7: she was cut off and did not start again, so she does not know that
/// she missed anything, and nobody could ask her. Any word from her to one of
/// the others is enough.
#[test]
fn sy7_back_without_a_start() {
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice"], 54_071);
    let two = found(&mut net, "carol", &["bob"], &["carol"]);
    net.run_for(10 * MIN).expect("run");
    apart(&mut net, &["carol"], HOUR);
    say_now(&mut net, "alice", &g, "she missed this");
    net.run_for(MIN).expect("run");
    off(&mut net, &["alice"]);
    net.run_for(2 * HOUR).expect("run");
    assert!(read(&mut net, "carol", &g).is_empty());
    say_now(&mut net, "carol", &two, "to bob alone");
    let t = net.now;
    let ok = run_until(&mut net, HOUR, |net| !read(net, "carol", &g).is_empty());
    let took = (net.now - t) / 1000;
    report(&format!(
        "SY7 back without a start: {ok}, {took} s after a word to somebody else"
    ));
    assert!(ok && took <= 60, "{took}");
}

/// SY8: what is kept is bounded in time, and what one forgets does not come
/// back from the others.
#[test]
fn sy8_what_is_kept() {
    let names = ["alice", "bob", "carol"];
    let (mut net, g) = group_of(&names, &["alice"], 54_080);
    let kept = |net: &mut SimNet, w: &str| -> (usize, usize) {
        let l = net.n(w).db().log_from(&g, 0).expect("log");
        (l.iter().filter(|r| r.kept).count(), l.len())
    };
    // a little every day for three weeks, so that they look at each other
    let mut most = 0;
    for d in 0..21 {
        for k in 0..5 {
            say_now(&mut net, names[k % 3], &g, &format!("d{d} m{k}"));
            net.run_for(MIN).expect("run");
        }
        if d % 7 == 6 {
            rename(&mut net, "alice", &g, &format!("week {d}"));
        }
        net.run_for(DAY - 5 * MIN).expect("run");
        most = most.max(kept(&mut net, "bob").0);
    }
    let served: u64 = names.iter().map(|w| net.n(w).stat("sync_served")).sum();
    let now: Vec<_> = names.iter().map(|w| kept(&mut net, w)).collect();
    report(&format!(
        "SY8 21 days of 5 texts: at most {most} kept, at the end (kept, known) {now:?}; {served} passed on"
    ));
    assert!((65..=85).contains(&most), "two weeks of them: {most}");
    assert_eq!(served, 0, "nobody asks for what it has had");
    net.run_for(15 * DAY).expect("run");
    say_now(&mut net, "carol", &g, "still here");
    net.run_for(DAY).expect("run");
    for w in names {
        assert_eq!(kept(&mut net, w).0, 4, "the changes, and the new one");
    }
    // one of them lets everything go sooner than the others: it does not ask
    // for what it has had
    let wanted = net.n("bob").stat("sync_wanted");
    net.call("bob", |n, now| n.log_ages_for_test(&g, now))
        .expect("age");
    net.run_for(DAY).expect("run");
    say_now(&mut net, "carol", &g, "and here");
    net.run_for(HOUR).expect("run");
    assert_eq!(kept(&mut net, "bob").0, 1);
    assert_eq!(net.n("bob").stat("sync_wanted"), wanted);
}

/// SY8: hundreds of messages of one epoch, more than an answer names at once:
/// she gets them all; and when one of hundreds is missing, only a part of
/// them is gone through.
#[test]
fn sy8_many_of_one_epoch() {
    let names = ["alice", "bob", "carol", "dave"];
    let (mut net, g) = group_of(&names, &["alice"], 54_081);
    off(&mut net, &["carol"]);
    let n = 700;
    for k in 0..n {
        say_now(&mut net, ["alice", "bob"][k % 2], &g, &format!("m{k}"));
        net.run_for(300).expect("run");
    }
    net.run_for(MIN).expect("run");
    assert_eq!(read(&mut net, "dave", &g).len(), n);
    off(&mut net, &["alice", "bob"]);
    let t = net.now;
    on(&mut net, &["carol"]);
    let ok = run_until(&mut net, HOUR, |net| read(net, "carol", &g).len() == n);
    let took = (net.now - t) / 1000;
    assert!(ok, "{} of {n}", read(&mut net, "carol", &g).len());
    net.run_for(20 * MIN).expect("run");
    let asked = net.n("carol").stat("sync_asked");
    // now one that she misses
    on(&mut net, &["alice"]);
    net.run_for(20 * MIN).expect("run");
    let (a, c) = (net.idx("alice"), net.idx("carol"));
    net.drop_filter = Some(Box::new(move |s| s.from == a && s.to == Some(c)));
    say_now(&mut net, "alice", &g, "the one");
    net.run_for(5 * SEC).expect("run");
    off(&mut net, &["alice"]);
    let s = net.log.len();
    let ok = run_until(&mut net, HOUR, |net| read(net, "carol", &g).len() == n + 1);
    let listed: usize = frames(&net, "dave", "carol", s)
        .iter()
        .filter(|(_, f)| f.t == FrameType::SyncResp)
        .map(|(_, f)| {
            let r = SyncResp::decode(&f.body).expect("body");
            r.lists.iter().map(|l| l.messages.len()).sum::<usize>()
        })
        .sum();
    report(&format!(
        "SY8 {n} texts of one epoch in {took} s, {asked} questions; then one more: {ok}, {listed} ids named for it"
    ));
    assert!(ok);
    assert!(listed <= n / 8, "a sixteenth of them, once: {listed}");
}

/// SY9: who may ask, how often, and what comes of an answer nobody asked for.
#[test]
fn sy9_who_may_ask() {
    let names = ["alice", "bob", "carol", "mallory"];
    let (mut net, g) = group_of(&names, &["alice"], 54_090);
    // a contact of all, and in another group with them
    let three = found(&mut net, "alice", &["bob", "carol"], &["alice"]);
    say_now(&mut net, "alice", &three, "not for mallory");
    net.run_for(10 * MIN).expect("run");
    let bob = net.npub("bob");
    let ids: Vec<[u8; 16]> = net
        .n("bob")
        .db()
        .log_from(&three, 0)
        .expect("log")
        .iter()
        .map(|r| r.id)
        .collect();
    assert!(!ids.is_empty());
    let ask = |net: &mut SimNet, t: FrameType, body: Vec<u8>, id: u8| {
        let f = Frame::new(t, [id; 16], body).encode().expect("frame");
        net.call("mallory", |n, _| {
            assert!(n.emit_raw_for_test(&bob, f));
            Ok(())
        })
        .expect("send");
    };
    let send = |g: &[u8]| {
        SyncReq {
            group: g.to_vec(),
            ask: SyncAsk::Send(ids.clone()),
        }
        .encode()
        .expect("body")
    };
    let s = net.log.len();
    ask(&mut net, FrameType::SyncReq, send(&three), 1);
    ask(&mut net, FrameType::SyncReq, send(b"no such group"), 2);
    // of a group she is in, but not in this one
    ask(&mut net, FrameType::SyncReq, send(&g), 3);
    net.run_for(MIN).expect("run");
    let got: Vec<_> = frames(&net, "bob", "mallory", s)
        .into_iter()
        .map(|(_, f)| f)
        .collect();
    assert!(got.iter().all(|f| f.t == FrameType::Ack), "{got:?}");
    let level = |id: u8| {
        got.iter()
            .flat_map(|f| AckBody::decode(&f.body).expect("ack").entries)
            .find(|e| e.id == [id; 16])
            .map(|e| e.level)
    };
    assert_eq!(level(1), Some(AckLevel::Unreadable));
    assert_eq!(level(2), Some(AckLevel::Unreadable), "the same answer");
    assert_eq!(level(3), Some(AckLevel::Delivered), "and nothing comes");
    assert_eq!(net.n("bob").stat("sync_stranger"), 2);
    // what cannot be opened is not passed on: it may be anything
    let junk = EventBody {
        kind: EventKind::Group { g: g.clone() },
        m: vec![7; 400],
    };
    let id = frame_id_of(&group_message_id(&junk.m));
    let f = Frame::new(FrameType::Event, id, junk.encode().expect("body"));
    let bytes = f.encode().expect("frame");
    net.call("mallory", |n, _| {
        assert!(n.emit_raw_for_test(&bob, bytes));
        Ok(())
    })
    .expect("send");
    net.run_for(MIN).expect("run");
    assert!(
        net.n("bob").db().log_has(&g, &id).expect("log"),
        "it is known"
    );
    let s = net.log.len();
    let ask_for_it = SyncReq {
        group: g.clone(),
        ask: SyncAsk::Send(vec![id]),
    };
    ask(
        &mut net,
        FrameType::SyncReq,
        ask_for_it.encode().expect("body"),
        5,
    );
    net.run_for(MIN).expect("run");
    let back = frames(&net, "bob", "mallory", s);
    assert!(back.iter().all(|(_, f)| f.t != FrameType::Event));
    // an answer to nothing
    let resp = SyncResp {
        q: [9; 16],
        lists: vec![],
        outcome: SyncOutcome::All,
        from: SyncFrom::Removed { epoch: 1 },
    };
    ask(
        &mut net,
        FrameType::SyncResp,
        resp.encode().expect("body"),
        4,
    );
    net.run_for(SEC).expect("run");
    assert_eq!(net.n("bob").stat("sync_late"), 1);
    // too many
    let before = net.n("bob").stat("sync_answered") + net.n("bob").stat("sync_stranger");
    for k in 0..200u8 {
        ask(&mut net, FrameType::SyncReq, send(&three), k);
    }
    net.run_for(10 * SEC).expect("run");
    let after = net.n("bob").stat("sync_answered") + net.n("bob").stat("sync_stranger");
    assert!(
        after - before <= 2 * u64::from(SYNC_PER_MIN),
        "{}",
        after - before
    );
    assert!(net.n("bob").stat("sync_too_many") >= 70);
}

/// SY11: access between two contacts is theirs. Whoever is in a group gets
/// what is said there from the others, whoever refuses it; only the author's
/// own word stays: it did not deliver there.
#[test]
fn sy11_refused_by_one() {
    let (mut net, g) = group_of(&["alice", "bob", "carol", "dave"], &["alice"], 54_110);
    net.revoke("alice", "dave");
    let id = say_now(&mut net, "alice", &g, "to the group");
    rename(&mut net, "alice", &g, "by alice");
    net.run_for(20 * MIN).expect("run");
    let dave = net.npub("dave");
    let d = net.n("alice").deliveries(&g, &id).expect("deliveries");
    let to_dave = d.iter().find(|d| d.npub == dave).expect("dave");
    assert_eq!(to_dave.reason.as_deref(), Some("access_revoked"));
    assert_eq!(read(&mut net, "dave", &g), ["to the group"]);
    assert_snapshots_equal(&mut net, &["alice", "bob", "carol", "dave"], &g);
    assert_eq!(net.n("alice").stat("sync_served"), 0);
    report("SY11 a member one other refuses has the group's texts and changes from the rest");
}

/// SY9: the same where there is nobody else, and each of its ACKs says that it
/// is further on: it is asked again now and then, not all the time.
#[test]
fn sy9_promises_of_the_only_one() {
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice"], 54_092);
    off(&mut net, &["carol"]);
    rename(&mut net, "alice", &g, "further on");
    net.run_for(MIN).expect("run");
    off(&mut net, &["alice"]);
    no_events(&mut net, &["bob"], &["carol"], 12 * HOUR);
    on(&mut net, &["carol"]);
    net.run_for(10 * MIN).expect("run");
    // (a word a minute: no round begins while they go on)
    let before = net.n("carol").stat("sync_asked");
    for k in 0..60 {
        say_now(&mut net, "carol", &g, &format!("c{k}"));
        net.run_for(MIN).expect("run");
    }
    let asked = net.n("carol").stat("sync_asked") - before;
    report(&format!(
        "SY9 bob, alone, promises and does not send: asked {asked} times in an hour in which he said sixty times that he is further on"
    ));
    assert!((1..=16).contains(&asked), "{asked}");
}

/// SY9: a member that says it has something and does not send it holds up
/// nobody: another one is asked.
#[test]
fn sy9_promises() {
    let (mut net, g) = group_of(&["alice", "bob", "carol", "dave"], &["alice"], 54_091);
    off(&mut net, &["carol"]);
    for k in 0..5 {
        say_now(&mut net, "alice", &g, &format!("m{k}"));
    }
    net.run_for(MIN).expect("run");
    off(&mut net, &["alice"]);
    let (b, c) = (net.idx("bob"), net.idx("carol"));
    net.drop_filter = Some(Box::new(move |s| {
        s.from == b
            && s.to == Some(c)
            && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::Event)
    }));
    let t = net.now;
    on(&mut net, &["carol"]);
    let ok = run_until(&mut net, HOUR, |net| read(net, "carol", &g).len() == 5);
    report(&format!(
        "SY9 bob promises and does not send: {ok}, read from dave after {} s",
        (net.now - t) / 1000
    ));
    assert!(ok);
    net.run_for(HOUR).expect("run");
    let s = net.log.len();
    net.run_for(DAY).expect("run");
    assert!(net.log.len() - s < 60, "{}", net.log.len() - s);
}

/// Carol comes back; whoever changed the group is there and sends her
/// fourteen changes at once, and whoever wrote before them is gone. `late`: the
/// texts themselves are lost on the way at first. How long it takes from the
/// first word she hears.
fn older_first(seed: u64, late: bool) -> u64 {
    let names = ["alice", "bob", "carol", "dave"];
    let (mut net, g) = group_of(&names, &["alice"], seed);
    off(&mut net, &["carol"]);
    let mut ids: Vec<[u8; 16]> = Vec::new();
    for t in ["one", "two"] {
        let id = say_now(&mut net, "dave", &g, t);
        net.run_for(20 * SEC).expect("run");
        let wires = net.n("dave").db().own_wires(&g, &id).expect("wires");
        ids.extend(wires.iter().map(frame_id_of));
        rename(&mut net, "alice", &g, &format!("after {t}"));
        net.run_for(20 * SEC).expect("run");
    }
    off(&mut net, &["dave"]);
    for c in 0..12 {
        rename(&mut net, "alice", &g, &format!("a{c}"));
        net.run_for(20 * SEC).expect("run");
    }
    net.run_for(10 * MIN).expect("run");
    let c = net.idx("carol");
    let until = Rc::new(Cell::new(u64::MAX));
    let hold = until.clone();
    net.drop_filter = Some(Box::new(move |s| {
        late && s.at < hold.get()
            && s.to == Some(c)
            && Frame::decode(&s.bytes).is_ok_and(|f| ids.contains(&f.id))
    }));
    let s = net.log.len();
    on(&mut net, &["carol"]);
    let mut heard = None;
    let ok = run_until(&mut net, HOUR, |net| {
        if heard.is_none() && net.log[s..].iter().any(|x| x.to == Some(c)) {
            heard = Some(net.now);
            until.set(net.now + 40 * SEC);
        }
        epoch(net, "carol", &g) == epoch(net, "alice", &g)
    });
    assert!(ok, "{:?}", net.n("carol").stats());
    let took = net.now - heard.expect("heard");
    net.run_for(MIN).expect("run");
    assert_eq!(read(&mut net, "carol", &g), ["one", "two"]);
    assert_eq!(net.n("carol").stat("sync_forced"), 0);
    took / 1000
}

/// SY12: no change is let in that would make a text unreadable that she does
/// not have yet, nor one that was promised and is still on its way.
#[test]
fn sy12_what_is_older_first() {
    let took: Vec<u64> = (0..3).map(|k| older_first(54_120 + k, false)).collect();
    let late: Vec<u64> = (0..2).map(|k| older_first(54_125 + k, true)).collect();
    report(&format!(
        "SY12 fourteen changes at once, and two texts before them by somebody who is gone: all of it {took:?} s after the first word; {late:?} s if the texts are lost at first"
    ));
    assert!(took.iter().all(|t| *t <= 25), "{took:?}");
    assert!(late.iter().all(|t| (40..=180).contains(t)), "{late:?}");
}

/// SY12: what she lacks is older than where she was when she stopped.
#[test]
fn sy12_older_than_where_she_was() {
    let names = ["alice", "bob", "carol", "dave"];
    let (mut net, g) = group_of(&names, &["alice"], 54_132);
    let (c, d) = (net.idx("carol"), net.idx("dave"));
    let up = Rc::new(Cell::new(true));
    let first = up.clone();
    net.drop_filter = Some(Box::new(move |s| {
        (s.from == d && s.to == Some(c))
            || first.get()
                && Frame::decode(&s.bytes)
                    .is_ok_and(|f| matches!(f.t, FrameType::SyncReq | FrameType::SyncResp))
    }));
    say_now(&mut net, "dave", &g, "early");
    net.run_for(10 * SEC).expect("run");
    for k in 0..3 {
        rename(&mut net, "alice", &g, &format!("a{k}"));
        net.run_for(5 * SEC).expect("run");
    }
    let was = epoch(&mut net, "carol", &g);
    off(&mut net, &["carol", "dave"]);
    for k in 3..7 {
        rename(&mut net, "alice", &g, &format!("a{k}"));
        net.run_for(20 * SEC).expect("run");
    }
    net.run_for(5 * MIN).expect("run");
    up.set(false);
    on(&mut net, &["carol"]);
    net.run_for(10 * MIN).expect("run");
    let now = epoch(&mut net, "carol", &g);
    report(&format!(
        "SY12 stopped in epoch {was} without a text of epoch {}, and back for {} changes: she reads {:?}",
        was - 3,
        now - was,
        read(&mut net, "carol", &g)
    ));
    assert_eq!(now, was + 4);
    assert_eq!(read(&mut net, "carol", &g), ["early"]);
}

/// SY12: whoever brought the change does not answer for a while, and the only
/// other one there was away like her. That one has nothing for her, which says
/// nothing.
#[test]
fn sy12_who_can_tell() {
    let names = ["alice", "bob", "carol", "dave"];
    let (mut net, g) = group_of(&names, &["alice"], 54_133);
    off(&mut net, &["bob", "carol"]);
    say_now(&mut net, "dave", &g, "for all");
    net.run_for(20 * SEC).expect("run");
    off(&mut net, &["dave"]);
    for k in 0..12 {
        rename(&mut net, "alice", &g, &format!("a{k}"));
        net.run_for(20 * SEC).expect("run");
    }
    net.run_for(5 * MIN).expect("run");
    let a = net.idx("alice");
    let until = net.now + 100 * SEC;
    net.drop_filter = Some(Box::new(move |s| {
        s.at < until
            && s.from == a
            && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::SyncResp)
    }));
    on(&mut net, &["bob", "carol"]);
    net.run_for(30 * MIN).expect("run");
    assert_snapshots_equal(&mut net, &["alice", "bob", "carol"], &g);
    for w in ["bob", "carol"] {
        assert_eq!(read(&mut net, w, &g), ["for all"], "{w}");
        assert_eq!(net.n(w).stat("sync_forced"), 0, "{w}");
    }
}

/// SY12: nobody can tell her what is lacking: the changes wait a while, and
/// are let in.
#[test]
fn sy12_nobody_can_tell() {
    let names = ["alice", "bob", "carol"];
    let (mut net, g) = group_of(&names, &["alice"], 54_130);
    off(&mut net, &["bob", "carol"]);
    for c in 0..12 {
        rename(&mut net, "alice", &g, &format!("a{c}"));
        net.run_for(20 * SEC).expect("run");
    }
    net.drop_filter = Some(Box::new(|s| {
        Frame::decode(&s.bytes)
            .is_ok_and(|f| matches!(f.t, FrameType::SyncReq | FrameType::SyncResp))
    }));
    on(&mut net, &["carol"]);
    let t = net.now;
    let ok = run_until(&mut net, HOUR, |net| {
        epoch(net, "carol", &g) == epoch(net, "alice", &g)
    });
    report(&format!(
        "SY12 with nobody to tell what is lacking twelve changes are let in all the same: {ok}, after {} s, in {} goes",
        (net.now - t) / 1000,
        net.n("carol").stat("sync_forced")
    ));
    assert!(ok, "{:?}", net.n("carol").stats());
    assert!(net.now - t <= 15 * MIN);
}

/// SY12: she stops while a change waits, and whoever made it is gone when she
/// is back. It is there, so nobody gives it to her again: she finds it.
#[test]
fn sy12_a_start_meanwhile() {
    let names = ["alice", "bob", "carol"];
    let (mut net, g) = group_of(&names, &["alice"], 54_131);
    off(&mut net, &["carol"]);
    for c in 0..8 {
        rename(&mut net, "alice", &g, &format!("a{c}"));
        net.run_for(20 * SEC).expect("run");
    }
    net.run_for(10 * MIN).expect("run");
    let quiet = Rc::new(Cell::new(true));
    let hold = quiet.clone();
    net.drop_filter = Some(Box::new(move |s| {
        hold.get()
            && Frame::decode(&s.bytes)
                .is_ok_and(|f| matches!(f.t, FrameType::SyncReq | FrameType::SyncResp))
    }));
    on(&mut net, &["carol"]);
    net.run_for(MIN).expect("run");
    assert_eq!(net.n("carol").stat("sync_shut"), 1, "one waits");
    off(&mut net, &["carol", "alice"]);
    quiet.set(false);
    net.run_for(MIN).expect("run");
    on(&mut net, &["carol"]);
    let t = net.now;
    let ok = run_until(&mut net, HOUR, |net| {
        epoch(net, "carol", &g) == epoch(net, "bob", &g)
    });
    report(&format!(
        "SY12 stopped with a change waiting: goes on by it {ok}, {} s after the start",
        (net.now - t) / 1000
    ));
    assert!(ok, "{:?}", net.n("carol").stats());
}

/// SY12: a group of three that becomes one of two: there is nobody to ask, so
/// nothing waits, also not where three had left off.
#[test]
fn sy12_two_of_them_by_then() {
    let names = ["alice", "bob", "carol"];
    let (mut net, g) = group_of(&names, &["alice"], 54_134);
    let carol = net.npub("carol");
    say_now(&mut net, "carol", &g, "three of us");
    net.run_for(3 * HOUR).expect("run");
    net.call("alice", |n, now| n.remove(&g, &[carol], now))
        .expect("remove");
    net.run_for(10 * SEC).expect("run");
    off(&mut net, &["carol"]);
    for k in 0..12 {
        rename(&mut net, "alice", &g, &format!("a{k}"));
        net.run_for(3 * SEC).expect("run");
        assert_eq!(
            epoch(&mut net, "bob", &g),
            epoch(&mut net, "alice", &g),
            "after change {k}"
        );
    }
    assert_eq!(net.n("bob").stat("sync_shut"), 0);
}

const WHO: [&str; 5] = ["alice", "bob", "carol", "dave", "erin"];

/// What a random history came to.
#[derive(Default)]
struct Did {
    /// Texts of whoever is gone that somebody has.
    left_behind: usize,
    /// Of these, those that came to somebody by another member.
    by_others: u64,
    messages: usize,
}

/// One random history: Alice and Bob change the group, everybody writes,
/// nodes stop and start, the network splits and loses; one of them is gone
/// for good at some moment. In the end whatever one of the others has of it
/// all of them have, and all are in the same state.
fn history(seed: u64, did: &mut Did) {
    let mut rng = Rng::new(0x5a10_0000 + seed);
    let mut net = SimNet::new(&WHO, 540_000 + seed).expect("net");
    let g = found(&mut net, "alice", &WHO[1..], &["alice", "bob"]);
    net.keep_log = false;
    net.faults = Faults {
        loss: 0.25 * rng.unit(),
        dup: 0.1 * rng.unit(),
        base_delay_ms: 50 + rng.below(1_500),
        jitter_ms: rng.below(3_000),
    };
    let gone = WHO[rng.below(5) as usize];
    let gone_at = 60 + rng.below(50);
    let mut common = 1;
    let mut n = 0;
    for step in 0..120u64 {
        let who = WHO[rng.below(5) as usize];
        let i = net.idx(who);
        if step == gone_at {
            let i = net.idx(gone);
            if net.is_up(i) {
                net.crash(i);
            }
        }
        let dead = |w: &str| step >= gone_at && w == gone;
        match rng.below(100) {
            0..=54 if net.is_up(i) => {
                n += 1;
                let t = net.now / 1000;
                let text = format!("{who} {n}");
                let _ = net.call(who, |n, now| n.send_text(&g, &text, t, now));
            }
            55..=69 => {
                let who = ["alice", "bob"][rng.below(2) as usize];
                let i = net.idx(who);
                if ["alice", "bob"].iter().all(|w| {
                    let i = net.idx(w);
                    net.is_up(i)
                }) {
                    let (a, b) = (
                        snapshot(&mut net, "alice", &g),
                        snapshot(&mut net, "bob", &g),
                    );
                    if a == b {
                        common = a.epoch;
                    }
                }
                // neither goes further than the other can go back
                if net.is_up(i)
                    && (dead("alice") || dead("bob") || epoch(&mut net, who, &g) < common + 3)
                {
                    let name = format!("{who} {step}");
                    let _ = net.call(who, |n, now| n.rename(&g, &name, now));
                }
            }
            70..=84 if !dead(who) => {
                if net.is_up(i) {
                    net.crash(i);
                } else {
                    net.start(i).expect("start");
                }
            }
            85..=88 => {
                let side: BTreeSet<usize> = (0..5).filter(|_| rng.below(2) == 0).collect();
                net.partitions.push(Partition {
                    from_ms: net.now,
                    until_ms: net.now + 20_000 + rng.below(240_000),
                    side,
                });
            }
            _ => {}
        }
        net.run_for(1_000 + rng.below(40_000)).expect("run");
    }
    did.messages += n;
    let rest: Vec<&str> = WHO.into_iter().filter(|w| *w != gone).collect();
    for w in &rest {
        let i = net.idx(w);
        if !net.is_up(i) {
            net.start(i).expect("start");
        }
    }
    net.run_for(6 * HOUR).expect("run");
    let what: Vec<String> = rest
        .iter()
        .map(|w| format!("{w} {:?}", net.n(w).stats()))
        .collect();
    let states: BTreeSet<_> = rest
        .iter()
        .map(|w| {
            let s = snapshot(&mut net, w, &g);
            (s.epoch, s.group_name.clone())
        })
        .collect();
    assert_eq!(
        states.len(),
        1,
        "seed {seed}: {gone} is gone: {states:?} {what:#?}"
    );
    // (what was said on a branch that lost only those can read who were on it,
    // and nobody who is gone says it again: with them it is marked so)
    let of_gone = |net: &mut SimNet, w: &str| -> BTreeSet<String> {
        rows(net, w, &g)
            .into_iter()
            .filter(|r| r.direction == Direction::In && r.kind == 9)
            .filter(|r| r.state != MessageState::Invalidated)
            .map(|r| MarmotAppEvent::decode(&r.payload).expect("event").content)
            .filter(|t| t.starts_with(gone))
            .collect()
    };
    let has: Vec<BTreeSet<String>> = rest.iter().map(|w| of_gone(&mut net, w)).collect();
    let all: BTreeSet<String> = has.iter().flatten().cloned().collect();
    did.left_behind += all.len();
    for (w, h) in rest.iter().zip(&has) {
        did.by_others += net.n(w).stat("sync_got");
        let lacks: Vec<_> = all.difference(h).collect();
        assert!(
            lacks.is_empty(),
            "seed {seed}: {w} lacks {lacks:?} of {gone}, who is gone {what:#?}"
        );
    }
    // and then there is next to nothing left to say
    net.keep_log = true;
    let since = net.log.len();
    net.run_for(2 * DAY).expect("run");
    let gone = net.idx(gone);
    let said: Vec<_> = net.log[since..]
        .iter()
        .filter(|s| s.to != Some(gone))
        .filter_map(|s| Frame::decode(&s.bytes).ok())
        .map(|f| f.t)
        .collect();
    assert!(said.len() <= 60, "seed {seed}: {said:?} {what:#?}");
}

/// SY10.
#[test]
fn sy10_random_with_one_gone() {
    let mut did = Did::default();
    let one = std::env::var("SYNC_SEED").ok().and_then(|v| v.parse().ok());
    let x: u64 = std::env::var("SYNC_X")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    // (105 and 128: a member is far behind, the changes come from those who
    // made them, and texts older than most of them from others; 285: the
    // changes that wait are of the branch that wins)
    let seeds: Vec<u64> =
        one.map_or_else(|| (0..6 * x).chain([105, 128, 285]).collect(), |s| vec![s]);
    for s in &seeds {
        history(*s, &mut did);
    }
    report(&format!(
        "SY10 {} random histories, {} texts, one member gone for good in each: {} texts of it with somebody, all of them with everybody else in the end; {} frames came by another member",
        seeds.len(),
        did.messages,
        did.left_behind,
        did.by_others
    ));
}

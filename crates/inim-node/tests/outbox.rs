//! Phase 5 patch 2, the outbox (rows OB of docs/plans/p5-test-matrix.md).
#![cfg(feature = "sim")]
mod support;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use inim_mls::cgka_traits::message::MessageState as EngineState;
use inim_mls::cgka_traits::storage::{
    CommittedRosterStorage, GroupStorage, MessageStorage, OpenMlsContentFilter,
    OutboundIntentStorage,
};
use inim_mls::cgka_traits::types::{EpochId, GroupId, MessageId};
use inim_mls::cgka_traits::{CgkaEngine, engine::KeyPackage, group::ProtocolProfile};
use inim_node::db::{Direction, MessageState};
use inim_node::profile::ProfileFields;
use inim_node::sim::{Faults, Partition, Rng, Sent, SimNet};
use inim_node::{
    ChangeKind, ChangeState, CrashPoint, DeliveryState, GATHER_MS, NodeError, NodeEvent, Npub,
    OpId, REFRESH_MESSAGES, SYNC_WINDOW_MS,
};
use inim_wire::{EventBody, EventKind, Frame, FrameType, KpResp, KpResult, frame_id_of};
use support::*;

const SEC: u64 = 1_000;
const MIN: u64 = 60_000;
const HOUR: u64 = 60 * MIN;
const DAY: u64 = 24 * HOUR;

/// Seeds of a random row: `OUTBOX_X` multiplies them.
fn seeds(n: u64) -> u64 {
    n * std::env::var("OUTBOX_X")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

fn group_of(names: &[&str], admins: &[&str], seed: u64) -> (SimNet, Vec<u8>) {
    let mut net = SimNet::new(names, seed).expect("net");
    let g = found(&mut net, names[0], &names[1..], admins);
    (net, g)
}

fn crash(net: &mut SimNet, names: &[&str]) {
    for n in names {
        let i = net.idx(n);
        net.crash(i);
    }
}

fn start(net: &mut SimNet, names: &[&str]) {
    for n in names {
        let i = net.idx(n);
        net.start(i).expect("start");
    }
}

fn restart(net: &mut SimNet, who: &str) {
    let i = net.idx(who);
    net.restart(i).expect("restart");
}

/// Starts `who` again if a crash point took it.
fn up(net: &mut SimNet, who: &str) {
    let i = net.idx(who);
    if !net.is_up(i) {
        net.start(i).expect("start");
    }
}

fn rename(net: &mut SimNet, who: &str, g: &[u8], name: &str) -> OpId {
    net.call(who, |n, now| n.rename(g, name, now))
        .expect("rename")
}

fn read(net: &mut SimNet, name: &str, g: &[u8]) -> Vec<String> {
    texts(net, name, g).into_iter().map(|(_, t)| t).collect()
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

/// Where `who`'s change `id` stands, and why.
fn change(net: &mut SimNet, who: &str, id: OpId) -> (ChangeState, Option<String>) {
    net.n(who)
        .changes()
        .expect("changes")
        .into_iter()
        .find(|c| c.id == id)
        .map(|c| (c.state, c.reason))
        .unwrap_or_else(|| panic!("no change {id}"))
}

/// What the application was told of `id`.
fn told(evs: &[NodeEvent], id: OpId) -> Vec<(ChangeState, Option<String>)> {
    evs.iter()
        .filter_map(|e| match e {
            NodeEvent::Change {
                change,
                state,
                reason,
                ..
            } if *change == id => Some((*state, reason.clone())),
            _ => None,
        })
        .collect()
}

fn states(evs: &[NodeEvent], id: OpId) -> Vec<ChangeState> {
    told(evs, id).into_iter().map(|(s, _)| s).collect()
}

fn fates(
    net: &mut SimNet,
    who: &str,
    g: &[u8],
    app: &str,
) -> BTreeMap<String, (DeliveryState, Option<String>)> {
    let names: BTreeMap<_, _> = net.nodes.iter().map(|n| (n.npub, n.name.clone())).collect();
    net.n(who)
        .deliveries(g, app)
        .expect("deliveries")
        .into_iter()
        .map(|d| (names[&d.npub].clone(), (d.state, d.reason)))
        .collect()
}

fn delivered_at(net: &mut SimNet, who: &str, g: &[u8], app: &str, at: &[&str]) {
    let f = fates(net, who, g, app);
    assert_eq!(f.keys().map(String::as_str).collect::<Vec<_>>(), at);
    for (at, f) in f {
        assert_eq!(f, (DeliveryState::Delivered, None), "at {at}");
    }
}

fn members(net: &mut SimNet, who: &str, g: &[u8]) -> BTreeSet<String> {
    let names: BTreeMap<_, _> = net.nodes.iter().map(|n| (n.npub, n.name.clone())).collect();
    net.n(who)
        .host()
        .storage
        .committed_roster(&GroupId::new(g.to_vec()))
        .expect("roster")
        .expect("a roster")
        .members
        .ids()
        .iter()
        .map(|m| {
            let n: Npub = m.as_slice().try_into().expect("32");
            names.get(&n).cloned().unwrap_or_default()
        })
        .collect()
}

/// How many groups `who` has a copy of.
fn groups(net: &mut SimNet, who: &str) -> usize {
    net.n(who)
        .host()
        .storage
        .list_groups()
        .expect("groups")
        .len()
}

/// The names of `who`'s groups.
fn groups_of(net: &mut SimNet, who: &str) -> Vec<String> {
    let s = net.n(who).host().storage.list_groups().expect("groups");
    s.iter()
        .map(|g| snapshot(net, who, g.as_slice()).group_name)
        .collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}

/// Drops what `f` picks while the returned flag is set.
fn drop_while(net: &mut SimNet, f: impl Fn(&Sent) -> bool + 'static) -> Rc<Cell<bool>> {
    let on = Rc::new(Cell::new(true));
    let flag = on.clone();
    net.drop_filter = Some(Box::new(move |s| flag.get() && f(s)));
    on
}

/// The frame ids of my message `app` that went to `to`, from log index
/// `since`.
fn copies_sent(net: &mut SimNet, who: &str, to: &str, g: &[u8], app: &str, since: usize) -> usize {
    let ids: BTreeSet<[u8; 16]> = net
        .n(who)
        .db()
        .own_wires(g, app)
        .expect("wires")
        .iter()
        .map(frame_id_of)
        .collect();
    frames(net, who, to, since)
        .into_iter()
        .filter(|(_, f)| ids.contains(&f.id))
        .count()
}

/// OB1: changes and messages are made in the order they were written, while
/// nobody is there to take the first. (On `main` the second change was
/// refused, the removal of a member too.)
#[test]
fn ob1_changes_wait_their_turn() {
    let (mut net, g) = group_of(&["alice", "bob", "carol", "dave"], &["alice"], 52_010);
    crash(&mut net, &["bob", "carol", "dave"]);
    net.events("alice");
    let carol = net.npub("carol");
    let one = say_now(&mut net, "alice", &g, "1");
    let a = rename(&mut net, "alice", &g, "first");
    let two = say_now(&mut net, "alice", &g, "2");
    let b = net
        .call("alice", |n, now| n.remove(&g, &[carol], now))
        .expect("remove");
    let secret = say_now(&mut net, "alice", &g, "3 not for carol");
    let c = rename(&mut net, "alice", &g, "second");
    let last = say_now(&mut net, "alice", &g, "4 nor this");
    assert_eq!(change(&mut net, "alice", a).0, ChangeState::Sent);
    for id in [b, c] {
        assert_eq!(change(&mut net, "alice", id).0, ChangeState::Queued);
    }
    net.run_for(HOUR).expect("run");
    // Carol first: she is told of her removal, and gets no more than that
    start(&mut net, &["carol"]);
    net.run_for(20 * MIN).expect("run");
    start(&mut net, &["bob", "dave"]);
    assert!(net.settle(2 * HOUR).expect("settle"));
    let evs = net.events("alice");
    assert_eq!(states(&evs, a), [ChangeState::Sent, ChangeState::Applied]);
    for id in [b, c] {
        assert_eq!(
            states(&evs, id),
            [ChangeState::Queued, ChangeState::Sent, ChangeState::Applied]
        );
        assert_eq!(change(&mut net, "alice", id), (ChangeState::Applied, None));
    }
    let e = assert_snapshots_equal(&mut net, &["alice", "bob", "dave"], &g);
    assert_eq!(e, 1 + 3, "three changes");
    assert_eq!(snapshot(&mut net, "bob", &g).group_name, "second");
    assert_eq!(members(&mut net, "bob", &g), set(&["alice", "bob", "dave"]));
    for who in ["bob", "dave"] {
        assert_eq!(
            sorted(read(&mut net, who, &g)),
            ["1", "2", "3 not for carol", "4 nor this"],
            "{who}"
        );
    }
    assert_eq!(sorted(read(&mut net, "carol", &g)), ["1", "2"]);
    for id in [&secret, &last] {
        delivered_at(&mut net, "alice", &g, id, &["bob", "dave"]);
    }
    // each message between the changes it was written between
    for (id, want) in [(&one, 1), (&two, 2), (&secret, 3), (&last, 4)] {
        let db = net.n("alice").db();
        let wires = db.own_wires(&g, id).expect("wires");
        let first = db.own_event(wires.last().expect("made")).expect("db");
        assert_eq!(first.expect("event").epoch, want);
    }
    assert!(
        net.events("carol")
            .iter()
            .any(|e| matches!(e, NodeEvent::GroupEnded { group } if *group == g)),
        "she knows"
    );
    g0(&net, "ob1");
}

/// OB2: a crash wherever a change can be caught: it is made once.
#[test]
fn ob2_crashes() {
    for (k, point) in [
        CrashPoint::ChangeAfterStored,
        CrashPoint::AfterSendBeforeFreeze,
        CrashPoint::AfterFreezeBeforeTransmit,
        CrashPoint::AfterDeliveredBeforeConfirm,
    ]
    .into_iter()
    .enumerate()
    {
        for waits in [false, true] {
            let what = format!("{point:?}, waits {waits}");
            let (mut net, g) = group_of(&["alice", "bob"], &["alice"], 52_020 + k as u64);
            let mut want = 1;
            if waits {
                // behind another change
                crash(&mut net, &["bob"]);
                rename(&mut net, "alice", &g, "before");
                want += 1;
                if point != CrashPoint::ChangeAfterStored {
                    // when its turn comes
                    rename(&mut net, "alice", &g, "the change");
                    want += 1;
                }
            }
            net.n("alice").arm_crash(point);
            if !waits || point == CrashPoint::ChangeAfterStored {
                let r = net.call("alice", |n, now| n.rename(&g, "the change", now));
                assert_eq!(
                    r.is_err(),
                    point != CrashPoint::AfterDeliveredBeforeConfirm,
                    "{what}"
                );
                want += 1;
            }
            up(&mut net, "bob");
            let a = net.idx("alice");
            for _ in 0..3_600 {
                if !net.is_up(a) {
                    break;
                }
                net.run_for(1_000).expect("run");
            }
            assert!(!net.is_up(a), "{what}: it crashed");
            up(&mut net, "alice");
            assert!(net.settle(2 * HOUR).expect("settle"), "{what}");
            let e = assert_snapshots_equal(&mut net, &["alice", "bob"], &g);
            assert_eq!(e, want, "{what}: each change once");
            assert_eq!(snapshot(&mut net, "bob", &g).group_name, "the change");
            let open: Vec<_> = net
                .n("alice")
                .changes()
                .expect("changes")
                .into_iter()
                .filter(|c| c.state != ChangeState::Applied)
                .collect();
            assert!(open.is_empty(), "{what}: {open:?}");
            assert_eq!(rename_and_read(&mut net, &g), e + 1, "{what}: it goes on");
        }
    }
}

/// Another change and a message after it; the epoch then.
fn rename_and_read(net: &mut SimNet, g: &[u8]) -> u64 {
    rename(net, "alice", g, "afterwards");
    say_now(net, "alice", g, "after it");
    assert!(net.settle(HOUR).expect("settle"));
    assert!(read(net, "bob", g).contains(&"after it".to_owned()));
    epoch(net, "bob", g)
}

/// OB3: a change the engine kept until the group had settled, and a restart
/// before the first member took it: it is made once. (Since Phase 3 the
/// engine's queue entry stayed behind, and the change was made again.)
#[test]
fn ob3_kept_by_the_engine() {
    let mut kept = 0;
    for seed in 0..6 {
        let (mut net, g) = group_of(
            &["alice", "bob", "carol"],
            &["alice", "bob", "carol"],
            52_030 + seed,
        );
        let Some(id) = kept_by_the_engine(&mut net, &g) else {
            continue;
        };
        kept += 1;
        assert_eq!(change(&mut net, "alice", id).0, ChangeState::Queued);
        // made while nobody can take it
        let a = net.idx("alice");
        let off = drop_while(&mut net, move |s| s.from == a);
        for _ in 0..600 {
            if change(&mut net, "alice", id).0 == ChangeState::Sent {
                break;
            }
            net.run_for(100).expect("run");
        }
        assert_eq!(change(&mut net, "alice", id).0, ChangeState::Sent, "{seed}");
        restart(&mut net, "alice");
        off.set(false);
        assert!(net.settle(2 * HOUR).expect("settle"));
        let e = assert_snapshots_equal(&mut net, &["alice", "bob", "carol"], &g);
        assert_eq!(e, 1 + 2, "seed {seed}: Bob's change and Alice's, once each");
        assert_eq!(change(&mut net, "alice", id), (ChangeState::Applied, None));
        let left = engine_queue(&mut net, "alice", &g);
        assert!(left.is_empty(), "nothing left in the engine's queue");
    }
    assert!(kept > 0, "the engine kept none: the row tests nothing");
}

/// OB4: whoever is away when it is invited is invited when it comes; the
/// others are not kept waiting. (On `main` nobody was invited after three
/// minutes, and a restart forgot the whole operation.)
#[test]
fn ob4_an_invitation_waits_for_the_invited() {
    let mut net = SimNet::new(&["alice", "bob", "carol", "dave", "erin"], 52_040).expect("net");
    let g = found(&mut net, "alice", &["carol"], &["alice"]);
    crash(&mut net, &["bob"]);
    let (bob, dave, erin) = (net.npub("bob"), net.npub("dave"), net.npub("erin"));
    net.events("alice");
    let t = net.now;
    let op = net
        .call("alice", |n, now| n.invite(&g, &[bob, dave], now))
        .expect("invite");
    while !members(&mut net, "alice", &g).contains("dave") {
        net.run_for(1_000).expect("run");
        assert!(net.now < t + 3 * MIN, "Dave is not kept waiting");
    }
    assert!(net.now >= t + GATHER_MS, "but Bob is waited for a minute");
    let evs = net.events("alice");
    assert!(
        evs.iter()
            .any(|e| matches!(e, NodeEvent::Invited { op: o, .. } if *o == op))
    );
    let later: Vec<_> = net
        .n("alice")
        .changes()
        .expect("changes")
        .into_iter()
        .filter(|c| c.state == ChangeState::Gathering)
        .collect();
    assert_eq!(later.len(), 1);
    assert_eq!(later[0].members, [bob]);
    say_now(&mut net, "alice", &g, "before bob");
    net.run_for(DAY).expect("run");
    restart(&mut net, "alice");
    net.run_for(2 * DAY).expect("run");
    // a group of people of whom one is away
    let admins = [net.npub("alice"), bob];
    let op = net
        .call("alice", |n, now| {
            n.create_group("with bob", &[bob, dave, erin], &admins, now)
        })
        .expect("create");
    net.run_for(3 * MIN).expect("run");
    let g2 = net
        .events("alice")
        .into_iter()
        .find_map(|e| match e {
            NodeEvent::GroupCreated { op: o, group } if o == op => Some(group),
            _ => None,
        })
        .expect("founded without him");
    assert_eq!(
        members(&mut net, "alice", &g2),
        set(&["alice", "dave", "erin"])
    );
    // one of whom all are away: founded when the first comes
    crash(&mut net, &["erin"]);
    let op = net
        .call("alice", |n, now| {
            n.create_group("bob and erin", &[bob, erin], &[], now)
        })
        .expect("create");
    net.run_for(HOUR).expect("run");
    restart(&mut net, "alice");
    net.run_for(HOUR).expect("run");
    assert_eq!(change(&mut net, "alice", op).0, ChangeState::Gathering);

    start(&mut net, &["bob"]);
    let t = net.now;
    net.run_for(15 * MIN).expect("run");
    let g3 = net
        .events("alice")
        .into_iter()
        .find_map(|e| match e {
            NodeEvent::GroupCreated { op: o, group } if o == op => Some(group),
            _ => None,
        })
        .expect("founded with the first who came");
    start(&mut net, &["erin"]);
    assert!(net.settle(2 * HOUR).expect("settle"));
    for (g, who) in [
        (&g, &["alice", "bob", "carol", "dave"][..]),
        (&g2, &["alice", "bob", "dave", "erin"]),
        (&g3, &["alice", "bob", "erin"]),
    ] {
        assert_eq!(members(&mut net, "bob", g), set(who));
        assert_snapshots_equal(&mut net, who, g);
    }
    let gid = GroupId::new(g2.clone());
    let admins = net
        .n("dave")
        .host()
        .engine
        .admin_pubkeys(&gid)
        .expect("admins");
    assert!(admins.contains(&bob), "Bob is an admin where he was to be");
    // three invitations at once, a KeyPackage of its own for each
    assert_eq!(net.n("bob").stat("welcome_unusable"), 0);
    assert_eq!(net.n("bob").stat("kp_consumed"), 3);
    say_now(&mut net, "alice", &g, "with bob");
    assert!(net.settle(HOUR).expect("settle"));
    assert_eq!(read(&mut net, "bob", &g), ["with bob"]);
    assert_eq!(
        sorted(read(&mut net, "dave", &g)),
        ["before bob", "with bob"]
    );
    report(&format!(
        "OB4 Bob, away for three days, was in all three groups within {} min of his return",
        (net.now - t) / MIN
    ));
    g0(&net, "ob4");
}

/// OB5: a crash between the engine's founding and the node's note of it: one
/// group, with everybody.
#[test]
fn ob5_founded_once() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 52_050).expect("net");
    let (bob, carol) = (net.npub("bob"), net.npub("carol"));
    crash(&mut net, &["carol"]);
    net.n("alice").arm_crash(CrashPoint::FoundedBeforeStored);
    let op = net
        .call("alice", |n, now| {
            n.create_group("once", &[bob, carol], &[], now)
        })
        .expect("create");
    net.run_for(5 * MIN).expect("run");
    let a = net.idx("alice");
    assert!(!net.is_up(a), "it crashed");
    start(&mut net, &["alice", "carol"]);
    assert!(net.settle(HOUR).expect("settle"));
    let made: Vec<Vec<u8>> = net
        .events("alice")
        .into_iter()
        .filter_map(|e| match e {
            NodeEvent::GroupCreated { op: o, group } => Some((o, group)),
            _ => None,
        })
        .map(|(o, g)| {
            assert_eq!(o, op);
            g
        })
        .collect();
    assert_eq!(made.len(), 1);
    assert_eq!(groups(&mut net, "alice"), 1);
    assert_eq!(
        members(&mut net, "bob", &made[0]),
        set(&["alice", "bob", "carol"])
    );
}

/// OB6: a change can be withdrawn until it is made, wherever it waits.
#[test]
fn ob6_a_change_withdrawn() {
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice"], 52_060);
    crash(&mut net, &["bob", "carol"]);
    net.events("alice");
    let first = rename(&mut net, "alice", &g, "first");
    let second = rename(&mut net, "alice", &g, "second");
    let carol = net.npub("carol");
    let remove = net
        .call("alice", |n, now| n.remove(&g, &[carol], now))
        .expect("remove");
    say_now(&mut net, "alice", &g, "for both");
    let cancel = |net: &mut SimNet, id| net.call("alice", |n, now| n.cancel_change(id, now));
    assert!(matches!(
        cancel(&mut net, first),
        Err(NodeError::Refused("already_sent"))
    ));
    cancel(&mut net, second).expect("waits");
    cancel(&mut net, remove).expect("waits");
    assert!(matches!(
        cancel(&mut net, remove),
        Err(NodeError::Refused("no_such_change"))
    ));
    // an invitation of somebody who is away
    let bob = net.npub("bob");
    let found = net
        .call("alice", |n, now| n.create_group("never", &[bob], &[], now))
        .expect("create");
    net.run_for(10 * MIN).expect("run");
    restart(&mut net, "alice");
    cancel(&mut net, found).expect("nobody answered");
    let evs = net.events("alice");
    for id in [second, remove, found] {
        assert_eq!(states(&evs, id).last(), Some(&ChangeState::Cancelled));
    }
    start(&mut net, &["bob", "carol"]);
    assert!(net.settle(HOUR).expect("settle"));
    let e = assert_snapshots_equal(&mut net, &["alice", "bob", "carol"], &g);
    assert_eq!(e, 2, "the first change only");
    for who in ["bob", "carol"] {
        assert_eq!(read(&mut net, who, &g), ["for both"], "{who}");
        assert_eq!(groups(&mut net, who), 1);
    }
    assert!(matches!(
        cancel(&mut net, first),
        Err(NodeError::Refused("already_sent"))
    ));

    // one the engine keeps until the group has settled
    let mut kept = 0;
    for seed in 0..6 {
        let names = ["alice", "bob", "carol"];
        let (mut net, g) = group_of(&names, &names, 52_061 + seed);
        let Some(id) = kept_by_the_engine(&mut net, &g) else {
            continue;
        };
        kept += 1;
        net.call("alice", |n, now| n.cancel_change(id, now))
            .expect("waits with the engine");
        assert!(net.settle(HOUR).expect("settle"));
        assert_eq!(assert_snapshots_equal(&mut net, &names, &g), 2);
        assert_eq!(snapshot(&mut net, "bob", &g).group_name, "by bob");
        assert!(engine_queue(&mut net, "alice", &g).is_empty());
    }
    assert!(kept > 0, "the engine kept none: this tests nothing");
}

/// Bob renames the group, and Alice too while her engine still waits for
/// rivals of his change: hers stays with the engine. `None`: it did not.
fn kept_by_the_engine(net: &mut SimNet, g: &[u8]) -> Option<OpId> {
    rename(net, "bob", g, "by bob");
    let gid = GroupId::new(g.to_vec());
    for _ in 0..200 {
        net.run_for(20).expect("run");
        let waits = net
            .n("alice")
            .host()
            .engine
            .has_pending_convergence_inputs(&gid);
        if waits.expect("engine") {
            let id = rename(net, "alice", g, "by alice");
            return (net.n("alice").stat("change_with_engine") > 0).then_some(id);
        }
    }
    None
}

fn engine_queue(net: &mut SimNet, who: &str, g: &[u8]) -> Vec<MessageId> {
    let gid = GroupId::new(g.to_vec());
    let q = net.n(who).host().storage.list_queued_outbound_intents(&gid);
    q.expect("queue").into_iter().map(|q| q.id).collect()
}

/// OB7: a change that will not happen is said to, with the reason, also when
/// that turns out long after it was asked for; what stands behind it goes on.
#[test]
fn ob7_refused_and_lost_changes() {
    // refused when its turn comes: Carol is gone by then
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice", "bob"], 52_070);
    let carol = net.npub("carol");
    let a = net.idx("alice");
    let hold = drop_while(&mut net, move |s| s.from == a);
    net.events("alice");
    rename(&mut net, "alice", &g, "first");
    let twice: Vec<OpId> = (0..2)
        .map(|_| {
            net.call("alice", |n, now| n.remove(&g, &[carol], now))
                .expect("remove")
        })
        .collect();
    let after = say_now(&mut net, "alice", &g, "behind it");
    net.run_for(MIN).expect("run");
    hold.set(false);
    assert!(net.settle(HOUR).expect("settle"));
    assert_eq!(
        change(&mut net, "alice", twice[0]),
        (ChangeState::Applied, None)
    );
    assert_eq!(
        change(&mut net, "alice", twice[1]),
        (ChangeState::Failed, Some("unknown_member".into()))
    );
    let evs = net.events("alice");
    assert_eq!(
        told(&evs, twice[1]).last(),
        Some(&(ChangeState::Failed, Some("unknown_member".into())))
    );
    delivered_at(&mut net, "alice", &g, &after, &["bob"]);

    // refused at once: an error, and nothing is kept
    let r = net.call("bob", |n, now| n.remove(&g, &[carol], now));
    assert!(r.is_err(), "{r:?}");
    assert!(net.n("bob").changes().expect("changes").is_empty());
    let r = net.call("carol", |n, now| n.rename(&g, "from outside", now));
    assert!(r.is_err(), "{r:?}");

    // its author is removed while it waits
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice", "bob"], 52_071);
    let hold = drop_while(&mut net, move |s| s.from == a);
    rename(&mut net, "alice", &g, "first");
    let id = rename(&mut net, "alice", &g, "second");
    let alice = net.npub("alice");
    net.call("bob", |n, now| n.remove(&g, &[alice], now))
        .expect("remove");
    net.run_for(10 * MIN).expect("run");
    hold.set(false);
    net.run_for(2 * HOUR).expect("run");
    let (state, reason) = change(&mut net, "alice", id);
    assert_eq!(
        (state, reason.as_deref()),
        (ChangeState::Failed, Some("not_a_member"))
    );

    // another member changed the same thing on the branch that won
    let (mut net, g) = group_of(
        &["alice", "bob", "carol", "dave"],
        &["alice", "carol"],
        52_072,
    );
    let side: BTreeSet<usize> = [net.idx("alice"), net.idx("bob")].into_iter().collect();
    let t0 = net.now;
    net.partitions.push(Partition {
        from_ms: t0,
        until_ms: t0 + 3 * MIN,
        side,
    });
    net.events("alice");
    let id = rename(&mut net, "alice", &g, "by alice");
    for k in 0..3 {
        rename(&mut net, "carol", &g, &format!("by carol {k}"));
        net.run_for(20_000).expect("run");
    }
    assert_eq!(change(&mut net, "alice", id).0, ChangeState::Applied);
    net.run_until(t0 + 4 * MIN).expect("heal");
    assert!(net.settle(2 * HOUR).expect("settle"));
    assert_eq!(
        change(&mut net, "alice", id),
        (ChangeState::Failed, Some("conflict".into()))
    );
    assert_eq!(snapshot(&mut net, "alice", &g).group_name, "by carol 2");
    // forgotten after two weeks
    net.run_for(15 * DAY).expect("run");
    say_now(&mut net, "alice", &g, "the node looks around");
    net.run_for(2 * MIN).expect("run");
    assert!(net.n("alice").changes().expect("changes").is_empty());
}

/// OB8: a removal that lost to another branch is made again there, and what
/// was written after it is not readable for the one it removes, at any time.
#[test]
fn ob8_a_removal_that_lost() {
    let (mut net, g) = group_of(
        &["alice", "bob", "carol", "dave"],
        &["alice", "carol"],
        52_080,
    );
    let side: BTreeSet<usize> = [net.idx("alice"), net.idx("bob")].into_iter().collect();
    let t0 = net.now;
    net.partitions.push(Partition {
        from_ms: t0,
        until_ms: t0 + 3 * MIN,
        side,
    });
    net.events("alice");
    let dave = net.npub("dave");
    let id = net
        .call("alice", |n, now| n.remove(&g, &[dave], now))
        .expect("remove");
    net.run_for(10_000).expect("run");
    let m = say_now(&mut net, "alice", &g, "not for dave");
    for k in 0..3 {
        rename(&mut net, "carol", &g, &format!("wins {k}"));
        net.run_for(20_000).expect("run");
    }
    net.run_until(t0 + 4 * MIN).expect("heal");
    assert!(net.settle(2 * HOUR).expect("settle"));
    let evs = net.events("alice");
    assert_eq!(
        told(&evs, id),
        [
            (ChangeState::Sent, None),
            (ChangeState::Applied, None),
            (ChangeState::Queued, Some("superseded".into())),
            (ChangeState::Sent, None),
            (ChangeState::Applied, None),
        ]
    );
    assert_eq!(
        members(&mut net, "carol", &g),
        set(&["alice", "bob", "carol"])
    );
    assert_snapshots_equal(&mut net, &["alice", "bob", "carol"], &g);
    // the message went again by itself, to those it was written for
    delivered_at(&mut net, "alice", &g, &m, &["bob", "carol"]);
    for who in ["bob", "carol"] {
        assert_eq!(read(&mut net, who, &g), ["not for dave"], "{who}");
    }
    assert!(read(&mut net, "dave", &g).is_empty());
    g0(&net, "ob8");

    // it loses before anybody had it, while the message waits with the
    // engine: whichever of the two the engine makes first on the branch that
    // won, the message is not for him
    for seed in 0..6 {
        let names = ["alice", "bob", "carol", "dave"];
        let (mut net, g) = group_of(&names, &["alice", "carol"], 52_081 + seed);
        let a = net.idx("alice");
        let dave = net.npub("dave");
        let hold = drop_while(&mut net, move |s| s.from == a);
        net.call("alice", |n, now| n.remove(&g, &[dave], now))
            .expect("remove");
        let m = say_now(&mut net, "alice", &g, "not for dave");
        for k in 0..2 {
            rename(&mut net, "carol", &g, &format!("wins {k}"));
            net.run_for(10 * SEC).expect("run");
        }
        hold.set(false);
        assert!(net.settle(2 * HOUR).expect("settle"));
        assert_eq!(
            members(&mut net, "carol", &g),
            set(&["alice", "bob", "carol"]),
            "{seed}"
        );
        assert!(read(&mut net, "dave", &g).is_empty(), "{seed}");
        delivered_at(&mut net, "alice", &g, &m, &["bob", "carol"]);
        assert!(!fates(&mut net, "alice", &g, &m).contains_key("dave"));
    }
}

/// OB9: what was written on a branch that lost goes again by itself: whoever
/// had it has it back, who never had it gets it, once each; somebody who
/// joined on the branch that won does not. (On `main` it stayed lost until
/// the user sent it again.)
#[test]
fn ob9_a_lost_branch_goes_again() {
    for (seed, joins, restarts) in [
        (52_090, false, false),
        (52_091, true, false),
        (52_092, false, true),
    ] {
        let mut net = SimNet::new(&["alice", "bob", "carol", "dave", "erin"], seed).expect("net");
        let g = found(
            &mut net,
            "alice",
            &["bob", "carol", "dave"],
            &["alice", "carol"],
        );
        let side: BTreeSet<usize> = [net.idx("alice"), net.idx("bob")].into_iter().collect();
        let t0 = net.now;
        net.partitions.push(Partition {
            from_ms: t0,
            until_ms: t0 + 3 * MIN,
            side,
        });
        rename(&mut net, "alice", &g, "loses");
        net.run_for(10_000).expect("run");
        let ids: Vec<String> = (0..5)
            .map(|k| say_now(&mut net, "alice", &g, &format!("m{k}")))
            .collect();
        if joins {
            let erin = net.npub("erin");
            net.call("carol", |n, now| n.invite(&g, &[erin], now))
                .expect("invite");
        }
        for k in 0..3 {
            net.run_for(20_000).expect("run");
            rename(&mut net, "carol", &g, &format!("wins {k}"));
        }
        assert_eq!(read(&mut net, "bob", &g).len(), 5);
        net.run_until(t0 + 3 * MIN + 1_000).expect("heal");
        if restarts {
            for _ in 0..600 {
                if net.n("alice").stat("invalidated") > 0 {
                    break;
                }
                net.run_for(1_000).expect("run");
            }
            restart(&mut net, "alice");
        }
        assert!(net.settle(2 * HOUR).expect("settle"));
        assert_snapshots_equal(&mut net, &["alice", "bob", "carol", "dave"], &g);
        for (k, id) in ids.iter().enumerate() {
            let f = fates(&mut net, "alice", &g, id);
            for who in ["bob", "carol", "dave"] {
                let row: Vec<_> = rows(&mut net, who, &g)
                    .into_iter()
                    .filter(|r| r.app_event_id == *id)
                    .map(|r| r.state)
                    .collect();
                if joins {
                    // for whom it was written is not the user's to widen
                    assert_eq!(
                        f[who],
                        (DeliveryState::Failed, Some("new_members".into())),
                        "{who} {k}"
                    );
                } else {
                    assert_eq!(f[who], (DeliveryState::Delivered, None), "{who} {k}");
                    assert_eq!(row, [MessageState::Delivered], "{who} {k}");
                }
            }
            assert!(!f.contains_key("erin"));
        }
        assert!(read(&mut net, "erin", &g).is_empty());
        g0(&net, &format!("ob9 {seed}"));
    }
}

/// OB10: a message can be withdrawn. One that never left is forgotten, and
/// nobody ever gets it; one that left goes no further, and the answer says
/// who may have it; a restart in between changes nothing of that.
#[test]
fn ob10_a_message_withdrawn() {
    let (mut net, g) = group_of(&["alice", "bob"], &["alice"], 52_100);
    let bob = net.npub("bob");
    let cancel = |net: &mut SimNet, id: &str| {
        let id = id.to_owned();
        let g = g.clone();
        net.call("alice", move |n, now| n.cancel_message(&g, &id, now))
    };
    let text = |net: &mut SimNet, t: &str| say_now(net, "alice", &g, t);
    let read_id = text(&mut net, "read");
    net.run_for(5_000).expect("run");
    let w = cancel(&mut net, &read_id).expect("cancel");
    assert_eq!(
        (w.gone, w.has.as_slice(), w.maybe.len()),
        (false, &[bob][..], 0)
    );

    crash(&mut net, &["bob"]);
    let left = text(&mut net, "left");
    net.run_for(10 * MIN).expect("run");
    // 80 more: some of them encrypted, none of them gone out
    let many: Vec<String> = (0..80).map(|k| text(&mut net, &format!("m{k}"))).collect();
    let behind = {
        rename(&mut net, "alice", &g, "a change");
        text(&mut net, "behind a change")
    };
    net.run_for(MIN).expect("run");
    restart(&mut net, "alice");
    let since = net.log.len();
    net.events("alice");
    let w = cancel(&mut net, &left).expect("cancel");
    assert_eq!((w.gone, w.maybe.as_slice()), (false, &[bob][..]));
    assert_eq!(
        fates(&mut net, "alice", &g, &left)["bob"],
        (DeliveryState::Failed, Some("cancelled".into()))
    );
    assert_eq!(
        net.events("alice")
            .iter()
            .filter(
                |e| matches!(e, NodeEvent::Delivery { reason: Some(r), .. } if r == "cancelled")
            )
            .count(),
        1
    );
    // encrypted and never sent; not encrypted; behind a change
    for id in [&many[40], &many[79], &behind] {
        let wires = net.n("alice").db().own_wires(&g, id).expect("wires");
        assert_eq!(wires.len(), usize::from(*id == many[40]));
        let w = cancel(&mut net, id).expect("cancel");
        assert!(w.gone, "{w:?}");
        for wire in wires {
            // to the engine it is as if it had not been written
            let id = MessageId::new(wire.to_vec());
            let r = net.n("alice").host().storage.get_message(&id);
            assert_eq!(r.expect("record").state, EngineState::Failed);
        }
        assert!(fates(&mut net, "alice", &g, id).is_empty());
        assert!(
            rows(&mut net, "alice", &g)
                .iter()
                .all(|r| r.app_event_id != **id),
            "forgotten"
        );
        assert!(matches!(
            cancel(&mut net, id),
            Err(NodeError::Refused("no_such_message"))
        ));
    }
    // what left when Alice started again is lost with the rest
    net.run_for(1_000).expect("run");
    start(&mut net, &["bob"]);
    assert!(net.settle(2 * HOUR).expect("settle"));
    let want: Vec<String> = ["read".to_owned()]
        .into_iter()
        .chain((0..79).filter(|k| *k != 40).map(|k| format!("m{k}")))
        .collect();
    assert_eq!(sorted(read(&mut net, "bob", &g)), sorted(want));
    assert_eq!(copies_sent(&mut net, "alice", "bob", &g, &left, since), 0);

    // it had arrived, and the word of it was lost: said when it comes
    let a = net.idx("alice");
    let deaf = drop_while(&mut net, move |s| s.to == Some(a));
    let id = text(&mut net, "arrives");
    net.run_for(10_000).expect("run");
    let wire = net.n("alice").db().own_wires(&g, &id).expect("wires")[0];
    let w = cancel(&mut net, &id).expect("cancel");
    assert_eq!(w.maybe, [bob]);
    let copy = frames(&net, "alice", "bob", 0)
        .into_iter()
        .find(|(_, f)| f.id == frame_id_of(&wire))
        .expect("the frame")
        .0;
    deaf.set(false);
    // a duplicate the network kept back
    let (src, to) = (net.nodes[a].dest, net.idx("bob"));
    net.inject(src, to, &copy.bytes).expect("inject");
    net.run_for(10_000).expect("run");
    delivered_at(&mut net, "alice", &g, &id, &["bob"]);
    g0(&net, "ob10");
}

/// OB11: a member that lost more than a thousand messages of another one in
/// a row reads the next. (On `main` it never read one of them again, until
/// somebody changed the group.)
#[test]
fn ob11_after_a_thousand_lost() {
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["bob"], 52_110);
    crash(&mut net, &["carol"]);
    let n = 2 * REFRESH_MESSAGES + 100;
    for k in 0..n {
        say_now(&mut net, "alice", &g, &format!("m{k}"));
        net.run_for(300).expect("run");
    }
    net.run_for(MIN).expect("run");
    assert_eq!(read(&mut net, "bob", &g).len() as u64, n);
    assert_eq!(net.n("alice").stat("refresh"), 2, "new keys, by a member");
    assert_eq!(epoch(&mut net, "alice", &g), 1 + 2);
    // nothing of all this makes the engine read through its messages at every
    // step: an own one is kept as one of another member that was read
    let gid = GroupId::new(g.clone());
    let open = net
        .n("alice")
        .host()
        .storage
        .list_openmls_messages_in_states(
            &gid,
            &[EngineState::Sent],
            EpochId(0),
            OpenMlsContentFilter::WithoutProcessedApplications,
        )
        .expect("rows");
    assert_eq!(open.len(), 0, "of {n} the engine still weighs");
    // what she did not take in two weeks is given up
    net.run_for(SYNC_WINDOW_MS + DAY).expect("run");
    let id = say_now(&mut net, "alice", &g, "the next");
    let f = fates(&mut net, "alice", &g, &id);
    assert_ne!(f["carol"].0, DeliveryState::Failed);
    start(&mut net, &["carol"]);
    net.run_for(2 * HOUR).expect("run");
    let got = read(&mut net, "carol", &g);
    report(&format!(
        "OB11 {n} messages, two refreshes; carol, away for 15 days, reads {} of them and: {}",
        got.len() - usize::from(got.contains(&"the next".to_owned())),
        got.last().cloned().unwrap_or_default()
    ));
    assert_eq!(
        fates(&mut net, "alice", &g, &id)["carol"].0,
        DeliveryState::Delivered
    );
    assert!(got.contains(&"the next".to_owned()));
}

/// OB12: thousands of messages to a contact that is away cost nothing while
/// they wait: they are encrypted when they can leave; and all arrive, in
/// order.
#[test]
fn ob12_thousands() {
    let n = 2_000usize;
    let (mut net, g) = group_of(&["alice", "bob"], &["alice"], 52_120);
    crash(&mut net, &["bob"]);
    for k in 0..n {
        say_now(&mut net, "alice", &g, &format!("m{k:04}"));
        net.run_for(1_000).expect("run");
    }
    let encrypted = net
        .n("alice")
        .host()
        .engine
        .outbound_fanouts()
        .expect("fanouts")
        .len();
    assert_eq!(encrypted, 65, "one and the window behind it");
    let bob = net.npub("bob");
    assert_eq!(net.n("alice").waiting_for_test(&bob), n - 65);
    restart(&mut net, "alice");
    let t = net.now;
    start(&mut net, &["bob"]);
    while read(&mut net, "bob", &g).len() < n {
        net.run_for(10_000).expect("run");
        assert!(net.now < t + HOUR, "{}", read(&mut net, "bob", &g).len());
    }
    let took = (net.now - t) / 1_000;
    assert!(net.settle(HOUR).expect("settle"));
    assert_eq!(
        sorted(read(&mut net, "bob", &g)),
        (0..n).map(|k| format!("m{k:04}")).collect::<Vec<_>>()
    );
    // encrypted once each, in the order written
    let mut last = 0;
    for r in rows(&mut net, "alice", &g) {
        if r.direction == Direction::Out && r.kind == 9 {
            let db = net.n("alice").db();
            let wires = db.own_wires(&g, &r.app_event_id).expect("wires");
            assert_eq!(wires.len(), 1);
            let no = db.own_event(&wires[0]).expect("db").expect("event").no;
            assert!(no > last);
            last = no;
        }
    }
    report(&format!(
        "OB12 {n} messages to an absent contact: 65 encrypted while it is away; all read {took} s after its return"
    ));
    g0(&net, "ob12");
}

/// OB13: a contact that is away is asked now and then, not flooded, however
/// much waits for it; it gets everything when it is back, whether it says so
/// or not.
#[test]
fn ob13_an_absent_contact_is_asked() {
    for (n, size) in [(1usize, 20usize), (70, 20), (20, 10_000)] {
        let (mut net, g) = group_of(&["alice", "bob"], &["alice"], 52_130);
        let b = net.idx("bob");
        let away = drop_while(&mut net, move |s| s.from == b || s.to == Some(b));
        for k in 0..n {
            say_now(&mut net, "alice", &g, &format!("{k} {}", "x".repeat(size)));
        }
        let day = |net: &mut SimNet, ms: u64| {
            let s = net.log.len();
            net.run_for(ms).expect("run");
            let sent = &net.log[s..];
            (
                sent.len(),
                sent.iter().map(|x| x.bytes.len()).sum::<usize>(),
            )
        };
        day(&mut net, HOUR);
        let first = day(&mut net, DAY - HOUR);
        let third = day(&mut net, DAY);
        let third = (third.0.max(day(&mut net, DAY).0), third.1);
        report(&format!(
            "OB13 {n} messages of {size} characters: {} datagrams, {} kB on the first day (from its second hour), {} a day later on",
            first.0,
            first.1 / 1_000,
            third.0
        ));
        assert!(first.0 <= 400, "{first:?}");
        assert!(third.0 <= 80, "{third:?}");
        assert!((third.0) >= 20, "it goes on asking: {third:?}");
        // the network is back, and Bob says nothing by himself
        away.set(false);
        let t = net.now;
        while read(&mut net, "bob", &g).len() < n {
            net.run_for(10_000).expect("run");
            assert!(net.now < t + 100 * MIN);
        }
        // away again, and this time he starts anew and writes himself
        away.set(true);
        say_now(&mut net, "alice", &g, "again");
        net.run_for(2 * DAY).expect("run");
        away.set(false);
        let t = net.now;
        say_now(&mut net, "bob", &g, "hello");
        while !read(&mut net, "bob", &g).contains(&"again".to_owned()) {
            net.run_for(100).expect("run");
            assert!(net.now < t + 5_000, "as soon as he is heard");
        }
        g0(&net, &format!("ob13 {n}"));
    }
}

/// `who` forgets the KeyPackages it gave out.
fn forget_kps(net: &mut SimNet, who: &str) -> usize {
    let kps = net.n(who).db().kp_unconsumed_all().expect("kps");
    for k in &kps {
        let kp = KeyPackage::new(k.kp.clone()).with_protocol_profile(ProtocolProfile::Current);
        net.n(who)
            .host_mut()
            .engine
            .delete_key_package(&kp)
            .expect("delete");
    }
    kps.len()
}

/// OB14: a member that cannot join from its invitation says so. It is not
/// sent the invitation for ever; the node removes it and invites it anew by
/// itself, once, also when nobody else is in the group; what was written for
/// it meanwhile reaches it. (On `main` both sides said nothing, and the
/// invitation was sent for ever.)
#[test]
fn ob14_an_invitation_of_no_use() {
    for others in [true, false] {
        let mut net = SimNet::new(&["alice", "bob", "carol"], 52_140).expect("net");
        let names: &[&str] = if others { &["carol"] } else { &[] };
        let who: Vec<Npub> = names.iter().map(|n| net.npub(n)).collect();
        let (alice, bob) = (net.npub("alice"), net.npub("bob"));
        net.call("alice", |n, now| n.create_group("x", &who, &[alice], now))
            .expect("create");
        assert!(net.settle(HOUR).expect("settle"));
        let g = net
            .events("alice")
            .into_iter()
            .find_map(|e| match e {
                NodeEvent::GroupCreated { group, .. } => Some(group),
                _ => None,
            })
            .expect("group");
        let b = net.idx("bob");
        let hold = drop_while(&mut net, move |s| {
            s.to == Some(b) && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::Event)
        });
        net.call("alice", |n, now| n.invite(&g, &[bob], now))
            .expect("invite");
        net.run_for(MIN).expect("run");
        assert_eq!(forget_kps(&mut net, "bob"), 1);
        let id = say_now(&mut net, "alice", &g, "for bob too");
        net.run_for(MIN).expect("run");
        net.events("alice");
        hold.set(false);
        assert!(net.settle(2 * HOUR).expect("settle"));
        let evs = net.events("alice");
        assert_eq!(
            evs.iter()
                .filter(|e| **e
                    == NodeEvent::WelcomeFailed {
                        group: g.clone(),
                        to: bob
                    })
                .count(),
            1
        );
        assert_eq!(
            net.events("bob")
                .iter()
                .filter(|e| matches!(e, NodeEvent::WelcomeUnusable { from, .. } if *from == alice))
                .count(),
            1
        );
        assert_eq!(net.n("alice").stat("invited_anew"), 1);
        assert!(members(&mut net, "bob", &g).contains("bob"), "he is in");
        let all: Vec<&str> = ["alice", "bob"]
            .into_iter()
            .chain(names.iter().copied())
            .collect();
        assert_snapshots_equal(&mut net, &all, &g);
        assert_eq!(read(&mut net, "bob", &g), ["for bob too"], "{others}");
        delivered_at(
            &mut net,
            "alice",
            &g,
            &id,
            if others { &["bob", "carol"] } else { &["bob"] },
        );
        g0(&net, "ob14");
    }

    // a member that never can: not for ever, and it is said
    let mut net = SimNet::new(&["alice", "bob", "carol"], 52_142).expect("net");
    let g = found(&mut net, "alice", &["carol"], &["alice"]);
    let bob = net.npub("bob");
    net.call("alice", |n, now| n.invite(&g, &[bob], now))
        .expect("invite");
    let mut lost = 0;
    let t = net.now;
    while net.now < t + 3 * HOUR {
        lost += forget_kps(&mut net, "bob").min(1);
        net.run_for(20).expect("run");
        if net.n("alice").stat("welcome_unusable_there") == 2 {
            break;
        }
    }
    assert!(lost > 0);
    let id = say_now(&mut net, "alice", &g, "without him");
    assert!(net.settle(2 * HOUR).expect("settle"));
    assert_eq!(net.n("alice").stat("invited_anew"), 1, "once only");
    let f = fates(&mut net, "alice", &g, &id);
    assert_eq!(f["bob"], (DeliveryState::Failed, Some("not_joined".into())));
    assert_eq!(f["carol"], (DeliveryState::Delivered, None));
    // (alice and carol look once whether they have the same)
    net.run_for(HOUR).expect("run");
    let s = net.log.len();
    net.run_for(DAY).expect("run");
    assert!(net.log.len() - s < 10, "nothing goes on being sent");
}

/// OB15: a group with nobody else in it can be changed: the change counts at
/// once. (On `main` the first one waited for an answer nobody could give,
/// every later one was refused, and nobody could be invited.)
#[test]
fn ob15_alone() {
    for point in [
        None,
        Some(CrashPoint::AfterSendBeforeFreeze),
        Some(CrashPoint::AfterFreezeBeforeTransmit),
    ] {
        let mut net = SimNet::new(&["alice", "bob"], 52_150).expect("net");
        let (alice, bob) = (net.npub("alice"), net.npub("bob"));
        net.call("alice", |n, now| {
            n.create_group("alone", &[], &[alice], now)
        })
        .expect("create");
        net.run_for(1_000).expect("run");
        let g = net
            .events("alice")
            .into_iter()
            .find_map(|e| match e {
                NodeEvent::GroupCreated { group, .. } => Some(group),
                _ => None,
            })
            .expect("group");
        let note = say_now(&mut net, "alice", &g, "to myself");
        if let Some(p) = point {
            net.n("alice").arm_crash(p);
        }
        let r = net.call("alice", |n, now| n.rename(&g, "one", now));
        assert_eq!(r.is_err(), point.is_some());
        up(&mut net, "alice");
        net.run_for(1_000).expect("run");
        rename(&mut net, "alice", &g, "two");
        net.run_for(1_000).expect("run");
        assert_eq!(epoch(&mut net, "alice", &g), 2, "{point:?}");
        assert!(
            net.n("alice")
                .host()
                .engine
                .outbound_fanouts()
                .expect("fanouts")
                .is_empty(),
            "owed to nobody"
        );
        assert!(fates(&mut net, "alice", &g, &note).is_empty());
        net.call("alice", |n, now| n.invite(&g, &[bob], now))
            .expect("invite");
        assert!(net.settle(HOUR).expect("settle"));
        assert_snapshots_equal(&mut net, &["alice", "bob"], &g);
        assert_eq!(snapshot(&mut net, "bob", &g).group_name, "two");
        // gone, and somebody else comes
        net.call("alice", |n, now| n.remove(&g, &[bob], now))
            .expect("remove");
        assert!(net.settle(HOUR).expect("settle"));
        rename(&mut net, "alice", &g, "three");
        net.call("alice", |n, now| n.invite(&g, &[bob], now))
            .expect("invite");
        say_now(&mut net, "alice", &g, "hello again");
        assert!(net.settle(HOUR).expect("settle"));
        assert_eq!(snapshot(&mut net, "alice", &g).group_name, "three");
        assert_eq!(epoch(&mut net, "alice", &g), 6);
    }
}

/// OB16: a message the engine fails at time after time is not asked about
/// for ever: its sender is told, and encrypts it again; the user is told
/// once. (On `main` only a counter knew.) A gap of more than a thousand
/// messages, as a group from before the patch may have, heals by itself.
#[test]
fn ob16_the_engine_fails() {
    let (mut net, g) = group_of(&["alice", "bob"], &["alice"], 52_160);
    let trouble = |net: &mut SimNet| {
        net.events("bob")
            .iter()
            .filter(|e| {
                matches!(e, NodeEvent::EngineTrouble { group, what: "message", .. } if *group == g)
            })
            .count()
    };
    for (k, fails) in [1u32, 3, 3].into_iter().enumerate() {
        net.n("bob").fail_ingest_for_test(fails);
        let id = say_now(&mut net, "alice", &g, &format!("m{k}"));
        assert!(net.settle(HOUR).expect("settle"));
        delivered_at(&mut net, "alice", &g, &id, &["bob"]);
        assert_eq!(read(&mut net, "bob", &g).len(), k + 1);
        // a moment's trouble is nobody's business; the rest is said once
        assert_eq!(trouble(&mut net), usize::from(k == 1), "{k}");
        let again = net.n("alice").stat("encrypted_again");
        assert_eq!(again, k as u64, "{k}");
    }

    let gid = GroupId::new(g.clone());
    let now = net.now;
    for k in 0..1_010u64 {
        net.n("alice")
            .host_mut()
            .stage_app(&gid, now / 1000 + k, &format!("lost {k}"), now)
            .expect("stage");
    }
    let bob = inim_mls::cgka_traits::types::MemberId::new(net.npub("bob").to_vec());
    let made: Vec<MessageId> = net
        .n("alice")
        .host()
        .engine
        .outbound_fanouts()
        .expect("fanouts")
        .iter()
        .map(|f| f.message_id().clone())
        .collect();
    for id in made {
        net.n("alice")
            .host_mut()
            .fail_target(&id, &bob)
            .expect("fail");
    }
    let id = say_now(&mut net, "alice", &g, "behind the gap");
    assert!(net.settle(HOUR).expect("settle"));
    delivered_at(&mut net, "alice", &g, &id, &["bob"]);
    assert_eq!(net.n("alice").stat("refresh"), 1);
    assert!(read(&mut net, "bob", &g).contains(&"behind the gap".to_owned()));
}

/// OB17 (AC-P5-D05): the same thing twice, by whatever way it comes, is one
/// thing: answered again, stored once, applied once.
#[test]
fn ob17_duplicates() {
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice"], 52_170);
    let (a, b) = (net.idx("alice"), net.idx("bob"));
    let since = net.log.len();
    let long = "x".repeat(9_000);
    let id = say_now(&mut net, "alice", &g, &long);
    let id2 = say_now(&mut net, "alice", &g, "short");
    assert!(net.settle(HOUR).expect("settle"));
    rename(&mut net, "alice", &g, "renamed");
    assert!(net.settle(HOUR).expect("settle"));
    let all: Vec<Sent> = frames(&net, "alice", "bob", since)
        .into_iter()
        .filter(|(_, f)| f.t == FrameType::Event)
        .map(|(s, _)| s)
        .collect();
    assert_eq!(all.len(), 4, "two fragments, a message, a change");
    let src = net.nodes[a].dest;
    let count = |net: &mut SimNet| {
        (
            rows(net, "bob", &g)
                .iter()
                .filter(|r| r.app_event_id == id || r.app_event_id == id2)
                .count(),
            epoch(net, "bob", &g),
        )
    };
    let want = count(&mut net);
    assert_eq!(want, (2, 2));
    let mut answers = Vec::new();
    // at once, after ten minutes (the frames of the last ten are kept in
    // memory), after a restart, after two weeks and nine more changes
    for when in ["at once", "11 minutes later", "restarted", "weeks later"] {
        match when {
            "11 minutes later" => net.run_for(11 * MIN).expect("run"),
            "restarted" => restart(&mut net, "bob"),
            "weeks later" => {
                for k in 0..9 {
                    rename(&mut net, "alice", &g, &format!("n{k}"));
                    assert!(net.settle(HOUR).expect("settle"));
                }
                net.run_for(16 * DAY).expect("run");
            }
            _ => {}
        }
        let before = count(&mut net);
        net.events("bob");
        let s = net.log.len();
        for x in &all {
            net.inject(src, b, &x.bytes).expect("inject");
            net.run_for(1_000).expect("run");
        }
        net.run_for(MIN).expect("run");
        assert_eq!(count(&mut net), before, "{when}");
        assert!(
            net.events("bob")
                .iter()
                .all(|e| !matches!(e, NodeEvent::Message { .. })),
            "{when}: nobody is told twice"
        );
        let back = acks(&frames(&net, "bob", "alice", s));
        let said: BTreeMap<[u8; 16], BTreeSet<String>> = back
            .iter()
            .flat_map(|(_, a)| &a.entries)
            .fold(BTreeMap::new(), |mut m, e| {
                m.entry(e.id)
                    .or_insert_with(BTreeSet::new)
                    .insert(if e.frags.is_some() {
                        "part".to_owned()
                    } else {
                        format!("{:?}", e.level)
                    });
                m
            });
        // every frame is answered as it was the first time: the messages
        // are stored; the change is taken, or older than the engine knows
        for x in [&id, &id2] {
            let wire = net.n("alice").db().own_wires(&g, x).expect("wires")[0];
            assert!(
                said[&frame_id_of(&wire)].contains("Delivered"),
                "{when}: {said:?}"
            );
        }
        answers.push(said.len());
    }
    assert_eq!(answers, [3, 3, 3, 3], "two messages and a change");
    // sent under another id too, the same message is one message; the user's
    // second request for the same text in the same second as well
    let t = net.now / 1000;
    let x = say(&mut net, "alice", &g, "one", t);
    let y = say(&mut net, "alice", &g, "one", t);
    assert_eq!(x, y);
    let gid = GroupId::new(g.clone());
    let now = net.now;
    let (f, _) = net
        .n("alice")
        .host_mut()
        .stage_app(&gid, t, "one", now)
        .expect("stage");
    assert!(f.is_some(), "another copy of it");
    restart(&mut net, "alice");
    assert!(net.settle(HOUR).expect("settle"));
    for who in ["bob", "carol"] {
        let n = rows(&mut net, who, &g)
            .iter()
            .filter(|r| r.app_event_id == x)
            .count();
        assert_eq!(n, 1, "{who}");
    }
    g0(&net, "ob17");
}

/// OB18: a message written after "remove Carol" is not for her, also when the
/// removal fails after all: it goes to nobody, and the user is told why and
/// decides.
#[test]
fn ob18_the_removal_failed() {
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice"], 52_180);
    let carol = net.npub("carol");
    crash(&mut net, &["bob", "carol"]);
    rename(&mut net, "alice", &g, "first");
    let before = say_now(&mut net, "alice", &g, "before");
    let id = net
        .call("alice", |n, now| n.remove(&g, &[carol], now))
        .expect("remove");
    let secret = say_now(&mut net, "alice", &g, "not for carol");
    net.run_for(MIN).expect("run");
    // the engine refuses it, whatever the reason
    let now = net.now / 1000;
    assert!(
        net.n("alice")
            .db()
            .end_change(id, Some("engine_refused"), now)
            .expect("db")
    );
    net.run_for(MIN).expect("run");
    let after = say_now(&mut net, "alice", &g, "after she was told");
    start(&mut net, &["bob", "carol"]);
    assert!(net.settle(HOUR).expect("settle"));
    for who in ["bob", "carol"] {
        assert_eq!(
            sorted(read(&mut net, who, &g)),
            ["after she was told", "before"],
            "{who}"
        );
        assert_eq!(
            fates(&mut net, "alice", &g, &secret)[who],
            (DeliveryState::Failed, Some("not_removed".into())),
            "{who}"
        );
    }
    for id in [&before, &after] {
        delivered_at(&mut net, "alice", &g, id, &["bob", "carol"]);
    }
    net.call("alice", |n, now| n.send_again(&g, &secret, now))
        .expect("she says so");
    assert!(net.settle(HOUR).expect("settle"));
    delivered_at(&mut net, "alice", &g, &secret, &["bob", "carol"]);
}

/// OB20: a group whose engine has something left that it cannot settle (a
/// member that was removed on a branch it does not know, say) does not keep
/// the node awake; anything new that comes is looked at at once. (Before,
/// such a node woke five times a second for ever.)
#[test]
fn ob20_never_settled() {
    let (mut net, g) = group_of(&["alice", "bob"], &["alice"], 52_200);
    net.n("bob").never_settles_for_test(true);
    say_now(&mut net, "alice", &g, "one");
    net.run_for(MIN).expect("run");
    let wakes = |net: &mut SimNet, ms: u64| {
        let until = net.now + ms;
        let mut n = 0;
        while net.next_event().is_some_and(|t| t <= until) {
            net.step().expect("step");
            n += 1;
        }
        net.run_until(until).expect("run");
        n
    };
    let first = wakes(&mut net, HOUR);
    let later = wakes(&mut net, HOUR);
    report(&format!(
        "OB20 an engine that never settles: {first} wakes in the first hour, {later} in the second"
    ));
    assert!(later <= 20, "{later}");
    assert!(net.quiet(), "nothing is on its way");
    let t = net.now;
    say_now(&mut net, "alice", &g, "two");
    while read(&mut net, "bob", &g).len() < 2 {
        net.run_for(100).expect("run");
        assert!(net.now < t + 5_000, "at once");
    }
    // a change the engine first waits with, for rivals
    net.run_for(HOUR).expect("run");
    let t = net.now;
    rename(&mut net, "alice", &g, "changed");
    while snapshot(&mut net, "bob", &g).group_name != "changed" {
        net.run_for(100).expect("run");
        assert!(net.now < t + 10_000, "at once");
    }
}

/// OB23: a KeyPackage a Welcome came for that was not joined by (an offer to
/// join anew, here) is given out no more, so whoever invites again gets one
/// that works; with two that nothing came for they are given out in turn.
/// (Before, the newest was repeated, its engine refused it, and an invitation
/// that had lost twice was given up after two days.)
#[test]
fn ob23_a_key_package_is_offered_once() {
    let mut net = SimNet::new(&["alice", "bob", "carol", "erin"], 52_230).expect("net");
    let g = found(&mut net, "alice", &["bob", "carol"], &["alice", "bob"]);
    let erin = net.npub("erin");
    let given = |net: &SimNet, since: usize| -> Vec<Vec<u8>> {
        let (e, a) = (net.idx("erin"), net.idx("alice"));
        net.log[since..]
            .iter()
            .filter(|s| s.from == e && s.to == Some(a))
            .filter_map(|s| Frame::decode(&s.bytes).ok())
            .filter(|f| f.t == FrameType::KpResp)
            .filter_map(|f| match KpResp::decode(&f.body).expect("body").result {
                KpResult::KeyPackage(k) => Some(k),
                KpResult::Error(_) => None,
            })
            .collect()
    };
    let start_log = net.log.len();
    // Alice's invitation loses against Bob's changes: Erin has a copy of the
    // branch that lost, and what comes next is an offer
    let side: BTreeSet<usize> = ["alice", "erin"].iter().map(|n| net.idx(n)).collect();
    net.partitions.push(Partition {
        from_ms: net.now,
        until_ms: net.now + 2 * MIN,
        side,
    });
    net.call("alice", |n, now| n.invite(&g, &[erin], now))
        .expect("invite");
    for k in 0..3 {
        net.run_for(20 * SEC).expect("run");
        let name = format!("bob {k}");
        net.call("bob", |n, now| n.rename(&g, &name, now))
            .expect("rename");
    }
    assert!(net.settle(HOUR).expect("settle"));
    let offers = net.n("erin").rejoin_offers(&g).expect("offers");
    assert_eq!(offers.len(), 1);
    let before = given(&net, start_log);
    assert!(net.n("erin").stat("kp_spent") >= 1);
    // nobody gets one of those again
    let since = net.log.len();
    for _ in 0..4 {
        net.call("alice", |n, now| n.fetch_key_package(erin, now))
            .expect("fetch");
        net.run_for(5 * SEC).expect("run");
    }
    let now_given = given(&net, since);
    assert_eq!(now_given.len(), 4);
    for k in &now_given {
        assert!(!before.contains(k), "one that a Welcome came for");
    }
    assert_ne!(now_given[0], now_given[1]);
    assert_eq!(now_given[0], now_given[2], "in turn");
    assert_eq!(now_given[1], now_given[3], "in turn");
    // the offer still works
    let w = offers[0].welcome_id.clone();
    net.call("erin", |n, now| n.confirm_rejoin(&g, &w, now))
        .expect("she agrees");
    assert!(net.settle(HOUR).expect("settle"));
    let one = snapshot(&mut net, "bob", &g);
    for who in ["alice", "carol", "erin"] {
        assert_eq!(snapshot(&mut net, who, &g), one, "{who}");
    }
    let c = net.n("alice").changes().expect("changes");
    let invite = c.iter().find(|c| c.kind == ChangeKind::Invite);
    assert_eq!(invite.map(|c| c.state), Some(ChangeState::Applied));
    // no KeyPackage is to be had when the invitation is to be made again: the
    // engine asks on a schedule of its own, up to a day apart, and nothing
    // else wakes the node for it
    let mut net = SimNet::new(&["alice", "bob", "carol", "erin"], 52_231).expect("net");
    let g = found(&mut net, "alice", &["bob", "carol"], &["alice", "bob"]);
    let e = net.idx("erin");
    let side: BTreeSet<usize> = [net.idx("alice"), e].into_iter().collect();
    net.partitions.push(Partition {
        from_ms: net.now,
        until_ms: net.now + 2 * MIN,
        side,
    });
    net.call("alice", |n, now| n.invite(&g, &[erin], now))
        .expect("invite");
    for k in 0..3 {
        net.run_for(20 * SEC).expect("run");
        let name = format!("bob {k}");
        net.call("bob", |n, now| n.rename(&g, &name, now))
            .expect("rename");
    }
    let lost = drop_while(&mut net, move |s| {
        s.to == Some(e) && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::KpFetch)
    });
    net.run_for(5 * HOUR).expect("run");
    assert!(net.n("alice").stat("reinvite_lookup_failed") >= 4);
    lost.set(false);
    let t = net.now;
    while !groups_of(&mut net, "erin").contains(&"bob 2".to_owned()) {
        net.run_for(MIN).expect("run");
        assert!(net.now < t + 7 * HOUR, "the schedule is kept");
        for o in net.n("erin").rejoin_offers(&g).expect("offers") {
            let gg = g.clone();
            net.call("erin", move |n, now| {
                n.confirm_rejoin(&gg, &o.welcome_id, now)
            })
            .expect("she agrees");
        }
    }
    report(&format!(
        "OB23 {} KeyPackages given out while the invitation lost; the four asked for later are two others in turn; Erin's offer still worked",
        before.len()
    ));
    g0(&net, "ob23");
}

/// OB27: an invitation that lost is to be made again while whoever was
/// invited is away. Her KeyPackage is asked for as anything else is (before,
/// the node woke once a second for as long), and again on the engine's own
/// schedule; also after both started again at the same time and nothing else
/// happens (before, never).
#[test]
fn ob27_an_invitation_to_make_again() {
    let (mut woke, mut after) = (Vec::new(), Vec::new());
    for restart in [false, true] {
        let who = ["alice", "bob", "carol", "erin"];
        let mut net = SimNet::new(&who, 52_270 + u64::from(restart)).expect("net");
        let g = found(&mut net, "alice", &["bob", "carol"], &["alice", "bob"]);
        let (a, e, erin) = (net.idx("alice"), net.idx("erin"), net.npub("erin"));
        net.partitions.push(Partition {
            from_ms: net.now,
            until_ms: net.now + 2 * MIN,
            side: [a, e].into_iter().collect(),
        });
        net.call("alice", |n, now| n.invite(&g, &[erin], now))
            .expect("invite");
        for k in 0..3 {
            net.run_for(20 * SEC).expect("run");
            rename(&mut net, "bob", &g, &format!("bob {k}"));
        }
        net.crash(e);
        net.run_for(5 * MIN).expect("run");
        let left = net.n("alice").host().engine.pending_reinvites();
        assert_eq!(left.expect("engine").len(), 1, "it lost");
        let until = net.now + 30 * MIN;
        let mut n = 0;
        while net.next_event().is_some_and(|t| t <= until) {
            net.step().expect("step");
            n += 1;
        }
        net.run_until(until).expect("run");
        assert!(n <= 200, "{n} wakes in half an hour");
        woke.push(n);
        if restart {
            net.crash(a);
            net.run_for(SEC).expect("run");
            net.start(a).expect("start");
        }
        net.start(e).expect("start");
        let t = net.now;
        while !groups_of(&mut net, "erin").contains(&"bob 2".to_owned()) {
            net.run_for(MIN).expect("run");
            assert!(net.now < t + 7 * HOUR, "restart {restart}: never made");
            for o in net.n("erin").rejoin_offers(&g).expect("offers") {
                let gg = g.clone();
                net.call("erin", move |n, now| {
                    n.confirm_rejoin(&gg, &o.welcome_id, now)
                })
                .expect("she agrees");
            }
        }
        after.push((net.now - t) / MIN);
        assert!(net.settle(HOUR).expect("settle"));
        let one = snapshot(&mut net, "bob", &g);
        for w in who {
            assert_eq!(snapshot(&mut net, w, &g), one, "{w}");
        }
        g0(&net, "ob27");
    }
    report(&format!(
        "OB27 an invitation to make again, she is away: {woke:?} wakes in half an hour; made {after:?} min after she is back (the second time both had started again)"
    ));
}

/// OB24: a group message that comes before the invitation it needs is
/// answered: "nothing of it yet". Whoever sent it knows that the member is
/// there, goes on at the usual pace, and what else it has for it is not held
/// up. (Before, it heard nothing, as from somebody who is away.)
#[test]
fn ob24_not_yet() {
    let (mut net, other) = group_of(&["alice", "bob", "carol"], &["alice"], 52_240);
    let (bob, carol) = (net.npub("bob"), net.npub("carol"));
    let b = net.idx("bob");
    // Bob's invitation is lost for five minutes, and all he says of himself
    let hold = drop_while(&mut net, move |s| {
        s.to == Some(b)
            && Frame::decode(&s.bytes).is_ok_and(|f| {
                f.t == FrameType::Event
                    && EventBody::decode(&f.body).is_ok_and(|e| e.kind == EventKind::Welcome)
            })
    });
    let alice = net.npub("alice");
    net.events("alice");
    net.call("alice", |n, now| {
        n.create_group("late", &[bob, carol], &[alice], now)
    })
    .expect("create");
    net.run_for(MIN).expect("run");
    let g = net
        .events("alice")
        .into_iter()
        .find_map(|e| match e {
            NodeEvent::GroupCreated { group, .. } => Some(group),
            _ => None,
        })
        .expect("group");
    let since = net.log.len();
    let id = say_now(&mut net, "alice", &g, "too early");
    net.run_for(4 * MIN).expect("run");
    let early = net.n("bob").stat("before_join");
    assert!((3..=12).contains(&early), "{early}");
    assert_eq!(
        copies_sent(&mut net, "alice", "bob", &g, &id, since) as u64,
        early
    );
    // the other group: at once
    let t = net.now;
    say_now(&mut net, "alice", &other, "meanwhile");
    while read(&mut net, "bob", &other).is_empty() {
        net.run_for(100).expect("run");
        assert!(net.now < t + 2_000);
    }
    hold.set(false);
    let t = net.now;
    while read(&mut net, "bob", &g).is_empty() {
        net.run_for(1_000).expect("run");
        assert!(net.now < t + 10 * MIN);
    }
    let took = net.now - t;
    assert!(net.settle(HOUR).expect("settle"));
    delivered_at(&mut net, "alice", &g, &id, &["bob", "carol"]);
    no_wire_errors(&mut net, &["alice", "bob", "carol"]);
    report(&format!(
        "OB24 a message ahead of its invitation: answered {early} times in 4 min, read {} s after the invitation could pass",
        took / SEC
    ));
    g0(&net, "ob24");
}

/// OB25: members choose between two branches of a group by the messages on
/// them, too, so a message that some have and others never get can keep the
/// group split. A withdrawn one that has left leaves an empty one in its
/// place, if no other of the same epoch does; when the group has moved on
/// since, it cannot be withdrawn any more. (Found by OB19, histories 1045 and
/// 1119.)
#[test]
fn ob25_a_withdrawn_message_and_the_branches() {
    let names = ["alice", "bob", "carol", "dave"];
    let mut blanks = 0;
    for seed in 0..8u64 {
        let (mut net, g) = group_of(&names, &["alice", "bob"], 52_250 + seed);
        let side: BTreeSet<usize> = [net.idx("alice"), net.idx("carol")].into_iter().collect();
        net.partitions.push(Partition {
            from_ms: net.now,
            until_ms: net.now + 3 * MIN,
            side,
        });
        // two branches of one change each; on Bob's two members write, on
        // Alice's one: Bob's weighs more
        rename(&mut net, "alice", &g, "by alice");
        rename(&mut net, "bob", &g, "by bob");
        net.run_for(20 * SEC).expect("run");
        let a = say_now(&mut net, "alice", &g, "a");
        let m = say_now(&mut net, "bob", &g, "withdrawn");
        net.run_for(5 * SEC).expect("run");
        say_now(&mut net, "dave", &g, "d");
        net.run_for(5 * SEC).expect("run");
        let gg = g.clone();
        let id = m.clone();
        let w = net
            .call("bob", move |n, now| n.cancel_message(&gg, &id, now))
            .expect("cancel");
        assert_eq!(w.has, [net.npub("dave")]);
        assert_eq!(w.maybe.len(), 2);
        blanks += net.n("bob").stat("blank");
        net.run_for(3 * MIN).expect("run");
        assert!(net.settle(2 * HOUR).expect("settle"), "{seed}");
        assert_snapshots_equal(&mut net, &names, &g);
        assert_eq!(
            snapshot(&mut net, "alice", &g).group_name,
            "by bob",
            "{seed}"
        );
        assert_eq!(read(&mut net, "alice", &g), ["d"]);
        assert_eq!(sorted(read(&mut net, "carol", &g)), ["a", "d"]);
        delivered_at(&mut net, "alice", &g, &a, &["bob", "carol", "dave"]);
        g0(&net, &format!("ob25 {seed}"));
    }
    assert_eq!(blanks, 8, "one each time");

    // another message of the epoch stands for it; when the epoch is over and
    // there is none, it goes on
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice", "bob"], 52_258);
    let cancel = |net: &mut SimNet, id: &str| {
        let (g, id) = (g.clone(), id.to_owned());
        net.call("bob", move |n, now| n.cancel_message(&g, &id, now))
    };
    crash(&mut net, &["alice"]);
    let one = say_now(&mut net, "bob", &g, "one");
    let two = say_now(&mut net, "bob", &g, "two");
    net.run_for(5 * SEC).expect("run");
    cancel(&mut net, &one).expect("the other one stands for it");
    assert_eq!(net.n("bob").stat("blank"), 0);
    assert_eq!(net.n("bob").stat("withdrawn_said"), 1, "to be passed on");
    rename(&mut net, "bob", &g, "moved on");
    net.run_for(5 * SEC).expect("run");
    assert_eq!(epoch(&mut net, "carol", &g), 2);
    let three = say_now(&mut net, "bob", &g, "three");
    net.run_for(5 * SEC).expect("run");
    rename(&mut net, "bob", &g, "and on");
    net.run_for(5 * SEC).expect("run");
    assert!(matches!(
        cancel(&mut net, &three),
        Err(NodeError::Refused("already_sent"))
    ));
    assert_eq!(
        fates(&mut net, "bob", &g, &three)["alice"].0,
        DeliveryState::Sent,
        "nothing changed"
    );
    start(&mut net, &["alice"]);
    assert!(net.settle(HOUR).expect("settle"));
    assert_eq!(read(&mut net, "alice", &g), ["two", "three"]);
    delivered_at(&mut net, "bob", &g, &two, &["alice", "carol"]);
    delivered_at(&mut net, "bob", &g, &three, &["alice", "carol"]);
}

/// Nobody was sent anything it could not decode.
fn no_wire_errors(net: &mut SimNet, names: &[&str]) {
    for who in names {
        for what in [
            "wire_cbor",
            "wire_shape",
            "wire_fragment",
            "wire_unknown_type",
        ] {
            assert_eq!(net.n(who).stat(what), 0, "{who}: {what}");
        }
    }
}

/// What a random history did.
#[derive(Default)]
struct Did {
    messages: usize,
    changes: BTreeMap<(ChangeKind, ChangeState), usize>,
    why: BTreeMap<String, usize>,
    cancelled: usize,
}

const WHO: [&str; 5] = ["alice", "bob", "carol", "dave", "erin"];

/// Whether the network is split, or was a moment ago.
fn split(net: &SimNet) -> bool {
    net.partitions
        .iter()
        .any(|p| (p.from_ms..p.until_ms + MIN).contains(&net.now))
}

/// Whether `who` may make another change now. The engine goes back 6 changes
/// at most: two admins that both go further from the last state they shared
/// never meet again (p5-results, finding 1 of patch 2). So neither goes more
/// than 3 past `common`, the last epoch both were seen in together, with what
/// it has asked for already.
fn may(net: &mut SimNet, g: &[u8], common: &mut u64, who: &str) -> bool {
    let up = ["alice", "bob"].iter().all(|w| {
        let i = net.idx(w);
        net.is_up(i)
    });
    if up {
        let (a, b) = (snapshot(net, "alice", g), snapshot(net, "bob", g));
        if a == b {
            *common = a.epoch;
        }
    }
    let open = net
        .n(who)
        .changes()
        .expect("changes")
        .iter()
        .filter(|c| !matches!(c.state, ChangeState::Applied | ChangeState::Failed))
        .count() as u64;
    epoch(net, who, g) + open < *common + 3
}

/// One random history: Alice and Bob change the group, everybody writes,
/// messages and changes are withdrawn, Dave is removed and Erin invited,
/// nodes crash, the network splits and loses.
fn history(seed: u64, did: &mut Did) {
    let mut rng = Rng::new(0x0b19_0000 + seed);
    let mut net = SimNet::new(&WHO, 900_000 + seed).expect("net");
    let g = found(
        &mut net,
        "alice",
        &["bob", "carol", "dave"],
        &["alice", "bob"],
    );
    net.keep_log = false;
    if seed.is_multiple_of(3) {
        for who in WHO {
            net.slow_engine(who, 40).expect("slow");
        }
    }
    net.faults = Faults {
        loss: 0.3 * rng.unit(),
        dup: 0.1 * rng.unit(),
        base_delay_ms: 50 + rng.below(1_500),
        jitter_ms: rng.below(3_000),
    };
    let dave = net.npub("dave");
    let erin = net.npub("erin");
    // author → its messages in order: (id, text, written after its removal
    // of Dave, and before anybody told it that he could not be removed)
    let mut said: BTreeMap<&str, Vec<(String, String, bool)>> = BTreeMap::new();
    let mut gone: Vec<String> = Vec::new();
    let mut asked: BTreeSet<&str> = BTreeSet::new();
    let mut invited = false;
    let mut k = 0;
    let mut common = 1;
    for step in 0..150u64 {
        let who = WHO[rng.below(5) as usize];
        let i = net.idx(who);
        match rng.below(100) {
            0..=54 if net.is_up(i) && who != "erin" => {
                let text = format!("{who} {k}");
                k += 1;
                let t = net.now / 1000;
                if let Ok(id) = net.call(who, |n, now| n.send_text(&g, &text, t, now)) {
                    let after = removes(&mut net, who);
                    said.entry(who).or_default().push((id, text, after));
                    did.messages += 1;
                }
            }
            55..=66 => {
                let who = ["alice", "bob"][rng.below(2) as usize];
                let i = net.idx(who);
                if net.is_up(i) && may(&mut net, &g, &mut common, who) {
                    let name = format!("{who} {step}");
                    let _ = net.call(who, |n, now| n.rename(&g, &name, now));
                }
            }
            67..=72 if net.is_up(i) => {
                // withdraws one of its last messages
                let mine = said.entry(who).or_default();
                if !mine.is_empty() {
                    let at = mine.len() - 1 - rng.below(mine.len().min(6) as u64) as usize;
                    let (id, text, _) = mine[at].clone();
                    let gg = g.clone();
                    if let Ok(w) = net.call(who, move |n, now| n.cancel_message(&gg, &id, now)) {
                        did.cancelled += 1;
                        if w.gone {
                            gone.push(text);
                            mine.remove(at);
                        }
                    }
                }
            }
            73..=76 if net.is_up(i) => {
                let open: Vec<OpId> = net
                    .n(who)
                    .changes()
                    .expect("changes")
                    .into_iter()
                    .filter(|c| c.state == ChangeState::Queued && c.kind == ChangeKind::Rename)
                    .map(|c| c.id)
                    .collect();
                if let Some(id) = open.last().copied() {
                    let _ = net.call(who, |n, now| n.cancel_change(id, now));
                }
            }
            77..=79 if step > 40 => {
                let who = ["alice", "bob"][rng.below(2) as usize];
                let i = net.idx(who);
                if net.is_up(i)
                    && !asked.contains(who)
                    && may(&mut net, &g, &mut common, who)
                    && net.call(who, |n, now| n.remove(&g, &[dave], now)).is_ok()
                {
                    asked.insert(who);
                }
            }
            80..=82 if step > 40 && !invited => {
                let i = net.idx("alice");
                if net.is_up(i)
                    && may(&mut net, &g, &mut common, "alice")
                    && net
                        .call("alice", |n, now| n.invite(&g, &[erin], now))
                        .is_ok()
                {
                    invited = true;
                }
            }
            83..=88 => {
                if net.is_up(i) {
                    net.crash(i);
                } else {
                    net.start(i).expect("start");
                }
            }
            89..=90 if !split(&net) => {
                let side: BTreeSet<usize> =
                    [net.idx("alice"), net.idx("carol")].into_iter().collect();
                net.partitions.push(Partition {
                    from_ms: net.now,
                    until_ms: net.now + 20_000 + rng.below(240_000),
                    side,
                });
            }
            91..=92 => net.run_for(10 * MIN).expect("run"),
            _ => {}
        }
        net.run_for(rng.below(6_000)).expect("run");
        for who in WHO {
            net.events(who);
        }
    }
    // everybody is back, and nothing is lost any more
    net.partitions.clear();
    net.faults = Faults::default();
    for who in WHO {
        up(&mut net, who);
    }
    if !net.settle(12 * HOUR).expect("settle") {
        for who in WHO {
            println!("{seed} {who}: {}", net.n(who).busy_for_test());
        }
        panic!("seed {seed} does not settle");
    }
    net.run_for(HOUR).expect("run");
    assert!(net.settle(6 * HOUR).expect("settle"), "seed {seed}");
    // an invitation that lost is made again on the engine's own schedule,
    // which goes up to a day
    let t = net.now;
    while net.now < t + 3 * DAY
        && WHO.into_iter().any(|w| {
            let all = net.n(w).changes().expect("changes");
            all.iter()
                .any(|c| !matches!(c.state, ChangeState::Applied | ChangeState::Failed))
        })
    {
        net.run_for(10 * MIN).expect("run");
    }
    // Erin may hold a copy from an invitation that lost: the new one takes
    // its place when she agrees (ADR-021 item 7)
    for _ in 0..3 {
        for who in WHO {
            for o in net.n(who).rejoin_offers(&g).expect("offers") {
                let gg = g.clone();
                let _ = net.call(who, move |n, now| n.confirm_rejoin(&gg, &o.welcome_id, now));
            }
        }
        net.run_for(MIN).expect("run");
        assert!(net.settle(6 * HOUR).expect("settle"), "seed {seed}");
    }

    let within: Vec<&str> = WHO
        .into_iter()
        .filter(|w| {
            let gid = GroupId::new(g.clone());
            net.n(w)
                .host()
                .engine
                .group_record(&gid)
                .is_ok_and(|r| !r.removed)
        })
        .collect();
    // Dave may not know that he is out (p5-results finding 10 of patch 1)
    let sure: Vec<&str> = within
        .iter()
        .copied()
        .filter(|w| *w != "dave" || asked.is_empty())
        .collect();
    let one = snapshot(&mut net, "alice", &g);
    if sure.iter().any(|w| snapshot(&mut net, w, &g) != one) {
        for w in &within {
            let s = snapshot(&mut net, w, &g);
            let status = net.n(w).group_status(&g);
            println!(
                "{seed} {w}: epoch {}, branch {}, {status:?}, in it {:?}, offers {}; {}; {:?}",
                s.epoch,
                &s.selected_branch_id[..8],
                members(&mut net, w, &g),
                net.n(w).rejoin_offers(&g).expect("offers").len(),
                net.n(w).busy_for_test(),
                net.n(w).stats()
            );
            for c in net.n(w).changes().expect("changes") {
                println!(
                    "    {:?} {:?} {:?} {:?} at {}",
                    c.kind, c.name, c.state, c.reason, c.at
                );
            }
        }
        panic!("seed {seed}: the members are not on one branch");
    }
    no_wire_errors(&mut net, &WHO);
    let now_in = members(&mut net, "alice", &g);
    // every change came to an end, and is what it says
    for who in WHO {
        for c in net.n(who).changes().expect("changes") {
            assert!(
                matches!(c.state, ChangeState::Applied | ChangeState::Failed),
                "seed {seed}: {who}'s {c:?}"
            );
            assert_eq!(c.state == ChangeState::Failed, c.reason.is_some());
            if c.kind == ChangeKind::Remove && c.state == ChangeState::Applied {
                assert!(!now_in.contains("dave"), "seed {seed}: {who}'s {c:?}");
            }
            if c.kind == ChangeKind::Invite && c.state == ChangeState::Applied {
                assert!(now_in.contains("erin"), "seed {seed}: {who}'s {c:?}");
            }
            *did.changes.entry((c.kind, c.state)).or_default() += 1;
        }
    }
    let stored: BTreeMap<&str, BTreeSet<String>> = WHO
        .into_iter()
        .map(|w| (w, read(&mut net, w, &g).into_iter().collect()))
        .collect();
    for (w, has) in &stored {
        for t in &gone {
            assert!(!has.contains(t), "seed {seed}: {w} has {t}, withdrawn");
        }
    }
    for (who, mine) in &said {
        for (id, text, after) in mine {
            assert!(
                !(*after && stored["dave"].contains(text)),
                "seed {seed}: Dave has {text}, written after {who} removed him"
            );
            for (at, (state, reason)) in fates(&mut net, who, &g, id) {
                let has = stored[at.as_str()].contains(text);
                match state {
                    DeliveryState::Delivered => {
                        assert!(has, "seed {seed}: {text} is not at {at}");
                    }
                    DeliveryState::Failed => {
                        *did.why.entry(reason.expect("a reason")).or_default() += 1;
                    }
                    other => assert!(
                        *who == "dave" || at == "dave",
                        "seed {seed}: {text} is {other:?} at {at}"
                    ),
                }
            }
        }
    }
}

/// Whether `who` is removing somebody, or has: a removal that failed was said
/// to have, and what is written then is for everybody in the group again.
fn removes(net: &mut SimNet, who: &str) -> bool {
    let all = net.n(who).changes().expect("changes");
    all.iter()
        .any(|c| c.kind == ChangeKind::Remove && c.state != ChangeState::Failed)
}

/// OB26: a member that was far behind gets two branches at once. The engine
/// weighs them from the oldest rival it still knows, and so counts messages of
/// their common past for the shorter one alone: it takes the shorter one,
/// everybody else is on the longer. It is asked to look once more from where
/// it went, and joins them. (Before, it stayed there until somebody changed
/// the group again, and read nothing until then.)
#[test]
fn ob26_looked_at_again() {
    // not in every history: she may take it in in steps, and be right at once
    let met = (0..8).find(|k| far_behind_two_branches(52_260 + k));
    let met = met.expect("she never went the wrong way: this tests nothing");
    report(&format!(
        "OB26 history {}: carol went the wrong way first, and is with the others",
        met + 1
    ));
}

/// OB26, the other side of it: a branch that is longer and lost for a good
/// reason (two members wrote on the other one) is weighed again once, and
/// stays lost; nobody is kept awake by it.
#[test]
fn ob26_lost_for_a_good_reason() {
    let names = ["alice", "bob", "dave", "erin"];
    let (mut net, g) = group_of(&names, &["alice", "bob"], 52_269);
    let first = epoch(&mut net, "alice", &g);
    let side = ["alice", "dave"].map(|w| net.idx(w)).into_iter().collect();
    net.partitions.push(Partition {
        from_ms: net.now,
        until_ms: net.now + 5 * MIN,
        side,
    });
    rename(&mut net, "bob", &g, "short");
    for k in 0..2 {
        rename(&mut net, "alice", &g, &format!("long {k}"));
        net.run_for(MIN).expect("run");
    }
    say_now(&mut net, "bob", &g, "here we are");
    say_now(&mut net, "erin", &g, "two of us");
    net.run_for(2 * MIN).expect("run");
    assert_eq!(epoch(&mut net, "dave", &g), first + 2);
    assert_eq!(epoch(&mut net, "erin", &g), first + 1);
    net.run_for(10 * MIN).expect("run");
    assert!(net.settle(HOUR).expect("settle"));
    assert_snapshots_equal(&mut net, &names, &g);
    assert_eq!(snapshot(&mut net, "dave", &g).group_name, "short");
    net.run_for(DAY).expect("run");
    for who in ["bob", "dave", "erin"] {
        assert_eq!(net.n(who).host().weighed_again(), 1, "{who}");
    }
    // the commits of the other branch are her own: nothing to ask about
    assert!(net.n("alice").host().weighed_again() <= 1);
    assert!(net.settle(MIN).expect("settle"), "asleep");
}

/// Whether Carol went the wrong way first.
fn far_behind_two_branches(seed: u64) -> bool {
    let names = ["alice", "bob", "carol", "dave", "erin"];
    let (mut net, g) = group_of(&names, &["alice", "bob"], seed);
    // (she would take the changes in in steps of five, and go right at once)
    net.without_sync();
    let first = epoch(&mut net, "alice", &g);
    let apart = |net: &mut SimNet, ms: u64| {
        let side = ["alice", "dave"].map(|w| net.idx(w)).into_iter().collect();
        net.partitions.push(Partition {
            from_ms: net.now,
            until_ms: net.now + ms,
            side,
        });
    };
    // two changes of the same epoch: one of them loses, and everybody knows it
    apart(&mut net, 10 * SEC);
    rename(&mut net, "alice", &g, "one");
    rename(&mut net, "bob", &g, "the other");
    net.run_for(MIN).expect("run");
    assert!(net.settle(HOUR).expect("settle"));
    // as many changes as that one still counts, and a talk in the last epoch
    for k in 0..4 {
        rename(&mut net, "alice", &g, &format!("together {k}"));
        assert!(net.settle(HOUR).expect("settle"));
    }
    for who in ["alice", "bob", "carol"] {
        say_now(&mut net, who, &g, &format!("{who} was here"));
    }
    assert!(net.settle(HOUR).expect("settle"));
    for who in names {
        assert_eq!(epoch(&mut net, who, &g), first + 5, "{who}");
    }
    // Carol is away: three changes, and then two of Bob's and three of
    // Alice's, each with a member that has them
    crash(&mut net, &["carol"]);
    for k in 5..8 {
        rename(&mut net, "alice", &g, &format!("without her {k}"));
        net.run_for(MIN).expect("run");
    }
    apart(&mut net, 5 * MIN);
    for k in 0..3 {
        rename(&mut net, "alice", &g, &format!("alice {k}"));
        if k < 2 {
            rename(&mut net, "bob", &g, &format!("bob {k}"));
        }
        net.run_for(MIN).expect("run");
    }
    assert_eq!(epoch(&mut net, "erin", &g), first + 10);
    assert_eq!(epoch(&mut net, "dave", &g), first + 11);
    net.run_for(30 * MIN).expect("run");
    assert_eq!(epoch(&mut net, "erin", &g), first + 11);
    start(&mut net, &["carol"]);
    assert!(net.settle(HOUR).expect("settle"));
    assert_snapshots_equal(&mut net, &names, &g);
    assert_eq!(snapshot(&mut net, "carol", &g).group_name, "alice 2");
    let id = say_now(&mut net, "alice", &g, "to all of you");
    net.run_for(MIN).expect("run");
    let others = ["bob", "carol", "dave", "erin"];
    delivered_at(&mut net, "alice", &g, &id, &others);
    g0(&net, "ob26");
    let again = net.n("carol").host().weighed_again();
    assert!(again <= 1, "once for each state of affairs");
    again == 1
}

/// OB19: random histories with everything of this patch in them: every
/// change comes to an end that is said and true; what is delivered is
/// stored; what was withdrawn before it left is nowhere; a member that was
/// removed has nothing its remover wrote afterwards; nothing hangs.
#[test]
fn ob19_random() {
    let one: Option<u64> = std::env::var("OUTBOX_SEED")
        .ok()
        .and_then(|v| v.parse().ok());
    let from = one.unwrap_or(0);
    let runs = one.map_or(seeds(8), |_| 1);
    let mut did = Did::default();
    for seed in from..from + runs {
        history(seed, &mut did);
    }
    report(&format!(
        "OB19 {runs} random histories: {} messages, {} asked to be withdrawn; changes {:?}; deliveries that failed {:?}",
        did.messages, did.cancelled, did.changes, did.why
    ));
}

/// What the kept events of `who` say of my message `app`: of its place in
/// the queue, and that it was taken back.
fn told_of(net: &mut SimNet, who: &str, app: &str) -> Vec<String> {
    inim_node::sim::kept_events(net.n(who))
        .into_iter()
        .filter(|(kind, _, about)| {
            ["MessageQueued", "MessageWithdrawn"].contains(&kind.as_str()) && about[0] == app
        })
        .map(|(kind, _, about)| match about.get(1) {
            Some(gone) => format!("{kind} {gone}"),
            None => kind,
        })
        .collect()
}

/// OB28 (P5.5): every text of mine is told of when it is stored, in the
/// transaction that stores it.
#[test]
fn ob28_told_that_it_waits() {
    let (mut net, g) = group_of(&["alice", "bob"], &["alice"], 52_280);
    let quick = say_now(&mut net, "alice", &g, "quick");
    let me = ProfileFields {
        name: Some("Alice".into()),
        ..ProfileFields::default()
    };
    net.call("alice", |n, now| n.set_profile(&me, now))
        .expect("profile");
    net.run_for(5_000).expect("run");
    crash(&mut net, &["bob"]);
    let left = say_now(&mut net, "alice", &g, "left");
    rename(&mut net, "alice", &g, "a change");
    let behind = say_now(&mut net, "alice", &g, "behind it");
    for id in [&quick, &left, &behind] {
        assert_eq!(told_of(&mut net, "alice", id), ["MessageQueued"]);
        let one = net.events("alice");
        assert!(
            one.is_empty()
                || one.iter().any(
                    |e| matches!(e, NodeEvent::MessageQueued { app_event_id, .. } if app_event_id == id)
                ) ,
            "{one:?}"
        );
    }
    // INIM's own payloads are none of the user's business
    let own = rows(&mut net, "alice", &g)
        .iter()
        .filter(|r| r.direction == Direction::Out && r.kind != 9)
        .map(|r| r.app_event_id.clone())
        .collect::<Vec<_>>();
    assert!(!own.is_empty(), "this tests nothing");
    for id in &own {
        assert!(told_of(&mut net, "alice", id).is_empty());
    }
    // the node dies right after it is stored, and before
    net.n("alice").arm_crash(CrashPoint::MessageAfterStored);
    let t = net.now / 1000;
    let r = net.call("alice", |n, now| n.send_text(&g, "dies", t, now));
    assert!(r.is_err());
    up(&mut net, "alice");
    let dies = rows(&mut net, "alice", &g)
        .iter()
        .rev()
        .find(|r| r.kind == 9)
        .expect("row")
        .app_event_id
        .clone();
    assert_eq!(told_of(&mut net, "alice", &dies), ["MessageQueued"]);
    // a text that is refused at once is not there, nor any word of it
    let n = inim_node::sim::kept_events(net.n("alice")).len();
    let before = rows(&mut net, "alice", &g).len();
    net.events("alice");
    let long = "x".repeat(200_000);
    let t = net.now / 1000;
    for text in ["", long.as_str()] {
        let _ = net.call("alice", |n, now| n.send_text(&g, text, t, now));
    }
    let r = net.call("alice", |n, now| n.send_text(&[7; 16], "nowhere", t, now));
    assert!(r.is_err());
    let rows_now = rows(&mut net, "alice", &g).len();
    let new = inim_node::sim::kept_events(net.n("alice")).split_off(n);
    assert_eq!(new.len(), rows_now - before, "{new:?}");
    assert_eq!(net.events("alice").len(), rows_now - before);
    // refused when it is there already: to somebody whose access I took away
    let mut two = SimNet::new(&["alice", "bob"], 52_281).expect("net");
    let h = found(&mut two, "alice", &["bob"], &[]);
    let bob = two.npub("bob");
    two.call("alice", |n, now| n.set_access(bob, false, now))
        .expect("access");
    let n = inim_node::sim::kept_events(two.n("alice")).len();
    two.events("alice");
    let t = two.now / 1000;
    let r = two.call("alice", |n, now| n.send_text(&h, "no", t, now));
    assert!(matches!(r, Err(NodeError::AccessRevoked)), "{r:?}");
    assert!(rows(&mut two, "alice", &h).iter().all(|r| r.kind != 9));
    assert_eq!(inim_node::sim::kept_events(two.n("alice")).len(), n);
    assert!(two.events("alice").is_empty());
    start(&mut net, &["bob"]);
    assert!(net.settle(2 * HOUR).expect("settle"));
    assert_eq!(net.check_events(), Vec::<String>::new());
    g0(&net, "ob28");
    report(
        "OB28 a text that goes at once, one to a contact that is away, one behind a change, one with a crash right after: each told once, with the row; of INIM's own payloads, and of a text refused at once, nothing",
    );
}

/// OB29 (P5.5): what was taken back is told once, as the call said it.
#[test]
fn ob29_told_that_it_is_taken_back() {
    let (mut net, g) = group_of(&["alice", "bob"], &["alice"], 52_290);
    let cancel = |net: &mut SimNet, id: &str| {
        let (id, g) = (id.to_owned(), g.clone());
        net.call("alice", move |n, now| n.cancel_message(&g, &id, now))
    };
    let there = say_now(&mut net, "alice", &g, "there");
    net.run_for(5_000).expect("run");
    crash(&mut net, &["bob"]);
    let left = say_now(&mut net, "alice", &g, "left");
    let left_too = say_now(&mut net, "alice", &g, "left too");
    net.run_for(10 * MIN).expect("run");
    rename(&mut net, "alice", &g, "a change");
    let behind = say_now(&mut net, "alice", &g, "behind it");
    let behind_too = say_now(&mut net, "alice", &g, "behind it too");
    // everybody has it: there is nothing to take back
    assert!(!cancel(&mut net, &there).expect("cancel").gone);
    assert_eq!(told_of(&mut net, "alice", &there), ["MessageQueued"]);
    for (id, gone) in [(&left, false), (&behind, true)] {
        assert_eq!(cancel(&mut net, id).expect("cancel").gone, gone);
        let want = [
            "MessageQueued".to_owned(),
            format!("MessageWithdrawn {gone}"),
        ];
        assert_eq!(told_of(&mut net, "alice", id), want);
        // and again: nothing new
        assert_eq!(cancel(&mut net, id).is_err(), gone);
        assert_eq!(told_of(&mut net, "alice", id), want);
    }
    assert!(net.events("alice").iter().any(
        |e| matches!(e, NodeEvent::MessageWithdrawn { app_event_id, gone: true, .. } if *app_event_id == behind)
    ));
    // the node dies in the middle: when it starts, that is finished, and told
    for (id, waits) in [(left_too, false), (behind_too, true)] {
        net.n("alice").arm_crash(CrashPoint::MessageBeforeWithdrawn);
        assert!(cancel(&mut net, &id).is_err());
        up(&mut net, "alice");
        let want = [
            "MessageQueued".to_owned(),
            format!("MessageWithdrawn {waits}"),
        ];
        assert_eq!(told_of(&mut net, "alice", &id), want);
        let kept = (rows(&mut net, "alice", &g).iter()).any(|r| r.app_event_id == id);
        assert_eq!(kept, !waits);
        // asked again: nothing new, also after another start
        assert_eq!(cancel(&mut net, &id).is_err(), waits);
        crash(&mut net, &["alice"]);
        up(&mut net, "alice");
        assert_eq!(told_of(&mut net, "alice", &id), want);
    }
    let open: i64 = (net.n("alice").db().storage().conn())
        .query_row("SELECT count(*) FROM withdrawing", [], |r| r.get(0))
        .expect("count");
    assert_eq!(open, 0, "nothing is left to finish");
    // what was on its way when it was taken back is lost with the rest
    net.run_for(1_000).expect("run");
    start(&mut net, &["bob"]);
    assert!(net.settle(2 * HOUR).expect("settle"));
    assert_eq!(read(&mut net, "bob", &g), ["there"]);
    assert_eq!(net.check_events(), Vec::<String>::new());
    g0(&net, "ob29");
    report(
        "OB29 taken back: told once with `gone` as the call says; of a text everybody has, nothing; the node dies in the middle: finished by its start, told once",
    );
}

/// OB30 (P5.5): what is taken back after it had failed stays taken back: the
/// user cannot send it again, and it does not go by itself when the branch it
/// was lost with is selected again.
#[test]
fn ob30_taken_back_after_it_failed() {
    let (mut net, g) = group_of(&["alice", "bob", "carol"], &["alice"], 52_300);
    let (bob, carol) = (net.npub("bob"), net.npub("carol"));
    let cancel = |net: &mut SimNet, id: &str| {
        let (id, g) = (id.to_owned(), g.clone());
        net.call("alice", move |n, now| n.cancel_message(&g, &id, now))
            .expect("cancel")
    };
    let again = |net: &mut SimNet, id: &str| {
        let (id, g) = (id.to_owned(), g.clone());
        net.call("alice", move |n, now| n.send_again(&g, &id, now))
    };
    let failed = |r: &str| (DeliveryState::Failed, Some(r.to_owned()));
    crash(&mut net, &["bob"]);
    let old = say_now(&mut net, "alice", &g, "too old");
    let other = say_now(&mut net, "alice", &g, "too old as well");
    let lost = say_now(&mut net, "alice", &g, "lost with its branch");
    net.run_for(SYNC_WINDOW_MS + DAY).expect("fifteen days");
    let now_s = net.now / 1000;
    let n = (net.n("alice").db().storage().conn())
        .execute(
            "UPDATE delivery SET reason = 'superseded' WHERE app_event_id = ?1 AND npub = ?2",
            (&lost, &bob[..]),
        )
        .expect("update");
    assert_eq!(n, 1);
    for (id, why) in [
        (&old, "expired"),
        (&other, "expired"),
        (&lost, "superseded"),
    ] {
        assert_eq!(fates(&mut net, "alice", &g, id)["bob"], failed(why));
    }
    for id in [&old, &lost] {
        let w = cancel(&mut net, id);
        assert_eq!(
            (w.gone, w.has.as_slice(), w.maybe.as_slice()),
            (false, &[carol][..], &[bob][..])
        );
        assert_eq!(
            told_of(&mut net, "alice", id).last().map(String::as_str),
            Some("MessageWithdrawn false")
        );
    }
    for _ in 0..2 {
        for id in [&old, &lost] {
            let f = fates(&mut net, "alice", &g, id);
            assert_eq!(f["bob"], failed("cancelled"));
            assert_eq!(f["carol"], (DeliveryState::Delivered, None));
            assert!(matches!(
                again(&mut net, id),
                Err(NodeError::Refused("message_withdrawn"))
            ));
        }
        restart(&mut net, "alice");
    }
    // the branch it was lost with is selected again
    let wire = net.n("alice").db().own_wires(&g, &lost).expect("wires")[0];
    let own = net.n("alice").db().own_event(&wire).expect("own_event");
    let own = own.expect("an own event");
    assert!(
        !(net.n("alice").db())
            .superseded_again(&own, now_s)
            .expect("again")
    );
    // one that failed and was not taken back can be sent again
    again(&mut net, &other).expect("send again");
    start(&mut net, &["bob"]);
    assert!(net.settle(2 * HOUR).expect("settle"));
    assert_eq!(read(&mut net, "bob", &g), ["too old as well"]);
    assert_eq!(net.check_events(), Vec::<String>::new());
    g0(&net, "ob30");
    report(
        "OB30 taken back after it had failed, too old or lost with its branch: `cancelled`, told once, `message_withdrawn` when it is to be sent again, and Bob never gets it; one that only failed is sent again and arrives",
    );
}

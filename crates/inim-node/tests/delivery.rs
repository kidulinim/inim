//! Phase 5 patch 1, "delivered means stored" (rows DL of
//! docs/plans/p5-test-matrix.md).
#![cfg(feature = "sim")]
mod support;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::ingest::IngestOutcome;
use inim_mls::cgka_traits::types::GroupId;
use inim_mls::host::Received;
use inim_node::db::{Direction, Fate, MessageState};
use inim_node::sim::{Faults, Partition, Rng, Sent, SimNet};
use inim_node::{
    CrashPoint, DeliveryState, MAX_ENCRYPTIONS, NodeError, NodeEvent, ORDER_WINDOW, OUT_OF_ORDER,
    PAST_EPOCHS, SYNC_WINDOW_MS,
};
use inim_wire::{AckBody, AckEntry, AckLevel, Frame, FrameType};
use support::*;

const DAY_MS: u64 = 86_400_000;

/// Seeds of a random row: `DELIVERY_X` multiplies them.
fn seeds(n: u64) -> u64 {
    n * std::env::var("DELIVERY_X")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

fn pair(seed: u64) -> (SimNet, Vec<u8>) {
    let mut net = SimNet::new(&["alice", "bob"], seed).expect("net");
    let g = found(&mut net, "alice", &["bob"], &["alice", "bob"]);
    (net, g)
}

/// `who`'s core starts again (all it kept in memory is gone).
fn restart(net: &mut SimNet, who: &str) {
    let i = net.idx(who);
    net.restart(i).expect("restart");
}

/// Where Alice's message is: recipient → state and reason.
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

fn state_at(net: &mut SimNet, who: &str, g: &[u8], app: &str, at: &str) -> DeliveryState {
    fates(net, who, g, app)
        .get(at)
        .unwrap_or_else(|| panic!("no delivery to {at}"))
        .0
}

fn failed(reason: &str) -> (DeliveryState, Option<String>) {
    (DeliveryState::Failed, Some(reason.to_owned()))
}

/// The chat texts of `name`, without authors.
fn read(net: &mut SimNet, name: &str, g: &[u8]) -> Vec<String> {
    texts(net, name, g).into_iter().map(|(_, t)| t).collect()
}

/// `who` writes `n` texts, `gap` ms apart; their app event ids.
fn write(net: &mut SimNet, who: &str, g: &[u8], n: usize, tag: &str, gap: u64) -> Vec<String> {
    (0..n)
        .map(|k| {
            let id = say_now(net, who, g, &format!("{tag}{k}"));
            net.run_for(gap).expect("run");
            id
        })
        .collect()
}

/// Runs until `name` has read `n` texts; how long it took.
fn until_read(net: &mut SimNet, name: &str, g: &[u8], n: usize, max_ms: u64) -> u64 {
    let t = net.now;
    while net.now < t + max_ms {
        if read(net, name, g).len() >= n {
            return net.now - t;
        }
        net.run_for(5_000).expect("run");
    }
    panic!(
        "{name} read {} of {n} within {max_ms} ms",
        read(net, name, g).len()
    );
}

// Where a row says what an author does alone, `without_sync` keeps the other
// members from helping (Phase 5 patch P5.4; with them: rows SY).

/// Drops what `f` picks while the returned flag is set.
fn drop_while(net: &mut SimNet, f: impl Fn(&Sent) -> bool + 'static) -> Rc<Cell<bool>> {
    let on = Rc::new(Cell::new(true));
    let flag = on.clone();
    net.drop_filter = Some(Box::new(move |s| flag.get() && f(s)));
    on
}

/// `who`'s messages `ids` were encrypted in this order, each once.
fn assert_made_in_order(net: &mut SimNet, who: &str, g: &[u8], ids: &[String]) {
    let mut last = 0;
    for (k, id) in ids.iter().enumerate() {
        let db = net.n(who).db();
        let wires = db.own_wires(g, id).expect("wires");
        assert_eq!(wires.len(), 1, "#{k} once");
        let no = db.own_event(&wires[0]).expect("event").expect("noted").no;
        assert!(no > last, "#{k} has place {no}, the one before it {last}");
        last = no;
    }
}

/// Whether two sets of texts are the same, and a short word on what lacks.
fn assert_same(got: &[String], want: &[String], what: &str) {
    let (g, w): (BTreeSet<_>, BTreeSet<_>) = (got.iter().collect(), want.iter().collect());
    let lacks: Vec<_> = w.difference(&g).take(5).collect();
    assert!(
        lacks.is_empty() && got.len() == want.len(),
        "{what}: {} of {}, lacks {lacks:?}",
        got.len(),
        want.len()
    );
}

fn names(tag: &str, n: usize) -> Vec<String> {
    (0..n).map(|k| format!("{tag}{k}")).collect()
}

/// Every message of `who` that is said to be delivered is stored at that
/// recipient, and every other one says why not (`open`: or is still on its
/// way). Returns (delivered, failed, open).
fn truth(
    net: &mut SimNet,
    who: &str,
    g: &[u8],
    what: &str,
) -> (usize, BTreeMap<String, usize>, usize) {
    let mine: Vec<String> = rows(net, who, g)
        .into_iter()
        .filter(|r| r.direction == Direction::Out && r.kind == 9)
        .map(|r| r.app_event_id)
        .collect();
    let (mut delivered, mut failed, mut open) = (0, BTreeMap::new(), 0);
    for app in &mine {
        for (at, (state, reason)) in fates(net, who, g, app) {
            let has = rows(net, &at, g).iter().any(|r| r.app_event_id == *app);
            match state {
                DeliveryState::Delivered => {
                    assert!(
                        has,
                        "{what}: {who}'s {app} is said to be delivered at {at}, which has no row"
                    );
                    delivered += 1;
                }
                DeliveryState::Failed => {
                    *failed.entry(reason.expect("a reason")).or_default() += 1;
                }
                _ => open += 1,
            }
        }
    }
    (delivered, failed, open)
}

/// DL1: the engine reads what the constants say: a message as long as at
/// most `OUT_OF_ORDER` − 1 later ones of its sender were read before it, and
/// as long as the reader is at most `PAST_EPOCHS` epochs further.
#[test]
fn dl1_what_the_engine_still_reads() {
    let (mut net, g) = pair(50_001);
    let gid = GroupId::new(g.clone());
    let now = net.now;
    let mut made = Vec::new();
    for k in 0..=OUT_OF_ORDER {
        let (f, _) = net
            .n("alice")
            .host_mut()
            .stage_app(&gid, now / 1000 + k, &format!("m{k}"), now)
            .expect("stage");
        made.push(f.expect("frozen").request().message.clone());
    }
    let take = |net: &mut SimNet, k: usize| {
        let r = net
            .n("bob")
            .host_mut()
            .receive(made[k].clone())
            .expect("receive");
        match r {
            Received::Ingested(IngestOutcome::Processed) => true,
            Received::Ingested(_) => false,
            other => panic!("{other:?}"),
        }
    };
    let last = usize::try_from(OUT_OF_ORDER).expect("usize");
    assert!(take(&mut net, last), "the newest first");
    assert!(!take(&mut net, 0), "{OUT_OF_ORDER} behind: gone");
    assert!(take(&mut net, 1), "{} behind: read", OUT_OF_ORDER - 1);
    const { assert!(ORDER_WINDOW < OUT_OF_ORDER) };

    // epochs
    for (seed, further, reads) in [
        (50_002, PAST_EPOCHS, true),
        (50_003, PAST_EPOCHS + 1, false),
    ] {
        let (mut net, g) = pair(seed);
        let gid = GroupId::new(g.clone());
        let now = net.now;
        let (f, _) = net
            .n("alice")
            .host_mut()
            .stage_app(&gid, now / 1000, "old", now)
            .expect("stage");
        let old = f.expect("frozen").request().message.clone();
        for k in 0..further {
            net.call("bob", |n, now| n.rename(&g, &format!("r{k}"), now))
                .expect("rename");
            assert!(net.settle(600_000).expect("settle"));
        }
        let r = net.n("bob").host_mut().receive(old).expect("receive");
        let read = matches!(r, Received::Ingested(IngestOutcome::Processed));
        assert_eq!(read, reads, "{further} epochs further: {r:?}");
    }
    report(&format!(
        "DL1 the engine reads a message {} of its sender's later ones and {PAST_EPOCHS} epochs behind, not {OUT_OF_ORDER} and {}; window {ORDER_WINDOW}",
        OUT_OF_ORDER - 1,
        PAST_EPOCHS + 1
    ));
}

/// DL2: everything written to a contact that was away arrives, whatever the
/// network, and is said to be delivered once it has. (On `main` 100 of 300
/// arrived, and all 300 were said to be delivered.)
#[test]
fn dl2_long_queue_to_an_absent_contact() {
    let n = 180;
    for (seed, loss, base, jitter) in [
        (50_010, 0.0, 100, 0),
        (50_011, 0.1, 400, 1_500),
        (50_012, 0.3, 1_500, 1_000),
    ] {
        let (mut net, g) = pair(seed);
        let b = net.idx("bob");
        net.crash(b);
        let ids = write(&mut net, "alice", &g, n, "m", 1_000);
        assert_eq!(
            state_at(&mut net, "alice", &g, &ids[0], "bob"),
            DeliveryState::Sent
        );
        assert_eq!(
            state_at(&mut net, "alice", &g, &ids[n - 1], "bob"),
            DeliveryState::Queued,
            "waits, unsent, for the older ones"
        );
        let bob = net.npub("bob");
        assert_eq!(
            net.n("alice").waiting_for_test(&bob),
            n - 1 - ORDER_WINDOW as usize
        );
        net.faults = Faults {
            loss,
            dup: loss / 2.0,
            base_delay_ms: base,
            jitter_ms: jitter,
        };
        net.start(b).expect("start");
        let took = until_read(&mut net, "bob", &g, n, 7_200_000);
        assert_same(&read(&mut net, "bob", &g), &names("m", n), "bob");
        assert_made_in_order(&mut net, "alice", &g, &ids);
        net.faults = Faults::default();
        assert!(net.settle(3_600_000).expect("settle"));
        let t = truth(&mut net, "alice", &g, "dl2");
        assert_eq!(t, (n, BTreeMap::new(), 0));
        report(&format!(
            "DL2 {n} messages to an absent contact, loss {loss}, one way {base}+{jitter} ms: all read {} s after its return, {} retries",
            took / 1000,
            net.n("alice").stat("retry")
        ));
        g0(&net, "dl2");
    }
}

/// DL3: the same with the sender restarted twice and the contact four times
/// on the way.
#[test]
fn dl3_restarts_on_the_way() {
    let n = 150;
    let (mut net, g) = pair(50_020);
    let (a, b) = (net.idx("alice"), net.idx("bob"));
    net.crash(b);
    write(&mut net, "alice", &g, n / 2, "m", 500);
    restart(&mut net, "alice");
    for k in n / 2..n {
        say_now(&mut net, "alice", &g, &format!("m{k}"));
        net.run_for(500).expect("run");
    }
    net.faults = Faults {
        loss: 0.1,
        dup: 0.05,
        base_delay_ms: 300,
        jitter_ms: 700,
    };
    net.start(b).expect("start");
    for k in 0..4 {
        net.run_for(7_000 + 3_000 * k).expect("run");
        net.crash(b);
        net.run_for(20_000).expect("run");
        net.start(b).expect("start");
        if k == 1 {
            net.crash(a);
            net.run_for(5_000).expect("run");
            net.start(a).expect("start");
        }
    }
    until_read(&mut net, "bob", &g, n, 7_200_000);
    assert_same(&read(&mut net, "bob", &g), &names("m", n), "bob");
    net.faults = Faults::default();
    assert!(net.settle(3_600_000).expect("settle"));
    assert_eq!(truth(&mut net, "alice", &g, "dl3"), (n, BTreeMap::new(), 0));
    g0(&net, "dl3");
}

/// DL4: a member away while an admin changes the group `renames` times gets
/// what a third member wrote before (on `main` it lost it from six changes
/// on, without a word). A message it can no longer open is encrypted again;
/// who has it already does not see it twice.
#[test]
fn dl4_older_than_the_epochs_kept() {
    for (seed, renames, again) in [(50_030, 5, false), (50_031, 8, true)] {
        let mut net = SimNet::new(&["alice", "bob", "carol"], seed).expect("net");
        net.without_sync();
        let g = found(&mut net, "alice", &["bob", "carol"], &["alice", "bob"]);
        let (a, c) = (net.idx("alice"), net.idx("carol"));
        let hold = drop_while(&mut net, move |s| s.from == a && s.to == Some(c));
        let ids = write(&mut net, "alice", &g, 6, "early ", 1_000);
        for k in 0..renames {
            net.call("bob", |n, now| n.rename(&g, &format!("r{k}"), now))
                .expect("rename");
            net.run_for(60_000).expect("run");
        }
        assert_eq!(read(&mut net, "carol", &g).len(), 0);
        assert_eq!(epoch(&mut net, "carol", &g), epoch(&mut net, "bob", &g));
        hold.set(false);
        let back = net.now;
        let late = write(&mut net, "alice", &g, 2, "late ", 1_000);
        until_read(&mut net, "carol", &g, 8, 3_600_000);
        let took = net.now - back;
        assert!(took <= 15_000, "{took} ms: not the minute of doubt");
        assert!(net.settle(3_600_000).expect("settle"));
        for id in ids.iter().chain(&late) {
            for (at, f) in fates(&mut net, "alice", &g, id) {
                assert_eq!(f, (DeliveryState::Delivered, None), "at {at}");
            }
        }
        let copies = net.n("alice").stat("encrypted_again");
        assert_eq!(copies > 0, again, "encrypted again {copies} times");
        for who in ["bob", "carol"] {
            let mut want = names("early ", 6);
            want.extend(names("late ", 2));
            assert_same(&read(&mut net, who, &g), &want, who);
            let seen = net
                .events(who)
                .into_iter()
                .filter(|e| matches!(e, NodeEvent::Message { kind: 9, .. }))
                .count();
            assert_eq!(seen, 8, "{who} is told of each once");
        }
        let told = net
            .events("alice")
            .into_iter()
            .filter(|e| {
                matches!(
                    e,
                    NodeEvent::Delivery {
                        state: DeliveryState::Delivered,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(told, 16, "each of 8 at each of 2, once");
        report(&format!(
            "DL4 {renames} changes of the group by a third member while away: 8 of 8 read {} s after, {copies} encrypted again",
            took / 1000
        ));
        g0(&net, "dl4");
    }
}

/// DL4, the other way round: the author lags behind. It does not encrypt
/// again before it caught up (that would be in vain), then once.
#[test]
fn dl4_the_author_lags_behind() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 50_032).expect("net");
    net.without_sync();
    let g = found(&mut net, "alice", &["bob", "carol"], &["alice", "bob"]);
    let (a, b) = (net.idx("alice"), net.idx("bob"));
    let hold = drop_while(&mut net, move |s| s.from == b && s.to == Some(a));
    for k in 0..PAST_EPOCHS + 3 {
        net.call("bob", |n, now| n.rename(&g, &format!("r{k}"), now))
            .expect("rename");
        net.run_for(20_000).expect("run");
    }
    let ids = write(&mut net, "alice", &g, 3, "from an old epoch ", 1_000);
    net.run_for(1_800_000).expect("half an hour");
    assert_eq!(read(&mut net, "carol", &g).len(), 0);
    assert_eq!(
        net.n("alice").stat("encrypted_again"),
        0,
        "not while she is behind"
    );
    hold.set(false);
    let there = epoch(&mut net, "bob", &g);
    while epoch(&mut net, "alice", &g) != there {
        net.run_for(1_000).expect("run");
    }
    let took = until_read(&mut net, "carol", &g, 3, 3_600_000);
    assert!(
        took <= 60_000,
        "{took} ms after she caught up: they are asked about anew at once"
    );
    assert!(net.settle(3_600_000).expect("settle"));
    for id in &ids {
        for (at, f) in fates(&mut net, "alice", &g, id) {
            assert_eq!(f, (DeliveryState::Delivered, None), "at {at}");
        }
    }
    assert_eq!(net.n("alice").stat("encrypted_again"), 3, "once each");
    for who in ["bob", "carol"] {
        assert_same(
            &read(&mut net, who, &g),
            &names("from an old epoch ", 3),
            who,
        );
    }
    g0(&net, "dl4b");
}

/// DL5: behind a change of the group that waits for an absent contact, more
/// messages are taken than the engine keeps queued (256), none refused, and
/// all arrive in order.
#[test]
fn dl5_behind_a_pending_change() {
    let n = 262;
    let (mut net, g) = pair(50_040);
    let b = net.idx("bob");
    net.crash(b);
    net.call("alice", |n, now| n.rename(&g, "while away", now))
        .expect("rename");
    let ids = write(&mut net, "alice", &g, n, "m", 200);
    assert!(
        net.n("alice").stat("message_waits") > 0,
        "past the engine's queue"
    );
    assert!(
        net.n("alice")
            .deliveries(&g, &ids[n - 1])
            .expect("d")
            .is_empty(),
        "not encrypted yet"
    );
    // and across a restart
    restart(&mut net, "alice");
    net.start(b).expect("start");
    // she goes on writing while the queue empties
    let t = net.now;
    let all = n + 60;
    let mut ids = ids;
    for k in n..all {
        ids.push(say_now(&mut net, "alice", &g, &format!("m{k}")));
        net.run_for(500).expect("run");
    }
    until_read(&mut net, "bob", &g, all, 3_600_000);
    let took = net.now - t;
    assert_same(&read(&mut net, "bob", &g), &names("m", all), "bob");
    assert_made_in_order(&mut net, "alice", &g, &ids);
    assert!(net.settle(3_600_000).expect("settle"));
    assert_eq!(
        truth(&mut net, "alice", &g, "dl5"),
        (all, BTreeMap::new(), 0)
    );
    report(&format!(
        "DL5 {n} messages behind a pending change, 60 more while they leave: all read {} s after the contact's return",
        took / 1000
    ));
    g0(&net, "dl5");
}

/// DL6: the states of a message in a group, as the application sees them:
/// sent, held by a member that lacks a change of the group, delivered as
/// soon as that change reached it (not only when it is asked again).
#[test]
fn dl6_held_until_the_change_arrives() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 50_050).expect("net");
    net.without_sync();
    let g = found(&mut net, "alice", &["bob", "carol"], &["alice", "bob"]);
    let (b, c) = (net.idx("bob"), net.idx("carol"));
    let hold = drop_while(&mut net, move |s| s.from == b && s.to == Some(c));
    net.call("bob", |n, now| n.rename(&g, "next", now))
        .expect("rename");
    net.run_for(30_000).expect("run");
    assert_eq!(epoch(&mut net, "alice", &g), epoch(&mut net, "bob", &g));
    net.events("alice");
    let id = say_now(&mut net, "alice", &g, "in the new epoch");
    assert_eq!(
        state_at(&mut net, "alice", &g, &id, "carol"),
        DeliveryState::Sent
    );
    net.run_for(10_000).expect("run");
    assert_eq!(
        state_at(&mut net, "alice", &g, &id, "bob"),
        DeliveryState::Delivered
    );
    assert_eq!(
        state_at(&mut net, "alice", &g, &id, "carol"),
        DeliveryState::Received
    );
    let since = net.log.len();
    net.run_for(3_600_000).expect("an hour");
    // asked about now and then, one datagram each time
    let (asked, distinct) = {
        let f: Vec<_> = frames(&net, "alice", "carol", since)
            .into_iter()
            .filter(|(_, f)| f.t == FrameType::Event)
            .collect();
        let ids: BTreeSet<_> = f.iter().map(|(_, f)| f.id).collect();
        (f.len(), ids.len())
    };
    assert_eq!(distinct, 1);
    assert!((3..=20).contains(&asked), "asked {asked} times in an hour");
    assert_eq!(
        state_at(&mut net, "alice", &g, &id, "carol"),
        DeliveryState::Received
    );
    hold.set(false);
    // Bob's change reaches her with his next retry (at most 12 min away)
    let t = net.now;
    let mut read_at = None;
    let mut told_at = None;
    while told_at.is_none() && net.now < t + 1_500_000 {
        net.run_for(500).expect("run");
        if read_at.is_none() && read(&mut net, "carol", &g).len() == 1 {
            read_at = Some(net.now);
        }
        if state_at(&mut net, "alice", &g, &id, "carol") == DeliveryState::Delivered {
            told_at = Some(net.now);
        }
    }
    let gap = told_at.expect("told") - read_at.expect("read");
    assert!(gap <= 5_000, "told {gap} ms after it was read");
    let carol = net.npub("carol");
    let seen: Vec<DeliveryState> = net
        .events("alice")
        .into_iter()
        .filter_map(|e| match e {
            NodeEvent::Delivery {
                app_event_id,
                npub,
                state,
                ..
            } if app_event_id == id && npub == carol => Some(state),
            _ => None,
        })
        .collect();
    assert_eq!(seen, [DeliveryState::Received, DeliveryState::Delivered]);
    assert!(net.settle(600_000).expect("settle"));
    report(&format!(
        "DL6 a message held for a missing change: asked about {asked} times in an hour, delivered {gap} ms after the member read it"
    ));
    g0(&net, "dl6");
}

/// An `ACK` as if from `from` at `to`.
fn forge_ack(
    net: &mut SimNet,
    from: &str,
    to: &str,
    id: [u8; 16],
    level: AckLevel,
    epoch: Option<u64>,
) {
    let body = AckBody {
        entries: vec![AckEntry {
            id,
            level,
            frags: None,
        }],
        diag: epoch.map(|e| (e, [7u8; 8])),
    }
    .encode()
    .expect("ack");
    let bytes = Frame::new(FrameType::Ack, [0u8; 16], body)
        .encode()
        .expect("frame");
    let src = net.nodes[net.idx(from)].dest;
    let dst = net.idx(to);
    net.inject(src, dst, &bytes).expect("inject");
}

/// DL7: a member that answers "unreadable" to everything gets a message
/// `MAX_ENCRYPTIONS` times and no more; then it has failed, with a reason,
/// and `send_again` starts over. When the member does read it, it has it
/// once.
#[test]
fn dl7_never_readable() {
    let (mut net, g) = pair(50_060);
    let b = net.idx("bob");
    net.crash(b);
    let since = net.log.len();
    let id = say_now(&mut net, "alice", &g, "hard to read");
    let mut answered = BTreeSet::new();
    let refuse_all = move |net: &mut SimNet, answered: &mut BTreeSet<[u8; 16]>| {
        for _ in 0..40 {
            net.run_for(5_000).expect("run");
            let new: Vec<[u8; 16]> = frames(net, "alice", "bob", since)
                .into_iter()
                .filter(|(_, f)| f.t == FrameType::Event && !answered.contains(&f.id))
                .map(|(_, f)| f.id)
                .collect();
            for i in new {
                if answered.insert(i) {
                    forge_ack(net, "bob", "alice", i, AckLevel::Unreadable, None);
                }
            }
        }
    };
    refuse_all(&mut net, &mut answered);
    assert_eq!(answered.len(), MAX_ENCRYPTIONS as usize);
    assert_eq!(
        fates(&mut net, "alice", &g, &id)["bob"],
        failed("unreadable")
    );
    assert!(
        net.settle(600_000).expect("settle"),
        "nothing owed any more"
    );
    // delivered or failed, nothing to send again but this
    net.call("alice", |n, now| n.send_again(&g, &id, now))
        .expect("send again");
    refuse_all(&mut net, &mut answered);
    assert_eq!(answered.len(), 2 * MAX_ENCRYPTIONS as usize);
    assert_eq!(
        fates(&mut net, "alice", &g, &id)["bob"],
        failed("unreadable")
    );
    net.call("alice", |n, now| n.send_again(&g, &id, now))
        .expect("send again");
    net.start(b).expect("start");
    assert!(net.settle(3_600_000).expect("settle"));
    assert_eq!(read(&mut net, "bob", &g), ["hard to read"]);
    assert_eq!(
        fates(&mut net, "alice", &g, &id)["bob"],
        (DeliveryState::Delivered, None)
    );
    let e = net.call("alice", |n, now| n.send_again(&g, &id, now));
    assert!(
        matches!(e, Err(NodeError::Refused("nothing_failed"))),
        "{e:?}"
    );
    // a late "unreadable" about an old copy changes nothing
    let old = *answered.iter().next().expect("one");
    forge_ack(&mut net, "bob", "alice", old, AckLevel::Unreadable, None);
    assert_eq!(
        fates(&mut net, "alice", &g, &id)["bob"],
        (DeliveryState::Delivered, None)
    );
    g0(&net, "dl7");
}

/// `ahead`: the message is of an epoch that much later than the one its
/// author is in now.
fn held_where_nothing_is_missing(seed: u64, ahead: u64) {
    let (mut net, g) = pair(seed);
    say_now(&mut net, "bob", &g, "hello");
    say_now(&mut net, "alice", &g, "hello");
    assert!(net.settle(600_000).expect("settle"));
    let diag = acks(&frames(&net, "bob", "alice", 0))
        .into_iter()
        .filter_map(|(_, a)| a.diag)
        .next_back()
        .expect("a diagnostic");
    let b = net.idx("bob");
    net.crash(b);
    let since = net.log.len();
    let id = say_now(&mut net, "alice", &g, "held for no reason");
    net.run_for(1_000).expect("run");
    let first = frames(&net, "alice", "bob", since)[0].1.id;
    if ahead > 0 {
        let db = net.n("alice").db();
        let e = db.own_event_of_frame(&first).expect("db").expect("made");
        db.set_own_epoch_for_test(&e.wire_id, e.epoch + ahead)
            .expect("set");
    }
    let held = |net: &mut SimNet, epoch: u64, x: [u8; 8]| {
        let body = AckBody {
            entries: vec![AckEntry {
                id: first,
                level: AckLevel::Received,
                frags: None,
            }],
            diag: Some((epoch, x)),
        }
        .encode()
        .expect("ack");
        let bytes = Frame::new(FrameType::Ack, [0u8; 16], body)
            .encode()
            .expect("frame");
        let (src, dst) = (net.nodes[net.idx("bob")].dest, net.idx("alice"));
        net.inject(src, dst, &bytes).expect("inject");
    };
    // on another branch: it waits, however long
    for _ in 0..10 {
        held(&mut net, diag.0, [1; 8]);
        net.run_for(30_000).expect("run");
    }
    assert_eq!(
        state_at(&mut net, "alice", &g, &id, "bob"),
        DeliveryState::Received
    );
    assert_eq!(net.n("alice").stat("encrypted_again"), 0);
    // on hers
    held(&mut net, diag.0, diag.1);
    net.run_for(30_000).expect("run");
    held(&mut net, diag.0, diag.1);
    assert_eq!(
        net.n("alice").stat("encrypted_again"),
        0,
        "within the minute"
    );
    net.run_for(31_000).expect("run");
    held(&mut net, diag.0, diag.1);
    assert_eq!(net.n("alice").stat("encrypted_again"), 1);
    net.start(b).expect("start");
    assert!(net.settle(3_600_000).expect("settle"));
    assert_eq!(read(&mut net, "bob", &g), ["hello", "held for no reason"]);
    assert_eq!(
        state_at(&mut net, "alice", &g, &id, "bob"),
        DeliveryState::Delivered
    );
}

/// DL7: a contact that holds a message on the author's own epoch and branch,
/// where nothing is missing, is given a minute; then the message is
/// encrypted again. So also when the author went back an epoch since it
/// wrote (its branch lost): the group has no such epoch to wait for.
#[test]
fn dl7_held_where_nothing_is_missing() {
    held_where_nothing_is_missing(50_061, 0);
    held_where_nothing_is_missing(50_064, 1);
}

/// DL7: a Welcome that its invitee says it holds is not delivered: it goes
/// on being sent until the invitee joined.
#[test]
fn dl7_a_welcome_is_not_held() {
    let mut net = SimNet::new(&["alice", "bob"], 50_062).expect("net");
    let (a, b) = (net.idx("alice"), net.idx("bob"));
    let hold = drop_while(&mut net, move |s| {
        s.from == a
            && s.to == Some(b)
            && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::Event)
    });
    let bob = net.npub("bob");
    net.call("alice", |n, now| n.create_group("dl", &[bob], &[bob], now))
        .expect("create");
    net.run_for(10_000).expect("run");
    let welcome = frames(&net, "alice", "bob", 0)
        .into_iter()
        .find(|(_, f)| f.t == FrameType::Event)
        .expect("a Welcome")
        .1
        .id;
    let delivered = |net: &mut SimNet| {
        net.events("alice")
            .into_iter()
            .any(|e| matches!(e, NodeEvent::WelcomeDelivered { .. }))
    };
    forge_ack(&mut net, "bob", "alice", welcome, AckLevel::Received, None);
    assert!(!delivered(&mut net));
    hold.set(false);
    assert!(net.settle(3_600_000).expect("settle"));
    assert!(delivered(&mut net));
    assert!(
        net.events("bob")
            .into_iter()
            .any(|e| matches!(e, NodeEvent::Joined { .. })),
        "bob joined"
    );
}

/// DL7: a change of the group its only recipient holds unopened is outside
/// the device: it is accepted, and the author goes on. A fragment list is no
/// such word.
#[test]
fn dl7_a_change_held_is_accepted() {
    let (mut net, g) = pair(50_063);
    let b = net.idx("bob");
    net.crash(b);
    let before = epoch(&mut net, "alice", &g);
    let confirmed = net.n("alice").stat("confirmed");
    let since = net.log.len();
    net.call("alice", |n, now| n.rename(&g, "held", now))
        .expect("rename");
    net.run_for(1_000).expect("run");
    let commit = frames(&net, "alice", "bob", since)[0].1.id;
    let part = AckBody {
        entries: vec![AckEntry {
            id: commit,
            level: AckLevel::Received,
            frags: Some(vec![0]),
        }],
        diag: None,
    }
    .encode()
    .expect("ack");
    let part = Frame::new(FrameType::Ack, [0u8; 16], part)
        .encode()
        .expect("frame");
    let (src, dst) = (net.nodes[b].dest, net.idx("alice"));
    net.inject(src, dst, &part).expect("inject");
    net.run_for(1_000).expect("run");
    assert_eq!(
        net.n("alice").stat("confirmed"),
        confirmed,
        "a part is not all"
    );
    forge_ack(
        &mut net,
        "bob",
        "alice",
        commit,
        AckLevel::Received,
        Some(before),
    );
    net.run_for(1_000).expect("run");
    assert_eq!(net.n("alice").stat("confirmed"), confirmed + 1);
    net.call("alice", |n, now| n.rename(&g, "the next", now))
        .expect("not refused any more");
}

/// DL8: a hostile member (it claims an epoch far ahead and can read
/// nothing) holds up nobody else: every other member has every message at
/// once, a message goes out at most `MAX_ENCRYPTIONS` times, and after 14
/// days what it did not take has failed.
#[test]
fn dl8_hostile_member() {
    let mut net = SimNet::new(&["alice", "bob", "carol", "mallory"], 50_070).expect("net");
    let g = found(
        &mut net,
        "alice",
        &["bob", "carol", "mallory"],
        &["alice", "bob"],
    );
    let m = net.idx("mallory");
    net.crash(m);
    let mut answered = BTreeSet::new();
    let mut ids = Vec::new();
    let mut worst = 0;
    for k in 0..12 {
        let t = net.now;
        ids.push(say_now(&mut net, "alice", &g, &format!("m{k}")));
        let (mut bob, mut carol) = (None, None);
        for step in 0..20u64 {
            net.run_for(1_000).expect("run");
            let new: Vec<[u8; 16]> = frames(&net, "alice", "mallory", 0)
                .into_iter()
                .filter(|(_, f)| f.t == FrameType::Event && !answered.contains(&f.id))
                .map(|(_, f)| f.id)
                .collect();
            for i in new {
                if answered.insert(i) {
                    let level = if step % 2 == 0 {
                        AckLevel::Unreadable
                    } else {
                        AckLevel::Received
                    };
                    forge_ack(&mut net, "mallory", "alice", i, level, Some(1 << 40));
                }
            }
            for (who, at) in [("bob", &mut bob), ("carol", &mut carol)] {
                if at.is_none() && read(&mut net, who, &g).len() == k + 1 {
                    *at = Some(net.now - t);
                }
            }
        }
        worst = worst
            .max(bob.expect("bob read it"))
            .max(carol.expect("carol read it"));
    }
    assert!(worst <= 3_000, "a message took {worst} ms to the others");
    let mut copies = BTreeMap::new();
    for (_, f) in frames(&net, "alice", "bob", 0) {
        if f.t == FrameType::Event {
            copies.entry(f.id).or_insert(());
        }
    }
    assert!(
        copies.len() <= 12 * MAX_ENCRYPTIONS as usize + 4,
        "{} copies",
        copies.len()
    );
    for who in ["bob", "carol"] {
        assert_eq!(read(&mut net, who, &g), names("m", 12));
    }
    net.run_for(15 * DAY_MS).expect("15 days");
    for id in &ids {
        let f = fates(&mut net, "alice", &g, id);
        assert_eq!(f["bob"], (DeliveryState::Delivered, None));
        assert_eq!(f["carol"], (DeliveryState::Delivered, None));
        assert_eq!(f["mallory"].0, DeliveryState::Failed, "{f:?}");
    }
    assert!(net.settle(600_000).expect("settle"));
    report(&format!(
        "DL8 a member that reads nothing and claims epoch 2^40: the others have each of 12 messages within {worst} ms, {} copies in all",
        copies.len()
    ));
}

/// DL9: a message is not encrypted again for members it was not written
/// for: when the group has a new member, it has failed at whoever could not
/// read it, and the new member never gets it.
#[test]
fn dl9_new_members_do_not_get_older_messages() {
    let mut net = SimNet::new(&["alice", "bob", "carol", "dave"], 50_080).expect("net");
    net.without_sync();
    let g = found(&mut net, "alice", &["bob", "carol"], &["alice", "bob"]);
    let (a, c) = (net.idx("alice"), net.idx("carol"));
    let hold = drop_while(&mut net, move |s| s.from == a && s.to == Some(c));
    let old = say_now(&mut net, "alice", &g, "before dave");
    net.run_for(30_000).expect("run");
    let dave = net.npub("dave");
    net.call("bob", |n, now| n.invite(&g, &[dave], now))
        .expect("invite");
    net.run_for(60_000).expect("run");
    for k in 0..6 {
        net.call("bob", |n, now| n.rename(&g, &format!("r{k}"), now))
            .expect("rename");
        net.run_for(60_000).expect("run");
    }
    hold.set(false);
    let new = say_now(&mut net, "alice", &g, "with dave");
    net.run_for(1_800_000).expect("run");
    assert!(net.settle(3_600_000).expect("settle"));
    let f = fates(&mut net, "alice", &g, &old);
    assert_eq!(f["bob"], (DeliveryState::Delivered, None));
    assert_eq!(f["carol"], failed("new_members"));
    assert!(!f.contains_key("dave"));
    let f = fates(&mut net, "alice", &g, &new);
    assert_eq!(f.len(), 3);
    for (at, x) in &f {
        assert_eq!(*x, (DeliveryState::Delivered, None), "at {at}");
    }
    assert_eq!(read(&mut net, "dave", &g), ["with dave"]);
    g0(&net, "dl9");
}

/// DL10: the other ends of a message, each with its reason: the recipient
/// left, 14 days passed, I revoked the contact.
#[test]
fn dl10_reasons() {
    let mut net = SimNet::new(&["alice", "bob", "carol", "dave"], 50_090).expect("net");
    let g = found(
        &mut net,
        "alice",
        &["bob", "carol", "dave"],
        &["alice", "bob"],
    );
    for who in ["carol", "dave"] {
        let i = net.idx(who);
        net.crash(i);
    }
    let id = say_now(&mut net, "alice", &g, "to three");
    net.run_for(60_000).expect("run");
    let carol = net.npub("carol");
    net.call("bob", |n, now| n.remove(&g, &[carol], now))
        .expect("remove");
    net.run_for(300_000).expect("run");
    let f = fates(&mut net, "alice", &g, &id);
    assert_eq!(f["bob"], (DeliveryState::Delivered, None));
    assert_eq!(f["carol"], failed("left"));
    assert_eq!(f["dave"], (DeliveryState::Sent, None));
    net.run_for(SYNC_WINDOW_MS - 600_000)
        .expect("almost 14 days");
    assert_eq!(
        state_at(&mut net, "alice", &g, &id, "dave"),
        DeliveryState::Sent
    );
    net.run_for(DAY_MS).expect("a day more");
    assert_eq!(fates(&mut net, "alice", &g, &id)["dave"], failed("expired"));
    let mut told: Vec<(DeliveryState, Option<String>)> = net
        .events("alice")
        .into_iter()
        .filter_map(|e| match e {
            NodeEvent::Delivery {
                app_event_id,
                state,
                reason,
                ..
            } if app_event_id == id => Some((state, reason)),
            _ => None,
        })
        .collect();
    told.sort();
    assert_eq!(
        told,
        [
            (DeliveryState::Delivered, None),
            failed("expired"),
            failed("left"),
        ]
    );
    // Dave had it all the time, and his word of it comes late
    let frame = frames(&net, "alice", "dave", 0)
        .into_iter()
        .rfind(|(_, f)| f.t == FrameType::Event)
        .expect("sent")
        .1
        .id;
    forge_ack(&mut net, "dave", "alice", frame, AckLevel::Delivered, None);
    assert_eq!(
        fates(&mut net, "alice", &g, &id)["dave"],
        (DeliveryState::Delivered, None),
        "a late word"
    );
    // one of a stranger to the message is none
    forge_ack(
        &mut net,
        "carol",
        "alice",
        [9; 16],
        AckLevel::Delivered,
        None,
    );
    assert_eq!(fates(&mut net, "alice", &g, &id)["carol"], failed("left"));

    // to be encrypted again, behind a change that never leaves: it does not
    // wait for ever either
    let (mut net, g) = pair(50_092);
    let b = net.idx("bob");
    net.crash(b);
    let since = net.log.len();
    let id = say_now(&mut net, "alice", &g, "unreadable");
    net.run_for(1_000).expect("run");
    let frame = frames(&net, "alice", "bob", since)[0].1.id;
    net.call("alice", |n, now| n.rename(&g, "pending", now))
        .expect("rename");
    forge_ack(&mut net, "bob", "alice", frame, AckLevel::Unreadable, None);
    assert_eq!(
        state_at(&mut net, "alice", &g, &id, "bob"),
        DeliveryState::Queued
    );
    for (days, end) in [(13, (DeliveryState::Queued, None)), (2, failed("expired"))] {
        net.run_for(days * DAY_MS).expect("days");
        assert_eq!(
            fates(&mut net, "alice", &g, &id)["bob"],
            end,
            "{days} days later"
        );
    }

    let (mut net, g) = pair(50_091);
    let b = net.idx("bob");
    net.crash(b);
    let id = say_now(&mut net, "alice", &g, "to a contact I revoke");
    net.run_for(10_000).expect("run");
    net.revoke("alice", "bob");
    net.run_for(1_200_000).expect("run");
    assert_eq!(
        fates(&mut net, "alice", &g, &id)["bob"],
        failed("access_revoked")
    );
}

/// DL11: messages the engine queued and then refuses (their author was
/// removed meanwhile) have failed too: on `main` they vanished without a
/// word.
#[test]
fn dl11_refused_after_it_was_queued() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 50_100).expect("net");
    let g = found(&mut net, "alice", &["bob", "carol"], &["alice", "bob"]);
    let a = net.idx("alice");
    let hold = drop_while(&mut net, move |s| s.from == a);
    net.call("alice", |n, now| n.rename(&g, "never sent", now))
        .expect("rename");
    let ids = write(&mut net, "alice", &g, 3, "queued ", 1_000);
    assert!(
        net.n("alice")
            .deliveries(&g, &ids[0])
            .expect("d")
            .is_empty()
    );
    let alice = net.npub("alice");
    net.call("bob", |n, now| n.remove(&g, &[alice], now))
        .expect("remove");
    net.run_for(120_000).expect("run");
    hold.set(false);
    net.run_for(3_600_000).expect("run");
    let removed = net
        .n("alice")
        .host()
        .engine
        .group_record(&GroupId::new(g.clone()))
        .is_ok_and(|r| r.removed);
    assert!(removed, "alice knows that she is out");
    for id in &ids {
        let f = fates(&mut net, "alice", &g, id);
        assert_eq!(f.len(), 2, "{f:?}");
        for (at, x) in &f {
            assert_eq!(*x, failed("not_a_member"), "at {at}");
        }
    }
    assert!(net.settle(3_600_000).expect("settle"));
    for who in ["bob", "carol"] {
        assert_eq!(read(&mut net, who, &g).len(), 0);
    }
}

/// DL11: a member writes, not knowing that it was removed; the others learn of
/// its message only when they are too far on to read it. It is out of the
/// group and cannot encrypt it again: the message has failed.
#[test]
fn dl11_written_by_a_member_already_removed() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 50_101).expect("net");
    let g = found(&mut net, "alice", &["bob", "carol"], &["alice", "bob"]);
    let c = net.idx("carol");
    let hold = drop_while(&mut net, move |s| s.from == c || s.to == Some(c));
    let carol = net.npub("carol");
    net.call("bob", |n, now| n.remove(&g, &[carol], now))
        .expect("remove");
    net.run_for(30_000).expect("run");
    let early = say_now(&mut net, "carol", &g, "am I still here");
    for k in 0..PAST_EPOCHS + 1 {
        net.call("bob", |n, now| n.rename(&g, &format!("r{k}"), now))
            .expect("rename");
        net.run_for(20_000).expect("run");
    }
    hold.set(false);
    assert!(net.settle(3_600_000).expect("settle"));
    net.run_for(1_800_000).expect("run");
    assert!(net.settle(3_600_000).expect("settle"));
    let f = fates(&mut net, "carol", &g, &early);
    assert_eq!(f.len(), 2);
    for (at, x) in &f {
        assert_eq!(*x, failed("not_a_member"), "at {at}");
    }
    for who in ["alice", "bob"] {
        assert_eq!(read(&mut net, who, &g).len(), 0);
    }
    g0(&net, "dl11b");
}

/// DL11: a member writes on a branch of the group that loses, and is removed
/// before its message is settled: it has failed where that branch is not
/// known, and does not wait for it.
#[test]
fn dl11_written_on_a_lost_branch_by_a_member_then_removed() {
    let all = ["alice", "bob", "carol", "dave"];
    let mut net = SimNet::new(&all, 50_102).expect("net");
    // (with their help he may come to the branch that won before he hears of
    // his removal, and write there)
    net.without_sync();
    let g = found(&mut net, "alice", &all[1..], &["alice", "bob"]);
    let (a, b, c, d) = (
        net.idx("alice"),
        net.idx("bob"),
        net.idx("carol"),
        net.idx("dave"),
    );
    let t0 = net.now;
    let heal = t0 + 60_000;
    net.partitions.push(Partition {
        from_ms: t0,
        until_ms: heal,
        side: [a, c].into_iter().collect(),
    });
    // nobody has Dave's message before the heal, and nobody but Bob reaches
    // him before his removal is settled among the others
    let hold = drop_while(&mut net, move |s| {
        (s.from == d && s.to == Some(b) && s.at < heal) || (s.to == Some(d) && s.from != b)
    });
    net.call("bob", |n, now| n.rename(&g, "loses", now))
        .expect("rename");
    net.run_for(5_000).expect("run");
    let id = say_now(&mut net, "dave", &g, "on the branch that loses");
    net.run_for(2_000).expect("run");
    for name in ["wins", "wins again"] {
        net.call("alice", |n, now| n.rename(&g, name, now))
            .expect("rename");
        net.run_for(5_000).expect("run");
    }
    net.run_until(heal + 20_000).expect("heal");
    let dave = net.npub("dave");
    net.call("alice", |n, now| n.remove(&g, &[dave], now))
        .expect("remove");
    net.run_for(150_000).expect("run");
    hold.set(false);
    assert!(net.settle(3_600_000).expect("settle"));
    net.run_for(1_800_000).expect("run");
    assert!(net.settle(3_600_000).expect("settle"));
    let row = rows(&mut net, "dave", &g)
        .into_iter()
        .find(|r| r.app_event_id == id)
        .expect("row");
    assert_eq!(row.state, MessageState::Invalidated);
    let f = fates(&mut net, "dave", &g, &id);
    assert_eq!(f.len(), 3);
    for (at, x) in &f {
        // Bob may have read it before he left that branch
        let had = read(&mut net, at, &g).len();
        assert!(had == 0 || at == "bob", "{at} has it");
        let want = if had == 0 {
            failed("superseded")
        } else {
            (DeliveryState::Delivered, None)
        };
        assert_eq!(*x, want, "at {at}");
    }
    g0(&net, "dl11c");
}

/// DL12: a message that was accepted survives a crash at every point and is
/// sent once, sent directly or queued behind a pending change; the caller
/// that got no answer and asks again gets the same message.
#[test]
fn dl12_crashes() {
    let mut seed = 50_110;
    for (queued, asks_again) in [(false, true), (true, true), (false, false), (true, false)] {
        for point in [
            CrashPoint::MessageAfterStored,
            CrashPoint::AfterSendBeforeFreeze,
            CrashPoint::AfterFreezeBeforeTransmit,
        ] {
            seed += 1;
            let (mut net, g) = pair(seed);
            let (a, b) = (net.idx("alice"), net.idx("bob"));
            if queued {
                net.crash(b);
                net.call("alice", |n, now| n.rename(&g, "pending", now))
                    .expect("rename");
            }
            say_now(&mut net, "alice", &g, "before");
            net.n("alice").arm_crash(point);
            let at = net.now / 1000;
            let r = net.call("alice", |n, now| n.send_text(&g, "the one", at, now));
            assert!(
                matches!(r, Err(NodeError::Crashed(p)) if p == point),
                "{r:?}"
            );
            net.run_for(2_000).expect("run");
            net.start(a).expect("start");
            // no answer: the caller asks again, twice, or not at all
            let id = rows(&mut net, "alice", &g)
                .into_iter()
                .rfind(|r| r.direction == Direction::Out && r.kind == 9)
                .expect("stored")
                .app_event_id;
            if asks_again {
                assert_eq!(id, say(&mut net, "alice", &g, "the one", at));
                assert_eq!(id, say(&mut net, "alice", &g, "the one", at));
            }
            // what the engine had already is taken over, not made again
            let alice = net.n("alice");
            let adopted = (alice.stat("event_adopted"), alice.stat("intent_adopted"));
            let want = match (point, queued) {
                (CrashPoint::AfterFreezeBeforeTransmit, false) => (1, 0),
                (CrashPoint::MessageAfterStored, _) | (_, false) => (0, 0),
                (_, true) => (0, 1),
            };
            assert_eq!(adopted, want, "{point:?} queued {queued}");
            say_now(&mut net, "alice", &g, "after");
            if queued {
                net.start(b).expect("start");
            }
            assert!(net.settle(3_600_000).expect("settle"));
            assert_same(
                &read(&mut net, "bob", &g),
                &["before", "the one", "after"].map(str::to_owned),
                &format!("{point:?} queued {queued}"),
            );
            assert_eq!(
                fates(&mut net, "alice", &g, &id)["bob"],
                (DeliveryState::Delivered, None),
                "{point:?} queued {queued} asks again {asks_again}"
            );
            g0(&net, "dl12");
        }
    }

    // the receiver
    for point in [
        CrashPoint::AfterIngestBeforeStored,
        CrashPoint::AfterIngestBeforeAck,
    ] {
        seed += 1;
        let (mut net, g) = pair(seed);
        let b = net.idx("bob");
        net.n("bob").arm_crash(point);
        let ids = write(&mut net, "alice", &g, 4, "m", 100);
        net.run_for(20_000).expect("run");
        assert!(!net.is_up(b), "{point:?} was reached");
        net.start(b).expect("start");
        assert!(net.settle(3_600_000).expect("settle"));
        assert_same(&read(&mut net, "bob", &g), &names("m", 4), "bob");
        for id in &ids {
            assert_eq!(
                fates(&mut net, "alice", &g, id)["bob"],
                (DeliveryState::Delivered, None)
            );
        }
        g0(&net, "dl12");
    }

    // the sender between the word "unreadable" and what follows from it
    let mut net = SimNet::new(&["alice", "bob", "carol"], 50_130).expect("net");
    net.without_sync();
    let g = found(&mut net, "alice", &["bob", "carol"], &["alice", "bob"]);
    let (a, c) = (net.idx("alice"), net.idx("carol"));
    let hold = drop_while(&mut net, move |s| s.from == a && s.to == Some(c));
    let id = say_now(&mut net, "alice", &g, "old");
    for k in 0..7 {
        net.call("bob", |n, now| n.rename(&g, &format!("r{k}"), now))
            .expect("rename");
        net.run_for(60_000).expect("run");
    }
    net.n("alice").arm_crash(CrashPoint::MessageAfterUnreadable);
    hold.set(false);
    net.run_for(1_800_000).expect("run");
    assert!(!net.is_up(a), "reached");
    net.start(a).expect("start");
    assert!(net.settle(3_600_000).expect("settle"));
    assert_eq!(read(&mut net, "carol", &g), ["old"]);
    assert_eq!(read(&mut net, "bob", &g), ["old"]);
    for (at, f) in fates(&mut net, "alice", &g, &id) {
        assert_eq!(f, (DeliveryState::Delivered, None), "at {at}");
    }
}

/// DL13: a frame that comes again after the receiver's restart is answered
/// truthfully from its database: a message it stored is delivered, one it
/// holds is held (its sender sends all of it again), and one it cannot read
/// any more is not said to be delivered.
#[test]
fn dl13_answers_after_a_restart() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 50_140).expect("net");
    net.without_sync();
    let g = found(&mut net, "alice", &["bob", "carol"], &["alice", "bob"]);
    let (a, b, c) = (net.idx("alice"), net.idx("bob"), net.idx("carol"));
    let long = "x".repeat(60_000);
    say_now(&mut net, "alice", &g, "short");
    assert!(net.settle(600_000).expect("settle"));
    let first: Vec<Sent> = frames(&net, "alice", "carol", 0)
        .into_iter()
        .filter(|(_, f)| f.t == FrameType::Event)
        .map(|(s, _)| s)
        .collect();
    let stored = first.last().expect("sent").clone();
    let sid = Frame::decode(&stored.bytes).expect("frame").id;
    let src = net.nodes[a].dest;
    let levels = |net: &SimNet, since: usize, id: [u8; 16]| -> Vec<(AckLevel, bool)> {
        acks(&frames(net, "carol", "alice", since))
            .into_iter()
            .flat_map(|(_, a)| a.entries)
            .filter(|e| e.id == id)
            .map(|e| (e.level, e.frags.is_some()))
            .collect()
    };
    // at once, and when its keys are long gone
    for renames in [0, PAST_EPOCHS + 2] {
        for k in 0..renames {
            net.call("bob", |n, now| n.rename(&g, &format!("r{k}"), now))
                .expect("rename");
            assert!(net.settle(600_000).expect("settle"));
        }
        restart(&mut net, "carol");
        let since = net.log.len();
        net.inject(src, c, &stored.bytes).expect("inject");
        net.run_for(5_000).expect("run");
        assert_eq!(
            levels(&net, since, sid),
            [(AckLevel::Delivered, false)],
            "after {renames} changes"
        );
    }

    // held: a long one in an epoch she does not know, then a restart
    let hold = drop_while(&mut net, move |s| s.from == b && s.to == Some(c));
    net.call("bob", |n, now| n.rename(&g, "next", now))
        .expect("rename");
    net.run_for(30_000).expect("run");
    let id = say_now(&mut net, "alice", &g, &long);
    net.run_for(60_000).expect("run");
    assert_eq!(
        state_at(&mut net, "alice", &g, &id, "carol"),
        DeliveryState::Received
    );
    restart(&mut net, "carol");
    net.run_for(1_500_000).expect("run");
    assert_eq!(
        state_at(&mut net, "alice", &g, &id, "carol"),
        DeliveryState::Received
    );
    assert!(net.n("carol").stat("held_asked") > 0, "known again");
    hold.set(false);
    assert!(net.settle(3_600_000).expect("settle"));
    assert_eq!(
        state_at(&mut net, "alice", &g, &id, "carol"),
        DeliveryState::Delivered
    );
    assert_eq!(read(&mut net, "carol", &g), ["short".to_owned(), long]);
    g0(&net, "dl13");
}

/// DL14: a message on a branch of the group that lost. The user sends it
/// again: the same message goes to every recipient; who had it and lost it
/// with the branch has it back, who never had it gets it.
#[test]
fn dl14_sent_again_after_its_branch_lost() {
    let mut net = SimNet::new(&["alice", "bob", "carol", "dave"], 50_150).expect("net");
    let g = found(
        &mut net,
        "alice",
        &["bob", "carol", "dave"],
        &["alice", "carol"],
    );
    // the node would do it by itself (patch 2)
    net.n("alice").keep_lost_for_test();
    let side: BTreeSet<usize> = [net.idx("alice"), net.idx("bob")].into_iter().collect();
    let t0 = net.now;
    net.partitions.push(Partition {
        from_ms: t0,
        until_ms: t0 + 180_000,
        side,
    });
    net.call("alice", |n, now| n.rename(&g, "loses", now))
        .expect("rename");
    net.run_for(10_000).expect("run");
    let id = say_now(&mut net, "alice", &g, "on the branch that loses");
    for k in 0..3 {
        net.call("carol", |n, now| n.rename(&g, &format!("wins {k}"), now))
            .expect("rename");
        net.run_for(20_000).expect("run");
    }
    assert_eq!(read(&mut net, "bob", &g).len(), 1);
    assert_eq!(
        state_at(&mut net, "alice", &g, &id, "bob"),
        DeliveryState::Delivered
    );
    net.run_until(t0 + 181_000).expect("heal");
    net.run_for(1_200_000).expect("run");
    assert!(net.settle(3_600_000).expect("settle"));
    let mine = |net: &mut SimNet, who: &str| {
        rows(net, who, &g)
            .into_iter()
            .find(|r| r.app_event_id == id)
            .map(|r| r.state)
    };
    assert_eq!(mine(&mut net, "alice"), Some(MessageState::Invalidated));
    assert_eq!(mine(&mut net, "bob"), Some(MessageState::Invalidated));
    let f = fates(&mut net, "alice", &g, &id);
    for who in ["carol", "dave"] {
        assert_eq!(f[who], failed("superseded"), "{who}");
        assert_eq!(mine(&mut net, who), None);
    }
    net.events("bob");
    net.call("alice", |n, now| n.send_again(&g, &id, now))
        .expect("send again");
    assert!(net.settle(3_600_000).expect("settle"));
    assert_eq!(mine(&mut net, "alice"), Some(MessageState::Sent));
    for (at, f) in fates(&mut net, "alice", &g, &id) {
        assert_eq!(f, (DeliveryState::Delivered, None), "at {at}");
        assert_eq!(
            mine(&mut net, &at),
            Some(MessageState::Delivered),
            "at {at}"
        );
    }
    let restored = net
        .events("bob")
        .into_iter()
        .filter(|e| matches!(e, NodeEvent::MessageRestored { .. }))
        .count();
    assert_eq!(restored, 1);
    g0(&net, "dl14");
}

/// DL14, the other half: a message given up because its branch had lost, and
/// that branch is the group's after all. It is valid again and goes again.
/// (Such a return is a matter of seconds in a random history; here the loss
/// is written by hand, and the next choice between two branches lets the
/// node look at the engine's record.)
#[test]
fn dl14_a_branch_that_came_back() {
    let (mut net, g) = pair(50_151);
    let lost: Rc<std::cell::RefCell<BTreeSet<[u8; 16]>>> = Rc::default();
    let every = Rc::new(Cell::new(true));
    let (l, e) = (lost.clone(), every.clone());
    net.drop_filter = Some(Box::new(move |s| {
        Frame::decode(&s.bytes)
            .is_ok_and(|f| f.t == FrameType::Event && (e.get() || l.borrow().contains(&f.id)))
    }));
    let mut ids = BTreeMap::new();
    for (who, to) in [("alice", "bob"), ("bob", "alice")] {
        // the node would send it again by itself (patch 2)
        net.n(who).keep_lost_for_test();
        let id = say_now(&mut net, who, &g, &format!("from {who}"));
        let to = net.npub(to);
        let db = net.n(who).db();
        let wire = db.own_wires(&g, &id).expect("wires")[0];
        lost.borrow_mut()
            .insert(wire[..16].try_into().expect("a frame id"));
        assert!(db.mark_invalidated(&wire).expect("mark").is_some());
        assert!(
            db.set_fate(&g, &id, &to, (Fate::Failed, Some("superseded")), &[], 1)
                .expect("fate")
                .is_some()
        );
        ids.insert(who, id);
    }
    every.set(false);
    let t0 = net.now;
    let side = [net.idx("alice")].into_iter().collect();
    net.partitions.push(Partition {
        from_ms: t0,
        until_ms: t0 + 60_000,
        side,
    });
    for who in ["alice", "bob"] {
        net.call(who, |n, now| n.rename(&g, &format!("by {who}"), now))
            .expect("rename");
    }
    net.run_for(3_600_000).expect("an hour");
    let mut back = 0;
    for (who, to) in [("alice", "bob"), ("bob", "alice")] {
        let state = rows(&mut net, who, &g)
            .into_iter()
            .find(|r| r.app_event_id == ids[who])
            .expect("row")
            .state;
        if net.n(who).stat("superseded_again") == 0 {
            assert_eq!(state, MessageState::Invalidated);
            continue;
        }
        back += 1;
        assert_eq!(state, MessageState::Sent, "{who}");
        assert_eq!(
            fates(&mut net, who, &g, &ids[who])[to],
            (DeliveryState::Delivered, None),
            "{who}"
        );
        assert_eq!(read(&mut net, to, &g), [format!("from {who}")]);
    }
    assert!(back > 0, "one of the two branches lost");
}

/// DL21: a node that waits for an absent contact sleeps: a message on its
/// way, messages behind a change nobody took, and those the engine had
/// queued and sent since. (Before, the last two woke it five times a second,
/// for as long as the contact was away.)
#[test]
fn dl21_a_waiting_node_sleeps() {
    let wakes = |net: &mut SimNet| {
        let until = net.now + 3_600_000;
        let mut n = 0;
        while net.next_event().is_some_and(|t| t <= until) {
            net.step().expect("step");
            n += 1;
        }
        net.run_until(until).expect("run");
        n
    };
    let (mut net, g) = pair(50_160);
    let b = net.idx("bob");
    net.crash(b);
    say_now(&mut net, "alice", &g, "one");
    let sent = wakes(&mut net);
    net.call("alice", |n, now| n.rename(&g, "while away", now))
        .expect("rename");
    let ids = write(&mut net, "alice", &g, 3, "m", 1_000);
    let behind = wakes(&mut net);
    // Bob took the change, and is gone again before the messages came
    let commit = *net
        .n("alice")
        .db()
        .old_commits(u64::MAX >> 1)
        .expect("db")
        .last()
        .expect("the change");
    let commit = inim_wire::frame_id_of(&commit);
    let confirmed = net.n("alice").stat("confirmed");
    forge_ack(&mut net, "bob", "alice", commit, AckLevel::Received, None);
    let released = wakes(&mut net);
    assert_eq!(net.n("alice").stat("confirmed"), confirmed + 1);
    report(&format!(
        "DL21 wakes in an hour for an absent contact: {sent} with a message on its way, {behind} with three more behind a pending change, {released} once they were released"
    ));
    for n in [sent, behind, released] {
        assert!(n <= 300, "{n} wakes in an hour");
    }
    restart(&mut net, "alice");
    say_now(&mut net, "alice", &g, "and one after it");
    let after = wakes(&mut net);
    assert!(after <= 300, "{after} wakes in an hour after a restart");
    assert_made_in_order(&mut net, "alice", &g, &ids);
}

/// Whether two members are told of each other that their copies of the group
/// will not come together.
fn apart(net: &mut SimNet, one: &str, other: &str, g: &[u8]) -> bool {
    let mut told = |who: &str, of: &str| {
        let of = net.npub(of);
        let rifts = net.n(who).rifts(g).expect("rifts");
        rifts.iter().any(|r| r.npub == of)
    };
    told(one, other) && told(other, one)
}

/// One random history of four members: loss, duplicates, delays,
/// partitions with an admin on either side, restarts, renames by both and,
/// with `members`, an invite and a removal. Returns the messages accepted
/// and why deliveries failed.
fn history(seed: u64, members: bool) -> (usize, BTreeMap<String, usize>) {
    let mut r = Rng::new(0x0D1_0000 + seed);
    let all = ["a", "b", "c", "d", "e"];
    let mut net = SimNet::new(&all, 51_000 + seed).expect("net");
    let g = found(&mut net, "a", &["b", "c", "d"], &["a", "b"]);
    // Every third history on slow machines: each work budget of the engine
    // runs out after a few readings of the clock.
    if seed.is_multiple_of(3) || std::env::var_os("DELIVERY_SLOW").is_some() {
        for name in &all[..4] {
            net.slow_engine(name, 60).expect("slow engine");
        }
    }
    net.faults = Faults {
        loss: r.unit() * 0.35,
        dup: r.unit() * 0.2,
        base_delay_ms: 50 + r.below(2_000),
        jitter_ms: r.below(4_000),
    };
    let t0 = net.now;
    let span = 900_000 + r.below(1_800_000);
    for _ in 0..r.below(3) {
        let side: BTreeSet<usize> = (0..4)
            .filter(|i| *i == 0 || (*i > 1 && r.below(2) == 0))
            .collect();
        let from = t0 + r.below(span);
        net.partitions.push(Partition {
            from_ms: from,
            until_ms: from + 60_000 + r.below(600_000),
            side,
        });
    }
    let mut accepted: Vec<(usize, String)> = Vec::new();
    let mut down: BTreeMap<usize, u64> = BTreeMap::new();
    let (mut invited, mut removed) = (false, false);
    let mut renames = 0;
    while net.now < t0 + span {
        net.run_for(1_000 + r.below(30_000)).expect("run");
        let due: Vec<usize> = down
            .iter()
            .filter(|(_, t)| **t <= net.now)
            .map(|(i, _)| *i)
            .collect();
        for i in due {
            down.remove(&i);
            net.start(i).expect("start");
        }
        let who = usize::try_from(r.below(4)).expect("usize");
        if down.contains_key(&who) || !net.is_up(who) {
            continue;
        }
        let name = all[who];
        let out = members
            && net
                .n(name)
                .host()
                .engine
                .group_record(&GroupId::new(g.clone()))
                .is_ok_and(|x| x.removed);
        match r.below(20) {
            0 | 1 => {
                net.crash(who);
                let back = net.now + r.below(400_000);
                down.insert(who, back);
            }
            // the more so while each cannot know of the other's
            2..=3 | 14..=19 if who < 2 && (r.below(6) == 0 || split(&net)) => {
                renames += 1;
                let _ = net.call(name, |n, now| n.rename(&g, &format!("r{renames}"), now));
            }
            4 if members && who < 2 && !invited => {
                let e = net.npub("e");
                invited = net.call(name, |n, now| n.invite(&g, &[e], now)).is_ok();
            }
            5 if members && who < 2 && !removed => {
                let d = net.npub("d");
                removed = net.call(name, |n, now| n.remove(&g, &[d], now)).is_ok();
            }
            _ => {
                for _ in 0..1 + r.below(6) {
                    let text = format!("{name}{}", accepted.len());
                    let at = net.now / 1000;
                    match net.call(name, |n, now| n.send_text(&g, &text, at, now)) {
                        Ok(id) => accepted.push((who, id)),
                        Err(e) => assert!(out || members, "seed {seed}: {e}"),
                    }
                }
            }
        }
    }
    net.faults = Faults::default();
    for i in down.into_keys() {
        net.start(i).expect("start");
    }
    // everyone back, nothing lost any more; what a member holds is asked
    // about at most every 12 minutes
    for _ in 0..6 {
        if !net.settle(7_200_000).expect("settle") {
            let busy: Vec<String> = all
                .iter()
                .map(|n| {
                    let node = net.n(n);
                    let e = node.host().engine.epoch(&GroupId::new(g.clone())).ok();
                    format!("{n} ({e:?}): {}", node.busy_for_test())
                })
                .collect();
            panic!("seed {seed}: not settled: {busy:#?}");
        }
        net.run_for(1_500_000).expect("run");
        let mut any = !net.quiet();
        for name in all {
            for o in net.n(name).rejoin_offers(&g).expect("offers") {
                any |= net
                    .call(name, |n, now| n.confirm_rejoin(&g, &o.welcome_id, now))
                    .is_ok();
            }
        }
        if !any {
            break;
        }
    }
    // A member removed on a branch it did not follow, whose own branch
    // nobody else kept, is not told (p5-results.md, finding 9): it still
    // writes, and the others hold what it wrote. `SYNC` is to tell it (P5.4).
    let gid = GroupId::new(g.clone());
    let out = members
        && !net
            .n("a")
            .host()
            .recipients(&gid)
            .expect("roster")
            .iter()
            .any(|m| m.as_slice() == net.npub("d"));
    let unaware = out
        && !net
            .n("d")
            .host()
            .engine
            .group_record(&gid)
            .is_ok_and(|x| x.removed);
    let mut why: BTreeMap<String, usize> = BTreeMap::new();
    for (who, id) in &accepted {
        let name = all[*who];
        let row = rows(&mut net, name, &g)
            .into_iter()
            .find(|r| r.app_event_id == *id)
            .unwrap_or_else(|| panic!("seed {seed}: {name} lost its own {id}"));
        let f = fates(&mut net, name, &g, id);
        assert!(!f.is_empty(), "seed {seed}: {name}'s {id} never left");
        for (at, (state, reason)) in f {
            let there = rows(&mut net, &at, &g)
                .into_iter()
                .find(|r| r.app_event_id == *id);
            match state {
                DeliveryState::Delivered => assert!(
                    there.is_some(),
                    "seed {seed}: {name}'s {id} is not stored at {at}"
                ),
                DeliveryState::Failed => {
                    let reason = reason.expect("reason");
                    if !members {
                        assert_eq!(reason, "superseded", "seed {seed}: {name}'s {id} at {at}");
                        assert_eq!(row.state, MessageState::Invalidated, "seed {seed}");
                    }
                    *why.entry(reason).or_default() += 1;
                }
                DeliveryState::Received | DeliveryState::Queued if unaware && name == "d" => {
                    assert!(there.is_none(), "seed {seed}");
                    *why.entry("held, its author does not know that it is out".into())
                        .or_default() += 1;
                }
                // (they went further apart than the engine goes back, and both
                // are told: P5.4)
                DeliveryState::Received if apart(&mut net, name, &at, &g) => {
                    *why.entry("held, on the other side of a split".into())
                        .or_default() += 1;
                }
                s => panic!("seed {seed}: {name}'s {id} at {at} is {s:?} for ever"),
            }
        }
    }
    g0(&net, &format!("dl15 {seed}"));
    (accepted.len(), why)
}

fn split(net: &SimNet) -> bool {
    net.partitions
        .iter()
        .any(|p| (p.from_ms..p.until_ms).contains(&net.now))
}

/// Runs the histories `from` … (or the one of `DELIVERY_SEED`).
fn histories(from: u64, runs: u64, members: bool) -> (u64, usize, BTreeMap<String, usize>) {
    let one: Option<u64> = std::env::var("DELIVERY_SEED")
        .ok()
        .and_then(|v| v.parse().ok());
    let runs = one.map_or(runs, |_| 1);
    let from = one.unwrap_or(from);
    let mut messages = 0;
    let mut why: BTreeMap<String, usize> = BTreeMap::new();
    for seed in from..from + runs {
        let (m, w) = history(seed, members);
        messages += m;
        for (k, n) in w {
            *why.entry(k).or_default() += n;
        }
    }
    (runs, messages, why)
}

/// DL15: random histories: when everyone is back, every message that was
/// accepted is stored at every recipient, or its author sees that it was
/// not and why (its branch of the group lost); nothing stays on its way.
#[test]
fn dl15_random() {
    let (runs, messages, why) = histories(0, seeds(6), false);
    report(&format!(
        "DL15 {runs} random histories: {messages} messages, each stored at every recipient or reported as failed there: {why:?}"
    ));
}

/// DL16: the same with an invite and a removal under way.
#[test]
fn dl16_random_with_members_coming_and_going() {
    let (mut runs, mut messages, mut why) = histories(1_000, seeds(4), true);
    if std::env::var_os("DELIVERY_SEED").is_none() {
        // one removed on a branch that lost: what it wrote there is held by
        // somebody who went on by another (Phase 5 patch 3)
        let (m, w) = history(71_007, true);
        (runs, messages) = (runs + 1, messages + m);
        for (k, n) in w {
            *why.entry(k).or_default() += n;
        }
    }
    report(&format!(
        "DL16 {runs} random histories with members coming and going: {messages} messages, each stored at every recipient or reported as failed there: {why:?}"
    ));
}

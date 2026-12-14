//! Groups over the binding: G1 (1:1), G2 (group lifecycle), G3 (a
//! fragmented Welcome). AC-P3-D03, D04; docs/plans/p3-test-matrix.md.
mod support;

use std::collections::{BTreeMap, BTreeSet};

use inim_node::NodeEvent;
use inim_node::sim::{SimNet, key_of};
use inim_wire::{EventBody, EventKind, Frame, FrameType};
use support::*;

#[test]
fn g1_one_to_one() {
    let mut net = SimNet::new(&["alice", "bob"], 1).expect("net");
    let bob = net.npub("bob");
    let alice = net.npub("alice");
    let op = net
        .call("alice", |n, now| n.create_group("", &[bob], &[], now))
        .expect("create");
    // Step until Alice learns that Bob persisted the join.
    let mut group = None;
    let mut established = false;
    for _ in 0..10_000 {
        net.step().expect("step");
        for e in net.events("alice") {
            match e {
                NodeEvent::GroupCreated { op: o, group: g } if o == op => group = Some(g),
                NodeEvent::WelcomeDelivered { to, .. } if to == bob => established = true,
                _ => {}
            }
        }
        if established {
            break;
        }
    }
    let group = group.expect("group created");
    assert!(established, "the Welcome was not DELIVERED");
    // Established only after the join is persisted: Bob's engine has the
    // group the moment Alice sees DELIVERED.
    assert_eq!(
        epoch(&mut net, "bob", &group),
        epoch(&mut net, "alice", &group)
    );
    assert!(net.events("bob").iter().any(|e| matches!(
        e,
        NodeEvent::Joined { welcomer: Some(w), .. } if *w == alice
    )));
    let base = net.now / 1000;
    for i in 0..5u64 {
        say(&mut net, "alice", &group, &format!("a{i}"), base + i);
        say(&mut net, "bob", &group, &format!("b{i}"), base + 10 + i);
    }
    assert!(net.settle(600_000).expect("settle"));
    let at_bob = texts(&mut net, "bob", &group);
    let at_alice = texts(&mut net, "alice", &group);
    let want_b: Vec<String> = (0..5).map(|i| format!("a{i}")).collect();
    let want_a: Vec<String> = (0..5).map(|i| format!("b{i}")).collect();
    let mut got_b: Vec<String> = at_bob.iter().map(|(_, t)| t.clone()).collect();
    let mut got_a: Vec<String> = at_alice.iter().map(|(_, t)| t.clone()).collect();
    got_b.sort();
    got_a.sort();
    assert_eq!(got_b, want_b);
    assert_eq!(got_a, want_a);
    assert!(at_bob.iter().all(|(a, _)| *a == alice));
    assert!(at_alice.iter().all(|(a, _)| *a == bob));
    let e = assert_snapshots_equal(&mut net, &["alice", "bob"], &group);
    report(&format!(
        "G1 1:1 established, 5+5 messages each once with the right author, snapshots equal at epoch {e}; {} datagrams, virtual {} ms",
        net.log.len(),
        net.now - net.start_ms
    ));
    g0(&net, "g1");
}

/// Every current member says one message; returns what each should get.
fn round(
    net: &mut SimNet,
    group: &[u8],
    members: &[&str],
    tag: &str,
    expect: &mut BTreeMap<String, BTreeSet<String>>,
    sent: &mut Vec<String>,
) {
    let base = net.now / 1000;
    for (i, m) in members.iter().enumerate() {
        let text = format!("{tag}:{m}");
        say(net, m, group, &text, base + i as u64);
        sent.push(text.clone());
        for other in members.iter().filter(|o| *o != m) {
            expect
                .entry((*other).to_owned())
                .or_default()
                .insert(text.clone());
        }
    }
    assert!(net.settle(600_000).expect("settle"), "{tag}: not settled");
}

#[test]
fn g2_group_lifecycle() {
    let names = ["a", "b", "c", "d", "e"];
    let mut net = SimNet::new(&names, 2).expect("net");
    let group = found(&mut net, "a", &["b", "c"], &[]);
    let mut expect: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut sent = Vec::new();
    let mut epochs = vec![assert_snapshots_equal(&mut net, &["a", "b", "c"], &group)];
    round(
        &mut net,
        &group,
        &["a", "b", "c"],
        "e1",
        &mut expect,
        &mut sent,
    );

    let (d, e) = (net.npub("d"), net.npub("e"));
    net.call("a", |n, now| n.invite(&group, &[d, e], now))
        .expect("invite");
    assert!(net.settle(600_000).expect("settle"));
    epochs.push(assert_snapshots_equal(
        &mut net,
        &["a", "b", "c", "d", "e"],
        &group,
    ));
    round(
        &mut net,
        &group,
        &["a", "b", "c", "d", "e"],
        "e2",
        &mut expect,
        &mut sent,
    );

    net.call("a", |n, now| n.rename(&group, "renamed", now))
        .expect("rename");
    assert!(net.settle(600_000).expect("settle"));
    epochs.push(assert_snapshots_equal(
        &mut net,
        &["a", "b", "c", "d", "e"],
        &group,
    ));
    for m in names {
        let s = snapshot(&mut net, m, &group);
        assert_eq!(s.group_name, "renamed");
    }
    round(
        &mut net,
        &group,
        &["a", "b", "c", "d", "e"],
        "e3",
        &mut expect,
        &mut sent,
    );

    net.call("a", |n, now| n.remove(&group, &[e], now))
        .expect("remove");
    assert!(net.settle(600_000).expect("settle"));
    let removed_at = assert_snapshots_equal(&mut net, &["a", "b", "c", "d"], &group);
    epochs.push(removed_at);
    round(
        &mut net,
        &group,
        &["a", "b", "c", "d"],
        "e4",
        &mut expect,
        &mut sent,
    );

    for m in ["a", "b", "c", "d"] {
        let got: BTreeSet<String> = texts(&mut net, m, &group)
            .into_iter()
            .map(|(_, t)| t)
            .collect();
        let n = texts(&mut net, m, &group).len();
        assert_eq!(n, got.len(), "{m} got a message twice");
        assert_eq!(&got, expect.get(m).expect("expected"), "{m}");
    }
    // The removed member reads nothing of the epoch it was removed in or later.
    let e_rows = rows(&mut net, "e", &group);
    assert!(
        e_rows
            .iter()
            .all(|r| r.epoch.is_none_or(|x| x < removed_at))
    );
    assert!(
        !texts(&mut net, "e", &group)
            .iter()
            .any(|(_, t)| t.starts_with("e4:"))
    );
    assert_snapshots_equal(&mut net, &["a", "b", "c", "d"], &group);
    report(&format!(
        "G2 5 nodes: epochs {epochs:?}; {} messages, each delivered once to every member of its epoch; removed member holds nothing of epoch >= {removed_at}; {} datagrams",
        sent.len(),
        net.log.len()
    ));
    g0(&net, "g2");
}

#[test]
fn g3_fragmented_welcome() {
    let mut net = SimNet::new(&["alice", "bob"], 3).expect("net");
    // 98 invitees that are not nodes: KeyPackages from in-memory engines.
    let mut kps = Vec::new();
    for i in 0..98 {
        let storage = inim_mls::storage_sqlite::SqliteAccountStorage::in_memory().expect("storage");
        let mut engine =
            inim_mls::build_engine(storage, &key_of(&format!("nostr/m{i}")), None).expect("engine");
        kps.push(
            inim_mls::cgka_traits::engine::CgkaEngine::fresh_key_package(&mut engine)
                .expect("kp")
                .bytes,
        );
    }
    let bob = net.npub("bob");
    let bob_i = net.idx("bob");
    let alice_i = net.idx("alice");
    // Drop fragment 2 of the Welcome to Bob, once.
    let mut dropped = false;
    net.drop_filter = Some(Box::new(move |s| {
        if dropped || s.to != Some(bob_i) || s.from != alice_i {
            return false;
        }
        let Ok(f) = Frame::decode(&s.bytes) else {
            return false;
        };
        if f.t == FrameType::Event && f.frag.is_some_and(|(i, _)| i == 2) {
            dropped = true;
            return true;
        }
        false
    }));
    let op = net
        .call("alice", |n, now| {
            n.create_group_with("big", &[bob], kps, &[], now)
        })
        .expect("create");
    let mut joined = false;
    let mut delivered = false;
    let mut group = None;
    for _ in 0..200_000 {
        net.step().expect("step");
        for e in net.events("bob") {
            if matches!(e, NodeEvent::Joined { .. }) {
                joined = true;
            }
        }
        for e in net.events("alice") {
            match e {
                NodeEvent::GroupCreated { op: o, group: g } if o == op => group = Some(g),
                NodeEvent::WelcomeDelivered { to, .. } if to == bob => delivered = true,
                _ => {}
            }
        }
        if joined && delivered {
            break;
        }
    }
    assert!(
        joined && delivered,
        "Bob joined: {joined}, DELIVERED: {delivered}"
    );
    let group = group.expect("group");
    // The Welcome frame to Bob: its fragments in the log.
    let mut sends: BTreeMap<u16, usize> = BTreeMap::new();
    let mut count = 0u16;
    let mut size = 0usize;
    for s in net
        .log
        .iter()
        .filter(|s| s.from == alice_i && s.to == Some(bob_i))
    {
        let f = Frame::decode(&s.bytes).expect("frame");
        if f.t != FrameType::Event {
            continue;
        }
        if let Some((i, n)) = f.frag {
            *sends.entry(i).or_default() += 1;
            count = n;
        }
    }
    // Reassemble once more to measure the Welcome.
    let mut parts: BTreeMap<u16, Vec<u8>> = BTreeMap::new();
    for s in net
        .log
        .iter()
        .filter(|s| s.from == alice_i && s.to == Some(bob_i))
    {
        let f = Frame::decode(&s.bytes).expect("frame");
        if let (FrameType::Event, Some((i, _))) = (f.t, f.frag) {
            parts.insert(i, f.body);
        }
    }
    let body: Vec<u8> = parts.into_values().flatten().collect();
    if let Ok(EventBody {
        kind: EventKind::Welcome,
        m,
    }) = EventBody::decode(&body)
    {
        size = m.len();
    }
    assert!(size >= 34_000, "Welcome {size} B");
    assert!(count >= 6, "{count} fragments");
    assert_eq!(sends.get(&2), Some(&2), "fragment 2 sent twice: {sends:?}");
    assert!(
        sends.iter().all(|(i, n)| *i == 2 || *n == 1),
        "only the dropped fragment is resent: {sends:?}"
    );
    assert_eq!(
        epoch(&mut net, "bob", &group),
        epoch(&mut net, "alice", &group)
    );
    report(&format!(
        "G3 Welcome {size} B for 99 invitees in {count} fragments; fragment 2 dropped once and resent alone ({sends:?}); Bob joined"
    ));
    g0(&net, "g3");
}

/// G4 (p3-binding §12): an own change that loses to another branch. Alice
/// (with Carol and Erin) and Bob (with Dave) are cut apart; Alice renames
/// and invites Erin, Bob renames three times, so Bob's branch wins. Alice is
/// told her rename lost (`Conflict`) and her invite needs fresh material
/// (`ReinviteRequired`); her node fetches a fresh KeyPackage from Erin over
/// `KP_FETCH` and the engine re-issues the invite on Bob's branch. Erin,
/// whose copy came from the lost invite, gets a rejoin offer and keeps her
/// copy until she consents; after `confirm_rejoin` all five are on one
/// branch and a message from Erin reaches everyone.
#[test]
fn g4_superseded_invite_and_rejoin() {
    use inim_node::sim::Partition;
    let names = ["alice", "bob", "carol", "dave", "erin"];
    let mut net = SimNet::new(&names, 41).expect("net");
    let group = found(&mut net, "alice", &["bob", "carol", "dave"], &["bob"]);
    let side: BTreeSet<usize> = ["alice", "carol", "erin"]
        .iter()
        .map(|n| net.idx(n))
        .collect();
    let now = net.now;
    net.partitions.push(Partition {
        from_ms: now,
        until_ms: now + 180_000,
        side,
    });
    net.call("alice", |n, now| n.rename(&group, "from alice", now))
        .expect("rename");
    net.call("bob", |n, now| n.rename(&group, "from bob", now))
        .expect("rename");
    net.run_for(20_000).expect("run");
    let erin = net.npub("erin");
    net.call("alice", |n, now| n.invite(&group, &[erin], now))
        .expect("invite");
    net.run_for(30_000).expect("run");
    for i in 2..=3 {
        let name = format!("from bob {i}");
        net.call("bob", |n, now| n.rename(&group, &name, now))
            .expect("rename");
        net.run_for(20_000).expect("run");
    }
    assert_eq!(snapshot(&mut net, "erin", &group).group_name, "from alice");
    net.events("alice");
    assert!(net.settle(900_000).expect("settle"));
    let superseded: Vec<(String, String)> = net
        .events("alice")
        .into_iter()
        .filter_map(|e| match e {
            NodeEvent::ChangeSuperseded { kind, outcome, .. } => Some((kind, outcome)),
            _ => None,
        })
        .collect();
    assert!(
        superseded.contains(&("GroupProfile".into(), "Conflict".into())),
        "{superseded:?}"
    );
    assert!(
        superseded.contains(&("Invite".into(), "ReinviteRequired".into())),
        "{superseded:?}"
    );
    assert!(
        superseded.contains(&("Invite".into(), "Reissued".into())),
        "{superseded:?}"
    );
    // Erin holds an offer, and her copy is untouched until she consents.
    let offers = net.n("erin").rejoin_offers(&group).expect("offers");
    assert_eq!(offers.len(), 1, "one rejoin offer");
    assert_eq!(offers[0].welcomer, Some(net.npub("alice")));
    assert!(
        net.events("erin")
            .iter()
            .any(|e| matches!(e, NodeEvent::RejoinOffered { .. }))
    );
    assert_eq!(snapshot(&mut net, "erin", &group).group_name, "from alice");
    let welcome = offers[0].welcome_id.clone();
    net.call("erin", |n, now| n.confirm_rejoin(&group, &welcome, now))
        .expect("confirm");
    assert!(net.settle(600_000).expect("settle"));
    let epoch = assert_snapshots_equal(&mut net, &names, &group);
    assert_eq!(snapshot(&mut net, "erin", &group).group_name, "from bob 3");
    say_now(&mut net, "erin", &group, "erin is back");
    assert!(net.settle(600_000).expect("settle"));
    for n in ["alice", "bob", "carol", "dave"] {
        assert!(
            texts(&mut net, n, &group)
                .iter()
                .any(|(_, t)| t == "erin is back"),
            "{n} got Erin's message"
        );
    }
    report(&format!(
        "G4 superseded own changes {superseded:?}; Erin's rejoin offer from Alice kept her copy until consent; after it all five on \"from bob 3\" (epoch {epoch}) and Erin's message reached everyone"
    ));
    g0(&net, "g4");
}

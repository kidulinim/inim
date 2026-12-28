//! Persistence and crashes: P1 two databases, P2 projection, C1 restart at
//! every boundary. AC-P3-D05, D06; docs/plans/p3-test-matrix.md.
mod support;

use std::collections::{BTreeMap, BTreeSet};

use inim_core::keystore::{DB_LABEL_CORE, DB_LABEL_ENGINE, derive_db_key};
use inim_core::storage::{Storage, is_plaintext_sqlite};
use inim_mls::cgka_traits::storage::{GroupStorage, MessageStorage};
use inim_node::db::{MessageState, PageFrom};
use inim_node::sim::{Partition, SimNet, key_of};
use inim_node::{CrashPoint, NodeError, NodeEvent, Npub};
use support::*;

fn engine_tables(net: &SimNet, name: &str) -> Vec<String> {
    let n = &net.nodes[net.idx(name)];
    let key = derive_db_key(&n.opts.root, DB_LABEL_ENGINE);
    let c = rusqlite::Connection::open(&n.opts.engine_db).expect("open");
    c.execute_batch(&format!(
        "PRAGMA key = \"x'{}'\";",
        hex::encode(key.expose())
    ))
    .expect("key");
    let mut st = c
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .expect("query");
    st.query_map([], |r| r.get(0))
        .expect("rows")
        .collect::<Result<Vec<String>, _>>()
        .expect("tables")
}

#[test]
fn p1_two_databases() {
    let mut net = SimNet::new(&["alice", "bob"], 51).expect("net");
    net.call("alice", |n, now| {
        n.set_profile(
            &inim_node::profile::ProfileFields {
                name: Some("A".into()),
                ..Default::default()
            },
            now,
        )
    })
    .expect("profile");
    let group = found(&mut net, "alice", &["bob"], &[]);
    say_now(&mut net, "alice", &group, "before restart");
    say_now(&mut net, "bob", &group, "before restart too");
    assert!(net.settle(60_000).expect("settle"));
    for name in ["alice", "bob"] {
        let n = &net.nodes[net.idx(name)];
        for path in [&n.opts.inim_db, &n.opts.engine_db] {
            assert!(
                !is_plaintext_sqlite(path).expect("read"),
                "{} is encrypted",
                path.display()
            );
        }
        // The INIM database opens only with its HKDF key from the root key.
        assert!(
            Storage::open(
                &n.opts.inim_db,
                &derive_db_key(&n.opts.root, DB_LABEL_ENGINE),
                false,
                0
            )
            .is_err()
        );
        assert!(
            Storage::open(
                &n.opts.inim_db,
                &derive_db_key(&n.opts.root, DB_LABEL_CORE),
                false,
                0
            )
            .is_ok()
        );
        assert!(inim_mls::open_engine_storage(&n.opts.engine_db, &key_of("wrong root")).is_err());
    }
    let inim: BTreeSet<String> = net
        .n("alice")
        .db()
        .tables()
        .expect("tables")
        .into_iter()
        .collect();
    for t in ["peer_auth", "kp_issued", "messages", "profiles", "petnames"] {
        assert!(inim.contains(t), "migration 0002 table {t}");
    }
    let engine: BTreeSet<String> = engine_tables(&net, "alice").into_iter().collect();
    let shared: Vec<&String> = inim
        .intersection(&engine)
        .filter(|t| !t.starts_with("sqlite_"))
        .collect();
    assert!(
        shared.is_empty(),
        "no engine table in the INIM database: {shared:?}"
    );
    assert!(
        inim.iter()
            .all(|t| !t.contains("mls") && !t.contains("fanout") && !t.contains("transport")),
        "{inim:?}"
    );
    // Clean restart of both.
    let before: BTreeMap<&str, (usize, usize, usize)> = ["alice", "bob"]
        .into_iter()
        .map(|n| {
            let node = net.n(n);
            (
                n,
                (
                    node.db().peers().expect("peers").len(),
                    node.db().messages(&group).expect("messages").len(),
                    node.host().storage.list_groups().expect("groups").len(),
                ),
            )
        })
        .collect();
    let alice: Npub = net.npub("alice");
    let kref = issued_ref(&net);
    let issued_before = net.n("bob").db().kp_state(&kref).expect("kp");
    for name in ["alice", "bob"] {
        let i = net.idx(name);
        net.restart(i).expect("restart");
    }
    for (n, b) in &before {
        let node = net.n(n);
        let after = (
            node.db().peers().expect("peers").len(),
            node.db().messages(&group).expect("messages").len(),
            node.host().storage.list_groups().expect("groups").len(),
        );
        assert_eq!(&after, b, "{n} after restart");
    }
    assert_eq!(
        net.n("bob").db().kp_state(&kref).expect("kp"),
        issued_before
    );
    assert!(net.n("bob").profile(&alice).expect("db").is_some());
    say_now(&mut net, "alice", &group, "after restart");
    say_now(&mut net, "bob", &group, "after restart too");
    assert!(net.settle(60_000).expect("settle"));
    assert!(
        texts(&mut net, "bob", &group)
            .iter()
            .any(|(_, t)| t == "after restart")
    );
    assert!(
        texts(&mut net, "alice", &group)
            .iter()
            .any(|(_, t)| t == "after restart too")
    );
    report(&format!(
        "P1 INIM and engine databases encrypted (SQLCipher, HKDF keys from the root key); INIM tables {:?} share nothing with the engine's {} tables; after a clean restart groups, peers, issued KeyPackages, messages and profiles are there and messaging continues",
        inim,
        engine.len()
    ));
    g0(&net, "p1");
}

/// The kp_ref of the KeyPackage Bob issued to Alice.
fn issued_ref(net: &SimNet) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let k = frames(net, "bob", "alice", 0)
        .into_iter()
        .filter(|(_, f)| f.t == inim_wire::FrameType::KpResp)
        .find_map(
            |(_, f)| match inim_wire::KpResp::decode(&f.body).expect("resp").result {
                inim_wire::KpResult::KeyPackage(k) => Some(k),
                inim_wire::KpResult::Error(_) => None,
            },
        )
        .expect("KP_RESP");
    Sha256::digest(&k).into()
}

/// Two admins on opposite sides of a partition ({first admin, x} vs
/// {second admin, y}) commit in the same epoch; each side applies its own
/// branch. `witnesses` says who sends an app message on its side
/// (witnesses of that branch). Then the partition heals.
fn fork(seed: u64, witnesses: &[&str]) -> (SimNet, Vec<u8>) {
    let names = ["alice", "bob", "carol", "dave"];
    let mut net = SimNet::new(&names, seed).expect("net");
    let group = found(&mut net, "alice", &["bob", "carol", "dave"], &["bob"]);
    for n in names {
        assert!(
            net.n(n)
                .host()
                .storage
                .list_pending_application_events()
                .expect("outbox")
                .is_empty(),
            "{n}: GroupJoined deleted from the engine outbox"
        );
    }
    let (ai, ci) = (net.idx("alice"), net.idx("carol"));
    let now = net.now;
    net.partitions.push(Partition {
        from_ms: now,
        until_ms: now + 120_000,
        side: [ai, ci].into_iter().collect(),
    });
    net.call("alice", |n, now| n.rename(&group, "from alice", now))
        .expect("rename");
    net.call("bob", |n, now| n.rename(&group, "from bob", now))
        .expect("rename");
    net.run_for(30_000).expect("run");
    for w in witnesses {
        say_now(&mut net, w, &group, &format!("{w} on its branch"));
    }
    net.run_for(150_000).expect("run");
    assert!(net.settle(900_000).expect("settle"));
    (net, group)
}

#[test]
fn p2_projection() {
    let names = ["alice", "bob", "carol"];
    let mut net = SimNet::new(&names, 52).expect("net");
    let group = found(&mut net, "alice", &["bob", "carol"], &[]);
    // GroupJoined events were projected and deleted from the engine outbox.
    for n in names {
        assert!(
            net.n(n)
                .host()
                .storage
                .list_pending_application_events()
                .expect("outbox")
                .is_empty(),
            "{n}: GroupJoined deleted"
        );
    }
    let mut t = net.now / 1000;
    let mut sent = 0;
    for round in 0..3 {
        for n in names {
            t += 1;
            say(&mut net, n, &group, &format!("{n} {round}"), t);
            sent += 1;
        }
        // A user re-sends one logical message (same created_at): stored once.
        say(&mut net, "alice", &group, &format!("alice {round}"), t - 2);
    }
    assert!(net.settle(600_000).expect("settle"));
    for n in names {
        let rows = rows(&mut net, n, &group);
        let incoming: Vec<_> = rows.iter().filter(|r| r.message_id.is_some()).collect();
        let ids: BTreeSet<_> = incoming.iter().map(|r| r.message_id).collect();
        let events: BTreeSet<_> = incoming.iter().map(|r| r.app_event_id.clone()).collect();
        assert_eq!(ids.len(), incoming.len(), "{n}: one row per MLS message id");
        assert_eq!(events.len(), incoming.len(), "{n}: one row per app event");
        assert_eq!(
            incoming.len(),
            sent / names.len() * (names.len() - 1),
            "{n}: every payload once"
        );
        assert!(
            net.n(n)
                .host()
                .storage
                .list_pending_application_events()
                .expect("outbox")
                .is_empty(),
            "{n}: engine outbox empty after projection"
        );
        assert!(incoming.iter().all(|r| r.state == MessageState::Delivered));
    }
    report(&format!(
        "P2 {sent} payloads (+3 re-sent logical messages): one messages row each per receiver, unique by MLS message id and app event id; engine outbox empty (MessageReceived and GroupJoined)"
    ));
    g0(&net, "p2");
}

/// P2's invalidation clause: a payload delivered on a branch that later
/// loses. Alice cannot reach Bob or Dave; Carol reaches everyone, so she
/// receives each branch in send order. Bob renames (B1) and Dave posts on
/// Bob's branch (Carol delivers it: one witness). Alice, who never saw B1,
/// renames in the same epoch (A1): Carol keeps Bob's branch (equal depth,
/// one witness). Alice renames again (A2): Alice's branch is now deeper and
/// Bob's has no witness quorum, so Carol moves to it and her row of Dave's
/// message becomes `invalidated`. Every commit reaches Carol after its
/// parent, so the outcome does not depend on arrival order.
#[test]
fn p2_invalidation() {
    let names = ["alice", "bob", "carol", "dave"];
    let mut net = SimNet::new(&names, 52).expect("net");
    let group = found(&mut net, "alice", &["bob", "carol", "dave"], &["bob"]);
    let (ai, bi, di) = (net.idx("alice"), net.idx("bob"), net.idx("dave"));
    let split = std::rc::Rc::new(std::cell::Cell::new(true));
    let s = split.clone();
    net.drop_filter = Some(Box::new(move |d| {
        let pair =
            |x: usize, y: usize| d.from == x && d.to == Some(y) || d.from == y && d.to == Some(x);
        s.get() && (pair(ai, bi) || pair(ai, di))
    }));
    net.call("bob", |n, now| n.rename(&group, "from bob", now))
        .expect("rename");
    net.run_for(20_000).expect("run");
    let dave_msg = say_now(&mut net, "dave", &group, "dave on bob's branch");
    net.run_for(20_000).expect("run");
    net.call("alice", |n, now| n.rename(&group, "from alice", now))
        .expect("rename");
    net.run_for(20_000).expect("run");
    assert_eq!(snapshot(&mut net, "carol", &group).group_name, "from bob");
    net.call("alice", |n, now| n.rename(&group, "from alice 2", now))
        .expect("rename");
    net.run_for(30_000).expect("run");
    let carol_snap = snapshot(&mut net, "carol", &group);
    assert_eq!(
        carol_snap.group_name, "from alice 2",
        "Carol on the deeper branch"
    );
    let dave = net.npub("dave");
    let carol_rows = rows(&mut net, "carol", &group);
    let row = carol_rows
        .iter()
        .find(|r| r.author == dave && r.app_event_id == dave_msg)
        .expect("Carol delivered Dave's message");
    assert_eq!(row.state, MessageState::Invalidated);
    assert!(
        net.events("carol").iter().any(|e| matches!(
            e,
            NodeEvent::MessageInvalidated { message_id, .. }
                if row.message_id.is_some_and(|m| m.as_slice() == message_id.as_slice())
        )),
        "the UI was told"
    );
    // Heal; the other members' outcome is not part of P2.
    split.set(false);
    assert!(net.settle(900_000).expect("settle"));
    let after: Vec<String> = names
        .iter()
        .map(|n| format!("{n}: {}", snapshot(&mut net, n, &group).group_name))
        .collect();
    report(&format!(
        "P2 invalidation: Carol delivered Dave's message on Bob's branch, moved to Alice's deeper branch (epoch {}), and her row of it is invalidated (MessageInvalidated emitted); after the heal {after:?}",
        carol_snap.epoch
    ));
    g0(&net, "p2 invalidation");
}

/// V4 through the node: two admins on opposite sides of a 2|2 partition
/// each commit in the same epoch; both commits are confirmed and applied on
/// their side, and every member posts on its branch. After the heal every
/// member is on one branch (with raw MLS bytes this stayed split: results
/// finding 1).
#[test]
fn partition_fork_with_messages_merges() {
    let names = ["alice", "bob", "carol", "dave"];
    let (mut net, group) = fork(55, &["alice", "carol", "bob", "dave"]);
    let branch: Vec<String> = names
        .iter()
        .map(|n| snapshot(&mut net, n, &group).group_name)
        .collect();
    report(&format!("fork with 2+2 witnesses: branches {branch:?}"));
    assert!(branch.iter().all(|b| b == &branch[0]), "split: {branch:?}");
}

/// Runs `f` until the node reaches the armed crash point; returns whether
/// it crashed.
fn crash_at(
    net: &mut SimNet,
    who: &str,
    point: CrashPoint,
    f: impl FnOnce(&mut SimNet) -> Result<(), NodeError>,
) {
    let i = net.idx(who);
    net.node(i).arm_crash(point);
    match f(net) {
        Ok(()) | Err(NodeError::Crashed(_)) => {}
        Err(e) => panic!("{e}"),
    }
    for _ in 0..20_000 {
        if !net.is_up(i) {
            break;
        }
        if !net.step().expect("step") {
            break;
        }
    }
    assert!(!net.is_up(i), "{who} reached {point:?}");
    net.start(i).expect("restart");
}

#[test]
fn c1_restart_boundaries() {
    let names = ["alice", "bob", "carol"];
    let mut net = SimNet::new(&names, 53).expect("net");
    let group = found(&mut net, "alice", &["bob"], &[]);
    let mut sent: Vec<String> = Vec::new();
    let mut t = net.now / 1000;
    // 1. After `send`, before freezing: the send did not happen; the user's
    // retry with the same created_at goes out once.
    t += 1;
    let ct = t;
    crash_at(
        &mut net,
        "alice",
        CrashPoint::AfterSendBeforeFreeze,
        |net| {
            net.call("alice", |n, now| n.send_text(&group, "c1-send", ct, now))
                .map(|_| ())
        },
    );
    say(&mut net, "alice", &group, "c1-send", ct);
    sent.push("c1-send".into());
    crash_at(
        &mut net,
        "alice",
        CrashPoint::AfterSendBeforeFreeze,
        |net| net.call("alice", |n, now| n.rename(&group, "r1", now).map(|_| ())),
    );
    assert!(net.settle(600_000).expect("settle"));
    // 2. After freezing, before the first fragment.
    t += 1;
    let ct = t;
    crash_at(
        &mut net,
        "alice",
        CrashPoint::AfterFreezeBeforeTransmit,
        |net| {
            net.call("alice", |n, now| n.send_text(&group, "c1-frozen", ct, now))
                .map(|_| ())
        },
    );
    sent.push("c1-frozen".into());
    // 3. Between fragments.
    let big = format!("c1-fragments {}", "f".repeat(20_000));
    t += 1;
    let ct = t;
    crash_at(&mut net, "alice", CrashPoint::BetweenFragments, |net| {
        net.call("alice", |n, now| n.send_text(&group, &big, ct, now))
            .map(|_| ())
    });
    sent.push(big.clone());
    assert!(net.settle(600_000).expect("settle"));
    // 4. After ingest, before the ACK (at Bob).
    t += 1;
    let ct = t;
    crash_at(&mut net, "bob", CrashPoint::AfterIngestBeforeAck, |net| {
        net.call("alice", |n, now| n.send_text(&group, "c1-ingest", ct, now))
            .map(|_| ())
    });
    sent.push("c1-ingest".into());
    assert!(net.settle(600_000).expect("settle"));
    // 5. After DELIVERED arrived, before confirming (a commit).
    crash_at(
        &mut net,
        "alice",
        CrashPoint::AfterDeliveredBeforeConfirm,
        |net| net.call("alice", |n, now| n.rename(&group, "r5", now).map(|_| ())),
    );
    assert!(net.settle(600_000).expect("settle"));
    assert_eq!(snapshot(&mut net, "bob", &group).group_name, "r5");
    // 6. After confirming, before the owed Welcome.
    let carol = net.npub("carol");
    crash_at(
        &mut net,
        "alice",
        CrashPoint::AfterConfirmBeforeWelcome,
        |net| {
            net.call("alice", |n, now| n.invite(&group, &[carol], now))
                .map(|_| ())
        },
    );
    assert!(net.settle(600_000).expect("settle"));
    // 7. A reassembly in progress at Bob: he restarts after two fragments.
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let big7 = format!("c1-reassembly {}", "g".repeat(20_000));
    let since = net.log.len();
    t += 1;
    say(&mut net, "alice", &group, &big7, t);
    sent.push(big7.clone());
    for _ in 0..1000 {
        net.step().expect("step");
        let got = net.log[since..]
            .iter()
            .filter(|s| s.from == ai && s.to == Some(bi))
            .count();
        if got >= 2 {
            break;
        }
    }
    net.run_for(300).expect("run");
    net.restart(bi).expect("restart");
    assert!(net.settle(600_000).expect("settle"));

    // Afterwards: every message exactly once at Bob, snapshots equal, fresh
    // messages from each member arrive.
    let at_bob: Vec<String> = texts(&mut net, "bob", &group)
        .into_iter()
        .map(|(_, t)| t)
        .collect();
    for m in &sent {
        assert_eq!(
            at_bob.iter().filter(|t| *t == m).count(),
            1,
            "{} once at Bob",
            &m[..m.len().min(20)]
        );
    }
    let e = assert_snapshots_equal(&mut net, &names, &group);
    for (i, n) in names.iter().enumerate() {
        say(&mut net, n, &group, &format!("fresh {n}"), t + 1 + i as u64);
    }
    assert!(net.settle(600_000).expect("settle"));
    for n in names {
        let got: Vec<String> = texts(&mut net, n, &group)
            .into_iter()
            .map(|(_, t)| t)
            .collect();
        for o in names.iter().filter(|o| **o != n) {
            assert_eq!(
                got.iter().filter(|t| **t == format!("fresh {o}")).count(),
                1,
                "{n} has fresh {o} once"
            );
        }
    }
    let crashes: Vec<u32> = net.nodes.iter().map(|n| n.crashes).collect();
    report(&format!(
        "C1 restarts at 7 boundaries (send/freeze, freeze/transmit, between fragments, ingest/ACK, DELIVERED/confirm, confirm/Welcome, mid-reassembly): {} messages each once at Bob, snapshots equal at epoch {e}, fresh messages from all three delivered once; crashes per node {crashes:?}",
        sent.len()
    ));
    g0(&net, "c1");
}

/// P3 (p3-binding §12): the sender's own row of a message on a branch that
/// loses becomes `invalidated` (the engine names an own message by its
/// transport id, which the row keeps), and an own message the engine
/// queued and regenerated later gets its transport id when it goes out.
#[test]
fn p3_own_message_on_losing_branch() {
    let names = ["alice", "bob", "carol", "dave"];
    let mut net = SimNet::new(&names, 57).expect("net");
    let group = found(&mut net, "alice", &["bob", "carol", "dave"], &["bob"]);
    // Queued, then regenerated: Alice sends while her rename is pending.
    net.call("alice", |n, now| n.rename(&group, "pending", now))
        .expect("rename");
    let queued = say_now(&mut net, "alice", &group, "sent while pending");
    assert!(net.settle(600_000).expect("settle"));
    let wire = net
        .n("alice")
        .db()
        .own_wire_id(&group, &queued)
        .expect("db")
        .expect("regenerated message has its transport id");
    assert!(
        texts(&mut net, "bob", &group)
            .iter()
            .any(|(_, t)| t == "sent while pending")
    );
    // A losing branch: Bob's side renames once and Dave posts on it; Alice's
    // side renames twice, so Alice's branch is deeper and wins.
    let side: BTreeSet<usize> = [net.idx("alice"), net.idx("carol")].into_iter().collect();
    let now = net.now;
    net.partitions.push(Partition {
        from_ms: now,
        until_ms: now + 120_000,
        side,
    });
    net.call("bob", |n, now| n.rename(&group, "from bob", now))
        .expect("rename");
    net.call("alice", |n, now| n.rename(&group, "from alice", now))
        .expect("rename");
    net.run_for(20_000).expect("run");
    net.call("alice", |n, now| n.rename(&group, "from alice 2", now))
        .expect("rename");
    net.run_for(20_000).expect("run");
    // Dave's node would send it again by itself (Phase 5 patch 2)
    net.n("dave").keep_lost_for_test();
    let lost = say_now(&mut net, "dave", &group, "dave on the losing branch");
    net.run_for(20_000).expect("run");
    let lost_wire = net
        .n("dave")
        .db()
        .own_wire_id(&group, &lost)
        .expect("db")
        .expect("own row keeps its transport id");
    assert!(net.settle(900_000).expect("settle"));
    let epoch = assert_snapshots_equal(&mut net, &names, &group);
    assert_eq!(
        snapshot(&mut net, "dave", &group).group_name,
        "from alice 2"
    );
    let dave = net.npub("dave");
    let row = rows(&mut net, "dave", &group)
        .into_iter()
        .find(|r| r.author == dave && r.app_event_id == lost)
        .expect("Dave's own row");
    assert_eq!(row.state, MessageState::Invalidated);
    assert!(net.events("dave").iter().any(|e| matches!(
        e,
        NodeEvent::MessageInvalidated { message_id, .. } if *message_id == lost_wire
    )));
    report(&format!(
        "P3 own message: queued while a rename was pending, regenerated with transport id {}…; Dave's own row of his message on the losing branch invalidated (by transport id), all on \"from alice 2\" (epoch {epoch})",
        hex::encode(&wire[..4])
    ));
    g0(&net, "p3");
}

/// MP1 (P5.5): a page of a conversation, from its end, before a place and
/// after one, by number and by bytes.
#[test]
fn mp1_a_page_of_messages() {
    let mut net = SimNet::new(&["alice", "bob"], 5_590).expect("net");
    let g = found(&mut net, "alice", &["bob"], &[]);
    let other = found(&mut net, "alice", &["bob"], &[]);
    net.call("alice", |n, now| {
        n.set_profile(&inim_node::profile::ProfileFields::default(), now)
    })
    .expect("profile");
    let long = "x".repeat(30_000);
    for k in 0..40 {
        let text = if k == 20 {
            long.clone()
        } else {
            format!("t{k}")
        };
        say_now(&mut net, "alice", &g, &text);
        say_now(&mut net, "alice", &other, "elsewhere");
    }
    net.run_for(60_000).expect("run");
    let db = net.n("alice").db();
    let all = db.messages(&g).expect("messages");
    let texts: Vec<_> = all.iter().filter(|m| m.kind == 9).cloned().collect();
    assert_eq!(texts.len(), 40);
    assert!(all.len() > 40, "nothing of the node's own");
    let page = |from, service, max, bytes| {
        let p = db
            .messages_page(&g, from, service, max, bytes)
            .expect("page");
        let (at, rows): (Vec<i64>, Vec<_>) = p.rows.into_iter().unzip();
        assert!(at.windows(2).all(|w| w[0] < w[1]));
        (at, rows, p.more)
    };
    // all of it, with the node's own and without
    let big = usize::MAX;
    assert_eq!(page(PageFrom::End, true, big, big).1, all);
    let (places, rows, more) = page(PageFrom::After(0), false, big, big);
    assert_eq!((&rows, more), (&texts, false));
    // seven at a time, from either end: each once, in order
    for back in [true, false] {
        let mut got = Vec::new();
        let mut from = if back {
            PageFrom::End
        } else {
            PageFrom::After(0)
        };
        loop {
            let (at, rows, more) = page(from, false, 7, big);
            assert!(rows.len() == 7 || !more);
            if back {
                from = PageFrom::Before(at[0]);
                got.splice(0..0, rows);
            } else {
                from = PageFrom::After(at[at.len() - 1]);
                got.extend(rows);
            }
            if !more {
                break;
            }
        }
        assert_eq!(got, texts, "{back}");
    }
    // by bytes: a long one ends the page before it, and is one of its own
    let short = texts[0].payload.len() + 8;
    let (_, rows, more) = page(PageFrom::After(places[17]), false, 50, 4 * short);
    assert_eq!((rows.len(), more), (2, true));
    for from in [PageFrom::After(places[19]), PageFrom::Before(places[21])] {
        let (at, rows, more) = page(from, false, 50, 4 * short);
        assert_eq!((at, rows.len(), more), (vec![places[20]], 1, true));
    }
    // nothing there
    let end = PageFrom::After(places[39]);
    assert_eq!(page(end, false, 7, big), (Vec::new(), Vec::new(), false));
    assert!(db.read_to(&g).expect("read") < places[0]);
    report(
        "MP1 forty texts by sevens from either end: each once, in order; a page ends at so many bytes, and a longer message is one of its own",
    );
}

/// SF11 of docs/plans/p6-test-matrix.md: one message, by its own id and that
/// of its group.
#[test]
fn sf11_one() {
    let mut net = SimNet::new(&["alice", "bob"], 706).expect("net");
    let g = found(&mut net, "alice", &["bob"], &[]);
    let other = found(&mut net, "alice", &["bob"], &[]);
    for k in 0..5 {
        say_now(&mut net, "alice", &g, &format!("t{k}"));
        say_now(&mut net, "bob", &other, &format!("elsewhere {k}"));
    }
    net.run_for(60_000).expect("run");
    let db = net.n("alice").db();
    let page = |g: &[u8]| {
        let p = db.messages_page(g, PageFrom::End, true, usize::MAX, usize::MAX);
        p.expect("page").rows
    };
    let (here, there) = (page(&g), page(&other));
    assert!(here.len() >= 5 && there.len() >= 5);
    let one = |g: &[u8], id: &str| db.message(g, id).expect("read");
    for m in &here {
        assert_eq!(one(&g, &m.1.app_event_id).as_ref(), Some(m));
        assert_eq!(one(&other, &m.1.app_event_id), None);
    }
    assert_eq!(one(&g, ""), None);
}

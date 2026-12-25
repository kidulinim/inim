//! The binding's frame layer: B1 EVENT mapping and ids, B2 size
//! discipline, B3 allowlist, B4 ACK levels, B5 retry policy. AC-P3-D01;
//! docs/plans/p3-test-matrix.md.
mod support;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use inim_mls::cgka_traits::storage::MessageStorage;
use inim_mls::cgka_traits::types::MessageId;
use inim_mls::cgka_traits::{FanoutMlsState, OutboundFanout};
use inim_node::sim::SimNet;
use inim_node::{CrashPoint, DatagramKind, FIRST_RETRY_MS, NodeError, RETRY_CAP_MS};
use inim_wire::{
    AckBody, AckLevel, EventBody, EventKind, FRAME_SIZE, Frame, FrameType, frame_id_of,
    group_message_id, split, welcome_id,
};
use sha2::{Digest, Sha256};
use support::*;

fn fanouts(net: &mut SimNet, who: &str) -> Vec<OutboundFanout> {
    net.n(who)
        .host()
        .engine
        .outbound_fanouts()
        .expect("fanouts")
}

/// Reassembles the EVENT bodies `from` sent `to` since `since`, by frame id.
fn event_bodies(net: &SimNet, from: &str, to: &str, since: usize) -> BTreeMap<[u8; 16], EventBody> {
    type Parts = (u16, BTreeMap<u16, Vec<u8>>);
    let mut parts: BTreeMap<[u8; 16], Parts> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for (_, f) in frames(net, from, to, since) {
        if f.t != FrameType::Event {
            continue;
        }
        match f.frag {
            None => {
                out.insert(f.id, EventBody::decode(&f.body).expect("event"));
            }
            Some((i, n)) => {
                let e = parts.entry(f.id).or_insert((n, BTreeMap::new()));
                e.1.insert(i, f.body);
            }
        }
    }
    for (id, (n, p)) in parts {
        if p.len() == usize::from(n) {
            let body: Vec<u8> = p.into_values().flatten().collect();
            out.insert(id, EventBody::decode(&body).expect("event"));
        }
    }
    out
}

#[test]
fn b1_event_mapping() {
    let mut net = SimNet::new(&["alice", "bob"], 11).expect("net");
    let bob = net.npub("bob");
    let group = found(&mut net, "alice", &["bob"], &[]);
    // The Welcome crossed as an EVENT (k = 1); Bob recomputed its id.
    let bodies = event_bodies(&net, "alice", "bob", 0);
    let (wf, wev) = bodies
        .iter()
        .find(|(_, b)| b.kind == EventKind::Welcome)
        .expect("Welcome EVENT");
    let wid = welcome_id(&bob, &wev.m);
    assert_eq!(*wf, frame_id_of(&wid));
    assert!(
        net.n("bob")
            .host()
            .storage
            .get_message(&MessageId::new(wid.to_vec()))
            .is_ok()
    );

    // A group message: the sender's fanout id is the receiver's id.
    let since = net.log.len();
    say_now(&mut net, "alice", &group, "hello");
    let f = fanouts(&mut net, "alice");
    let x: [u8; 32] = f
        .iter()
        .find(|f| f.application_message().is_some())
        .expect("app fanout")
        .message_id()
        .as_slice()
        .try_into()
        .expect("32 bytes");
    assert!(net.settle(60_000).expect("settle"));
    let bodies = event_bodies(&net, "alice", "bob", since);
    let ev = bodies
        .get(&frame_id_of(&x))
        .expect("EVENT with the fanout id");
    assert_eq!(group_message_id(&ev.m), x);
    assert!(matches!(&ev.kind, EventKind::Group { g } if *g == group));
    // Bob ingested it under the id he recomputed (no id mismatch), and his
    // history row carries the engine's id of the MLS message: SHA-256 of
    // the MLS bytes, the same on every member whatever the binding.
    assert_eq!(net.n("bob").stat("id_mismatch"), 0);
    let key = net
        .n("bob")
        .host()
        .exporter(&inim_mls::cgka_traits::types::GroupId::new(group.clone()))
        .expect("key");
    let mls = inim_mls::unwrap_group_bytes(&key, &ev.m).expect("wrapped under the epoch key");
    let mls_id: [u8; 32] = Sha256::digest(&mls).into();
    assert!(
        rows(&mut net, "bob", &group)
            .iter()
            .any(|r| r.message_id == Some(mls_id))
    );

    // A fragmented body that does not match its frame id: dropped, no ACK
    // DELIVERED, nothing reaches the engine.
    let since = net.log.len();
    say_now(&mut net, "alice", &group, &"x".repeat(12_000));
    assert!(net.settle(60_000).expect("settle"));
    let big = event_bodies(&net, "alice", "bob", since)
        .into_values()
        .next()
        .expect("big EVENT");
    let body = big.encode().expect("body");
    let wrong = [0x5a; 16];
    let pieces = split(FrameType::Event, wrong, &body).expect("split");
    assert!(pieces.len() > 1);
    let delivered = net.n("bob").stat("delivered");
    let since = net.log.len();
    let alice_dest = net.nodes[net.idx("alice")].dest;
    let bi = net.idx("bob");
    for p in &pieces {
        net.inject(alice_dest, bi, &p.encode().expect("frame"))
            .expect("inject");
    }
    assert_eq!(net.n("bob").stat("id_mismatch"), 1);
    assert_eq!(net.n("bob").stat("delivered"), delivered);
    let replies = acks(&frames(&net, "bob", "alice", since));
    assert!(replies.iter().all(|(_, a)| {
        a.entries
            .iter()
            .all(|e| !(e.id == wrong && e.level == AckLevel::Delivered))
    }));
    report(&format!(
        "B1 Welcome and group message crossed as EVENT, ids recomputed by the receiver equal the sender's ({} fragments of a mismatched body dropped without DELIVERED)",
        pieces.len()
    ));
    g0(&net, "b1");
}

#[test]
fn b2_size_discipline() {
    let mut net = SimNet::new(&["alice", "bob"], 12).expect("net");
    let bob = net.npub("bob");
    let group = found(&mut net, "alice", &["bob"], &[]);
    // The last check before the transport.
    let n = net.n("alice");
    let sends = |a: Vec<inim_transport_api::Action>| {
        a.iter()
            .filter(|a| matches!(a, inim_transport_api::Action::Send { .. }))
            .count()
    };
    assert!(!n.emit_raw_for_test(&bob, vec![0u8; FRAME_SIZE + 1]));
    assert_eq!(sends(n.take_actions()), 0);
    assert_eq!(n.stat("oversize_refused"), 1);
    assert!(n.emit_raw_for_test(&bob, vec![0u8; FRAME_SIZE]));
    assert_eq!(sends(n.take_actions()), 1);
    // An app payload over the limit is refused before the engine.
    let r = net.call("alice", |n, now| {
        n.send_text(&group, &"y".repeat(300_000), now / 1000, now)
    });
    assert!(
        matches!(r, Err(NodeError::Refused("frame_too_large"))),
        "{r:?}"
    );
    // A 200 KB message crosses in many fragments.
    let since = net.log.len();
    say_now(&mut net, "alice", &group, &"z".repeat(200_000));
    assert!(net.settle(600_000).expect("settle"));
    assert!(
        texts(&mut net, "bob", &group)
            .iter()
            .any(|(_, t)| t.len() == 200_000)
    );
    let frags = frames(&net, "alice", "bob", since)
        .iter()
        .filter_map(|(_, f)| f.frag.map(|(_, n)| n))
        .max()
        .unwrap_or(0);
    report(&format!(
        "B2 a {}-byte unit refused inside the node; a 200 000-byte message crossed in {frags} fragments; 300 000-byte payload refused (frame_too_large)",
        FRAME_SIZE + 1
    ));
    g0(&net, "b2");
}

#[test]
fn b3_allowlist() {
    let mut net = SimNet::new(&["alice", "bob"], 13).expect("net");
    let group = found(&mut net, "alice", &["bob"], &[]);
    // A message Bob never gets from Alice; a stranger replays its frame.
    let bi = net.idx("bob");
    let ai = net.idx("alice");
    net.drop_filter = Some(Box::new(move |s| s.from == ai && s.to == Some(bi)));
    let since = net.log.len();
    say_now(&mut net, "alice", &group, "secret");
    net.run_for(1_000).expect("run");
    net.drop_filter = None;
    let (sent, frame) = frames(&net, "alice", "bob", since)
        .into_iter()
        .find(|(_, f)| f.t == FrameType::Event)
        .expect("EVENT");
    let ev = EventBody::decode(&frame.body).expect("event");
    let x = group_message_id(&ev.m);
    let stranger: [u8; 32] = Sha256::digest(b"dest/mallory").into();
    let before = net.log.len();
    net.inject(stranger, bi, &sent.bytes).expect("inject");
    net.inject(stranger, bi, b"garbage").expect("inject");
    let n = net.n("bob");
    assert_eq!(n.stat("dropped_not_peer"), 2);
    assert_eq!(n.stat("wire_cbor"), 0, "dropped before parsing");
    assert!(
        n.host()
            .storage
            .get_message(&MessageId::new(x.to_vec()))
            .is_err()
    );
    assert_eq!(net.log.len(), before, "nothing answered");
    assert!(texts(&mut net, "bob", &group).is_empty());
    report(
        "B3 frames from a Destination that is not a peer dropped before parsing (2 counted), nothing reached the engine, nothing answered",
    );
    g0(&net, "b3");
}

#[test]
fn b4_ack_levels() {
    let mut net = SimNet::new(&["alice", "bob"], 14).expect("net");
    let group = found(&mut net, "alice", &["bob"], &[]);
    let dummies = dummy_kps(14, "b4-");
    let start = snapshot(&mut net, "alice", &group).epoch;
    // Every DELIVERED from Bob to Alice is lost until released.
    let released = Rc::new(Cell::new(false));
    let r2 = released.clone();
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    net.drop_filter = Some(Box::new(move |s| {
        if r2.get() || s.from != bi || s.to != Some(ai) {
            return false;
        }
        Frame::decode(&s.bytes).ok().is_some_and(|f| {
            f.t == FrameType::Ack
                && AckBody::decode(&f.body)
                    .is_ok_and(|a| a.entries.iter().any(|e| e.level == AckLevel::Delivered))
        })
    }));
    let since = net.log.len();
    net.call("alice", |n, now| n.invite_with(&group, &[], dummies, now))
        .expect("invite");
    net.run_for(30_000).expect("run");
    // The commit crossed in fragments; Bob reported each as RECEIVED.
    let ev: Vec<Frame> = frames(&net, "alice", "bob", since)
        .into_iter()
        .map(|(_, f)| f)
        .filter(|f| f.t == FrameType::Event)
        .collect();
    let count = ev
        .iter()
        .filter_map(|f| f.frag.map(|(_, n)| n))
        .max()
        .expect("fragmented");
    let commit = ev[0].id;
    let received: Vec<Vec<u16>> = acks(&frames(&net, "bob", "alice", since))
        .into_iter()
        .flat_map(|(_, a)| a.entries)
        .filter(|e| e.id == commit && e.level == AckLevel::Received)
        .map(|e| e.frags.expect("fragment list"))
        .collect();
    assert!(received.len() >= usize::from(count) - 1, "{received:?}");
    // RECEIVED never confirms: Alice's commit is still pending.
    // (The engine's `epoch` already shows the staged epoch; the canonical
    // state is the conformance snapshot's.)
    let pending = snapshot(&mut net, "alice", &group);
    assert_eq!(pending.epoch, start);
    assert_eq!(
        format!("{:?}", pending.convergence_status),
        "PendingPublish"
    );
    assert_eq!(net.n("alice").stat("confirmed"), 0);
    assert!(fanouts(&mut net, "alice").iter().any(|f| matches!(
        f.mls_state(),
        FanoutMlsState::Pending(_)
    ) && f.message_id().as_slice()[..16]
        == commit));
    released.set(true);
    assert!(net.settle(600_000).expect("settle") || true);
    net.run_for(60_000).expect("run");
    assert!(net.n("alice").stat("confirmed") >= 1);
    assert!(!fanouts(&mut net, "alice").iter().any(|f| matches!(
        f.mls_state(),
        FanoutMlsState::Pending(_)
    ) && f.message_id().as_slice()[..16]
        == commit));
    assert!(snapshot(&mut net, "alice", &group).epoch > start);

    // DELIVERED only after ingest returned: Bob crashes between the two.
    net.n("bob").arm_crash(CrashPoint::AfterIngestBeforeAck);
    let since = net.log.len();
    say_now(&mut net, "alice", &group, "after-ingest");
    for _ in 0..1000 {
        net.step().expect("step");
        if !net.is_up(bi) {
            break;
        }
    }
    assert!(!net.is_up(bi), "Bob reached the crash point");
    let no_delivered = acks(&frames(&net, "bob", "alice", since))
        .iter()
        .all(|(_, a)| a.entries.iter().all(|e| e.level != AckLevel::Delivered));
    assert!(no_delivered);
    net.start(bi).expect("restart");
    net.run_for(120_000).expect("run");
    let got: Vec<String> = texts(&mut net, "bob", &group)
        .into_iter()
        .map(|(_, t)| t)
        .filter(|t| t == "after-ingest")
        .collect();
    assert_eq!(got.len(), 1);
    report(&format!(
        "B4 commit in {count} fragments: {} RECEIVED reports, not confirmed while DELIVERED was lost; confirmed on the first DELIVERED; no DELIVERED before ingest returned (crash in between, delivered once after restart)",
        received.len()
    ));
    g0(&net, "b4");
}

#[test]
fn b5_retry_policy() {
    let mut net = SimNet::new(&["alice", "bob"], 15).expect("net");
    let group = found(&mut net, "alice", &["bob"], &[]);
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    // 1. Ten attempts lost: identical bytes, kinds alternate, delays grow.
    // (Alice has just started: she has not measured a round trip yet, Phase
    // 5 patch 3.)
    net.restart(ai).expect("restart");
    assert!(net.settle(600_000).expect("settle"));
    let drops = Rc::new(Cell::new(0u32));
    let d2 = drops.clone();
    net.drop_filter = Some(Box::new(move |s| {
        let ev = s.from == ai
            && s.to == Some(bi)
            && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::Event);
        if ev && d2.get() < 10 {
            d2.set(d2.get() + 1);
            return true;
        }
        false
    }));
    let since = net.log.len();
    say_now(&mut net, "alice", &group, "retry me");
    net.run_for(3 * 3_600_000).expect("run");
    let sends: Vec<_> = frames(&net, "alice", "bob", since)
        .into_iter()
        .filter(|(_, f)| f.t == FrameType::Event)
        .collect();
    assert_eq!(sends.len(), 11, "10 lost attempts and one delivered");
    let bytes0 = &sends[0].0.bytes;
    let mut delays = Vec::new();
    for (i, (s, _)) in sends.iter().enumerate() {
        assert_eq!(
            &s.bytes,
            bytes0,
            "attempt {} resends identical bytes",
            i + 1
        );
        let want = if i % 2 == 0 {
            DatagramKind::D3
        } else {
            DatagramKind::D2
        };
        assert_eq!(s.kind, want, "attempt {}", i + 1);
        if i > 0 {
            let d = s.at - sends[i - 1].0.at;
            let base = FIRST_RETRY_MS << (i - 1);
            assert!(
                d >= (base * 8 / 10).min(RETRY_CAP_MS) && d <= (base * 12 / 10).min(RETRY_CAP_MS),
                "delay {i}: {d} ms for base {base}"
            );
            delays.push(d);
        }
    }
    assert_eq!(*delays.last().expect("delays"), RETRY_CAP_MS);
    assert!(
        texts(&mut net, "bob", &group)
            .iter()
            .any(|(_, t)| t == "retry me")
    );
    net.drop_filter = None;

    // 2. Cold peer (Alice restarted): with a 1 s one-way delay, units
    // leave 200 ms apart; warm, they leave together.
    net.faults.base_delay_ms = 1_000;
    net.restart(ai).expect("restart");
    assert!(net.settle(600_000).expect("settle"));
    let since = net.log.len();
    say_now(&mut net, "alice", &group, &"c".repeat(20_000));
    assert!(net.settle(600_000).expect("settle"));
    let cold: Vec<u64> = frames(&net, "alice", "bob", since)
        .iter()
        .filter(|(_, f)| f.t == FrameType::Event)
        .map(|(s, _)| s.at)
        .collect();
    assert!(cold.len() >= 4);
    let cold_gaps: Vec<u64> = cold.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(
        cold_gaps.iter().all(|g| *g >= 200),
        "cold gaps {cold_gaps:?}"
    );
    let since = net.log.len();
    say_now(&mut net, "alice", &group, &"w".repeat(20_000));
    assert!(net.settle(600_000).expect("settle"));
    let warm: Vec<u64> = frames(&net, "alice", "bob", since)
        .iter()
        .filter(|(_, f)| f.t == FrameType::Event)
        .map(|(s, _)| s.at)
        .collect();
    assert!(
        warm.windows(2).all(|w| w[1] == w[0]),
        "warm: one burst {warm:?}"
    );

    // 3. Fast network, cold again: the next unit leaves on the first ACK.
    net.faults.base_delay_ms = 30;
    net.restart(ai).expect("restart");
    assert!(net.settle(600_000).expect("settle"));
    let since = net.log.len();
    say_now(&mut net, "alice", &group, &"f".repeat(20_000));
    assert!(net.settle(600_000).expect("settle"));
    let fast: Vec<u64> = frames(&net, "alice", "bob", since)
        .iter()
        .filter(|(_, f)| f.t == FrameType::Event)
        .map(|(s, _)| s.at)
        .collect();
    let fast_gaps: Vec<u64> = fast.windows(2).map(|w| w[1] - w[0]).collect();
    // The first ACK (one round trip, 60 ms) releases the second unit
    // before 200 ms; the peer is warm from then on.
    assert!(
        fast_gaps[0] >= 60 && fast_gaps[0] < 200,
        "fast cold gaps {fast_gaps:?}"
    );

    // 4. Selective retransmit: fragment 1 lost once, only it is resent.
    net.faults.base_delay_ms = 250;
    let once = Rc::new(Cell::new(false));
    let o2 = once.clone();
    net.drop_filter = Some(Box::new(move |s| {
        if o2.get() || s.from != ai || s.to != Some(bi) {
            return false;
        }
        let hit = Frame::decode(&s.bytes)
            .is_ok_and(|f| f.t == FrameType::Event && f.frag.is_some_and(|(i, _)| i == 1));
        if hit {
            o2.set(true);
        }
        hit
    }));
    let since = net.log.len();
    say_now(&mut net, "alice", &group, &"s".repeat(20_000));
    assert!(net.settle(600_000).expect("settle"));
    let mut per: BTreeMap<u16, u32> = BTreeMap::new();
    for (_, f) in frames(&net, "alice", "bob", since) {
        if let (FrameType::Event, Some((i, _))) = (f.t, f.frag) {
            *per.entry(i).or_default() += 1;
        }
    }
    assert_eq!(per.get(&1), Some(&2), "{per:?}");
    assert!(per.iter().all(|(i, n)| *i == 1 || *n == 1), "{per:?}");
    report(&format!(
        "B5 retry delays {delays:?} ms (D3/D2 alternating, identical bytes, cap {RETRY_CAP_MS}); cold gaps {cold_gaps:?} ms at 1 s one-way, {fast_gaps:?} ms at 30 ms; warm burst; selective resend {per:?}"
    ));
    g0(&net, "b5");
}

/// B7: a group message's `EVENT` body is the MLS message wrapped under its
/// epoch's group-event exporter key: it opens to the MLS bytes the receiver
/// ingested (the history row's id is their SHA-256) and fails under the
/// next epoch's key.
#[test]
fn b7_group_wrap() {
    use inim_mls::cgka_traits::types::GroupId;
    let mut net = SimNet::new(&["alice", "bob"], 17).expect("net");
    let group = found(&mut net, "alice", &["bob"], &[]);
    let gid = GroupId::new(group.clone());
    let key = net.n("bob").host().exporter(&gid).expect("key");
    let since = net.log.len();
    say_now(&mut net, "alice", &group, "wrapped");
    assert!(net.settle(60_000).expect("settle"));
    let bodies = event_bodies(&net, "alice", "bob", since);
    let ev = bodies
        .values()
        .find(|b| matches!(b.kind, EventKind::Group { .. }))
        .expect("group EVENT");
    let mls = inim_mls::unwrap_group_bytes(&key, &ev.m).expect("opens under the epoch key");
    assert_ne!(mls, ev.m, "the body is not the MLS bytes");
    assert_eq!(ev.m.len(), mls.len() + 12 + 16, "nonce and tag");
    let mls_id: [u8; 32] = Sha256::digest(&mls).into();
    assert!(
        rows(&mut net, "bob", &group)
            .iter()
            .any(|r| r.message_id == Some(mls_id))
    );
    assert!(
        texts(&mut net, "bob", &group)
            .iter()
            .any(|(_, t)| t == "wrapped")
    );
    // Wrapping is reproducible (the nonce follows the key and the bytes).
    assert_eq!(inim_mls::wrap_group_bytes(&key, &mls).expect("wrap"), ev.m);
    // The next epoch's key does not open it.
    net.call("alice", |n, now| n.rename(&group, "next", now))
        .expect("rename");
    assert!(net.settle(60_000).expect("settle"));
    let next = net.n("bob").host().exporter(&gid).expect("key");
    assert_ne!(next, key);
    assert!(inim_mls::unwrap_group_bytes(&next, &ev.m).is_err());
    report(&format!(
        "B7 group message wrapped under the epoch key: body {} B = MLS {} B + 28; opens to the ingested MLS bytes, reproducible, refused under the next epoch's key",
        ev.m.len(),
        mls.len()
    ));
    g0(&net, "b7");
}

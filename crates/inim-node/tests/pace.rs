//! Phase 5 patch 3, the pace of delivery (rows PC of
//! docs/plans/p5-test-matrix.md; PC1, PC2 and PC3 are unit rows of the
//! crate).
#![cfg(feature = "sim")]
mod support;

use std::collections::BTreeMap;

use inim_node::sim::{Partition, Rng, Sent, SimNet};
use inim_node::{
    ENROLL_EAGER_MS, HELLO_RESET_MAX_MS, HELLO_RESET_MIN_MS, InviteOptions, KP_FETCH_ATTEMPTS,
    NodeEvent, RETRY_CAP_MS,
};
use inim_transport_api::{ActionKind, Role};
use inim_wire::{Frame, FrameType, HelloBody};
use support::*;

const SEC: u64 = 1_000;
const MIN: u64 = 60 * SEC;
const HOUR: u64 = 60 * MIN;

/// Seeds of a random row: `PACE_X` multiplies them.
fn seeds(n: u64) -> u64 {
    n * std::env::var("PACE_X")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

/// Alice and Bob in a group of the two, every datagram `one_way` ms under
/// way (and up to a quarter more).
fn pair(seed: u64, one_way: u64, loss: f64) -> (SimNet, Vec<u8>) {
    let mut net = SimNet::new(&["alice", "bob"], seed).expect("net");
    let g = found(&mut net, "alice", &["bob"], &["alice"]);
    net.faults.base_delay_ms = one_way;
    net.faults.jitter_ms = one_way / 4;
    net.faults.loss = loss;
    (net, g)
}

/// Datagrams of `who` to `to` from log index `since`: (with frames of the
/// kind `t`, others).
fn sent(net: &SimNet, who: &str, to: &str, since: usize, t: FrameType) -> (usize, usize) {
    let all = frames(net, who, to, since);
    let n = all.iter().filter(|(_, f)| f.t == t).count();
    (n, all.len() - n)
}

/// Each of `texts` stored exactly once at `who`; in the order they were
/// written.
fn once_each(net: &mut SimNet, who: &str, g: &[u8], want: &[String]) {
    let have: Vec<String> = texts(net, who, g)
        .into_iter()
        .map(|(_, t)| t)
        .filter(|t| want.contains(t))
        .collect();
    let mut n: BTreeMap<&String, usize> = BTreeMap::new();
    for t in &have {
        *n.entry(t).or_default() += 1;
    }
    for t in want {
        assert_eq!(n.get(t).copied().unwrap_or(0), 1, "{who}: {t}");
    }
}

/// Whether `text` is stored at `who`.
fn there(net: &mut SimNet, who: &str, g: &[u8], text: &str) -> bool {
    texts(net, who, g).iter().any(|(_, t)| t == text)
}

/// PC4 (R-5): twenty texts, one every ten seconds, over ways of 0.25 to 8 s:
/// hardly any goes out twice once the way is known. (Before: 20, 21, 40, 56
/// and 67 datagrams.)
#[test]
fn pc4_no_copies_on_a_slow_way() {
    let mut line = Vec::new();
    for (k, one_way) in [250, 1_000, 2_000, 4_000, 8_000].into_iter().enumerate() {
        let (mut net, g) = pair(53_040 + k as u64, one_way, 0.0);
        say_now(&mut net, "alice", &g, "the first");
        assert!(net.settle(HOUR).expect("settle"));
        let since = net.log.len();
        let want: Vec<String> = (0..20).map(|i| format!("text {i}")).collect();
        for t in &want {
            say_now(&mut net, "alice", &g, t);
            net.run_for(10 * SEC).expect("run");
        }
        assert!(net.settle(HOUR).expect("settle"));
        let (events, _) = sent(&net, "alice", "bob", since, FrameType::Event);
        let (acks, _) = sent(&net, "bob", "alice", since, FrameType::Ack);
        once_each(&mut net, "bob", &g, &want);
        line.push(format!(
            "{} s: {events} and {acks} ACKs",
            one_way as f64 / 1e3
        ));
        println!("PC4 {}", line.last().expect("one"));
        assert!((20..=24).contains(&events), "{one_way} ms: {events}");
        assert!(acks <= events, "{one_way} ms: {acks}");
    }
    report(&format!(
        "PC4 datagrams for 20 texts 10 s apart, by the time one way: {}",
        line.join("; ")
    ));
}

/// PC5: a contact comes back and gets what waited for it: 300 texts over a
/// way of 1.5 s, without loss and with one datagram in ten lost.
#[test]
fn pc5_catching_up() {
    let mut line = Vec::new();
    for (k, loss) in [0.0, 0.1].into_iter().enumerate() {
        let (mut net, g) = pair(53_050 + k as u64, 1_500, loss);
        let b = net.idx("bob");
        net.crash(b);
        let want: Vec<String> = (0..300).map(|i| format!("waited {i}")).collect();
        for t in &want {
            say_now(&mut net, "alice", &g, t);
        }
        net.run_for(10 * MIN).expect("run");
        let since = net.log.len();
        net.start(b).expect("start");
        // he says something, so that she knows at once
        say_now(&mut net, "bob", &g, "back");
        let t = net.now;
        assert!(net.settle(3 * HOUR).expect("settle"));
        let took = net.now - t;
        let (events, _) = sent(&net, "alice", "bob", since, FrameType::Event);
        let (acks, _) = sent(&net, "bob", "alice", since, FrameType::Ack);
        once_each(&mut net, "bob", &g, &want);
        line.push(format!(
            "loss {} %: {} s, {events} datagrams, {acks} ACKs",
            loss * 100.0,
            took / SEC
        ));
        println!("PC5 {}", line.last().expect("one"));
        let (most, datagrams) = if loss == 0.0 { (90, 330) } else { (240, 420) };
        assert!(took <= most * SEC, "{} s", took / SEC);
        assert!(events <= datagrams, "{events}");
        assert!(acks <= 200, "{acks}");
    }
    report(&format!(
        "PC5 300 texts to one who comes back, round trip 3 s: {}",
        line.join("; ")
    ));
}

/// PC6: on a way that answers within a fifth of a second the attempts of a
/// frame follow each other fast, but nothing is given up sooner than before:
/// a request for a KeyPackage that a contact who is there never answers
/// fails no sooner than six attempts take at the pace a link begins with.
#[test]
fn pc6_nothing_given_up_sooner() {
    let (mut net, g) = pair(53_060, 100, 0.0);
    for i in 0..5 {
        say_now(&mut net, "alice", &g, &format!("the way is known {i}"));
        net.run_for(5 * SEC).expect("run");
    }
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let bob = net.npub("bob");
    net.drop_filter = Some(Box::new(move |s| {
        s.from == ai
            && s.to == Some(bi)
            && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::KpFetch)
    }));
    net.events("alice");
    let since = net.log.len();
    let t = net.now;
    let op = net
        .call("alice", |n, now| n.fetch_key_package(bob, now))
        .expect("fetch");
    let mut failed = None;
    let mut i = 0;
    while failed.is_none() && net.now < t + HOUR {
        // Bob is there all the time
        say_now(&mut net, "bob", &g, &format!("here {i}"));
        i += 1;
        net.run_for(SEC).expect("run");
        failed = net.events("alice").into_iter().find_map(|e| match e {
            NodeEvent::OpFailed { op: o, reason } if o == op => Some((net.now - t, reason)),
            _ => None,
        });
    }
    let (after, reason) = failed.expect("it fails some time");
    let (tries, _) = sent(&net, "alice", "bob", since, FrameType::KpFetch);
    println!("PC6 {tries} attempts in {} s: {reason}", after / SEC);
    assert_eq!(reason, "kp_unavailable");
    assert!(after >= 151 * SEC, "{} s", after / SEC);
    assert!(
        (KP_FETCH_ATTEMPTS as usize..=20).contains(&tries),
        "{tries}"
    );
    report(&format!(
        "PC6 a KeyPackage never answered by a contact who is there: {tries} attempts, given up after {} s",
        after / SEC
    ));
}

fn opts(auto: bool) -> InviteOptions {
    InviteOptions {
        lifetime_s: 3_600,
        auto_accept: auto,
        name: None,
    }
}

/// Alice invites, Bob asks; the state of his request.
fn asked(net: &mut SimNet) -> [u8; 16] {
    let (id, uri) = net
        .call("alice", |n, now| n.create_invitation(&opts(false), now))
        .expect("invite");
    net.call("bob", |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use");
    id
}

fn state(net: &mut SimNet, id: &[u8; 16]) -> Option<String> {
    let a = net.npub("alice");
    if !net.is_up(net.idx("bob")) {
        return None;
    }
    net.n("bob").enrollment_state(id, &a).expect("state")
}

/// PC7 (the first expert's finding on the stand, WE rows): an enrollment
/// goes on at once after either side, or its router, started again, though
/// the other's router still holds the session of before.
#[test]
fn pc7_enrollment_over_restarts() {
    let mut line = Vec::new();
    for (k, how) in ["alice", "bob", "both", "alice's router", "bob's router"]
        .into_iter()
        .enumerate()
    {
        // before the yes, right after it
        for (j, yes_first) in [false, true].into_iter().enumerate() {
            let seed = 53_070 + 2 * k as u64 + j as u64;
            let mut net = SimNet::unpaired(&["alice", "bob"], seed).expect("net");
            net.stale_sessions = true;
            net.ns_limit = true;
            let bob = net.npub("bob");
            let id = asked(&mut net);
            assert!(run_until(&mut net, 5 * MIN, |n| {
                state(n, &id).as_deref() == Some("acknowledged")
            }));
            net.run_for(2 * SEC).expect("run");
            let yes = |net: &mut SimNet| {
                net.call("alice", |n, now| n.accept_request(&id, &bob, now))
                    .expect("accept");
            };
            if yes_first {
                yes(&mut net);
                // the answer is on its way
                net.run_for(700).expect("run");
            }
            let (ai, bi) = (net.idx("alice"), net.idx("bob"));
            match how {
                "alice" => net.restart(ai).expect("restart"),
                "bob" => net.restart(bi).expect("restart"),
                "both" => {
                    net.restart(ai).expect("restart");
                    net.restart(bi).expect("restart");
                }
                "alice's router" => net.bounce("alice").expect("bounce"),
                _ => net.bounce("bob").expect("bounce"),
            }
            let (t, since) = (net.now, net.log.len());
            if !yes_first {
                net.run_for(10 * SEC).expect("run");
                // who waits for a decision is not told that she started
                let (hellos, _) = sent(&net, "alice", "bob", since, FrameType::Hello);
                assert_eq!(hellos, 0, "{how}");
                yes(&mut net);
            }
            assert!(
                meet(&mut net, 15 * MIN, "alice", "bob"),
                "{how}, {yes_first}"
            );
            let took = (net.now - t) / SEC;
            line.push(format!(
                "{how} {} the yes: {took} s",
                if yes_first { "after" } else { "before" }
            ));
            println!(
                "PC7 {} (stale {})",
                line.last().expect("one"),
                net.stale_dropped
            );
            assert!(took <= 45, "{how}, {yes_first}: {took} s");
            talk(&mut net, "alice", "bob", "PC7");
            assert!(net.refusals.is_empty(), "{:?}", net.refusals);
        }
    }

    // A stranger's HELLO at an enrollment Destination: not a word, no reset.
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 53_081).expect("net");
    let id = asked(&mut net);
    assert!(run_until(&mut net, 5 * MIN, |n| {
        state(n, &id).as_deref() == Some("acknowledged")
    }));
    net.run_for(MIN).expect("run");
    let (eid, _) = net.session_of("alice", Role::Enrollment).expect("open");
    let a = net.idx("alice");
    let (carol, bob_lane) = (lane_dest(&net, "carol"), lane_dest(&net, "bob"));
    let (n0, r0) = (net.log.len(), net.n("alice").stat("hello_reset"));
    net.inject_at(a, eid, carol, &hello([9; 16]))
        .expect("inject");
    net.run_for(MIN).expect("run");
    assert_eq!(net.n("alice").stat("hello_reset"), r0);
    assert_eq!(net.log[n0..].iter().filter(|s| s.from == a).count(), 0);
    // Bob's is taken, and answered
    net.inject_at(a, eid, bob_lane, &hello([8; 16]))
        .expect("inject");
    net.run_for(MIN).expect("run");
    assert_eq!(net.n("alice").stat("hello_reset"), r0 + 1);
    assert_eq!(net.log[n0..].iter().filter(|s| s.from == a).count(), 1);
    report(&format!(
        "PC7 an enrollment goes on after a restart, sessions of before still held: {}; a stranger's HELLO at the enrollment Destination gets no word",
        line.join("; ")
    ));
}

fn hello(id: [u8; 16]) -> Vec<u8> {
    let body = HelloBody {
        versions: vec![1],
        features: Vec::new(),
        max_frame: 6_571,
    };
    Frame::new(FrameType::Hello, id, body.encode().expect("body"))
        .encode()
        .expect("frame")
}

fn lane_dest(net: &SimNet, who: &str) -> [u8; 32] {
    let (_, s) = net
        .sessions(who)
        .iter()
        .find(|(_, s)| matches!(s.role, Role::Lane { .. }))
        .expect("a lane");
    s.hash
}

/// PC8 (p4-results D3, findings 9 and 12): a contact that says `HELLO` without end
/// resets ever more seldom; after an hour of rest the first is taken at once
/// again. Texts pass all the while.
#[test]
fn pc8_resets_ever_more_seldom() {
    let mut net = SimNet::unpaired(&["alice", "bob"], 53_090).expect("net");
    let id = asked(&mut net);
    let bob = net.npub("bob");
    assert!(run_until(&mut net, 5 * MIN, |n| {
        state(n, &id).as_deref() == Some("acknowledged")
    }));
    net.call("alice", |n, now| n.accept_request(&id, &bob, now))
        .expect("accept");
    assert!(meet(&mut net, 15 * MIN, "alice", "bob"));
    net.run_for(2 * HOUR).expect("run");
    let g = groups_with(&mut net, "alice", "bob")[0].clone();
    let a = net.idx("alice");
    let lane = net.n("alice").lane_of(&bob).expect("lane");
    let from = lane_dest(&net, "bob");
    let mut no = 0u32;
    let mut say_hello = |net: &mut SimNet| {
        no += 1;
        let mut f = [7u8; 16];
        f[..4].copy_from_slice(&no.to_be_bytes());
        net.inject_at(a, lane, from, &hello(f)).expect("inject");
    };
    let clears = |net: &SimNet, since: u64| -> Vec<u64> {
        net.actions
            .iter()
            .filter(|x| {
                x.at >= since
                    && x.node == a
                    && x.id == lane
                    && x.kind == ActionKind::A6
                    && x.remote == Some(from)
            })
            .map(|x| x.at)
            .collect()
    };
    let t = net.now;
    while net.now < t + 40 * MIN {
        say_hello(&mut net);
        net.run_for(SEC).expect("run");
    }
    let at = clears(&net, t);
    let gaps: Vec<u64> = at.windows(2).map(|w| w[1] - w[0]).collect();
    println!("PC8 resets at {at:?}, gaps {gaps:?}");
    let mut least = HELLO_RESET_MIN_MS;
    for g in &gaps {
        assert!((least..least + 2 * SEC).contains(g), "{gaps:?}");
        least = (2 * least).min(HELLO_RESET_MAX_MS);
    }
    assert!((8..=14).contains(&at.len()), "{}", at.len());
    say_now(&mut net, "alice", &g, "still here");
    say_now(&mut net, "bob", &g, "me too");
    assert!(net.settle(HOUR).expect("settle"));
    once_each(&mut net, "bob", &g, &["still here".to_owned()]);
    once_each(&mut net, "alice", &g, &["me too".to_owned()]);
    // an hour of rest
    net.run_for(HOUR + MIN).expect("run");
    let t = net.now;
    for _ in 0..8 {
        say_hello(&mut net);
        net.run_for(SEC).expect("run");
    }
    let again = clears(&net, t);
    assert_eq!(again.len(), 2, "{again:?}");
    report(&format!(
        "PC8 a HELLO every second for 40 min: {} resets, {} s apart; after an hour of rest at once again",
        at.len(),
        gaps.iter()
            .map(|g| (g / SEC).to_string())
            .collect::<Vec<_>>()
            .join(", ")
    ));
}

/// PC10 (the first expert's finding on the real network, RN8): the datagrams
/// of an enrollment are lost for a while, the request's or the answer's: it
/// goes on within a minute of the way's return, not minutes later; after half
/// an hour it is asked as seldom as everything else.
#[test]
fn pc10_enrollment_over_a_broken_way() {
    let mut line = Vec::new();
    for (k, answer) in [false, true].into_iter().enumerate() {
        for (j, broken) in [2, 7, 14, 28].into_iter().enumerate() {
            let seed = 53_100 + 10 * k as u64 + j as u64;
            let mut net = SimNet::unpaired(&["alice", "bob"], seed).expect("net");
            net.faults.base_delay_ms = 500;
            let bob = net.npub("bob");
            let (ai, bi) = (net.idx("alice"), net.idx("bob"));
            let from = if answer { ai } else { bi };
            let id = if answer {
                let id = asked(&mut net);
                assert!(run_until(&mut net, 5 * MIN, |n| {
                    state(n, &id).as_deref() == Some("acknowledged")
                }));
                net.drop_filter = Some(Box::new(move |s: &Sent| s.from == from));
                net.call("alice", |n, now| n.accept_request(&id, &bob, now))
                    .expect("accept");
                id
            } else {
                net.drop_filter = Some(Box::new(move |s: &Sent| s.from == from));
                asked(&mut net)
            };
            let since = net.log.len();
            net.run_for(broken * MIN).expect("run");
            let (whom, kind) = if answer {
                ("alice", FrameType::EnrollResp)
            } else {
                ("bob", FrameType::EnrollReq)
            };
            let tries = net.log[since..]
                .iter()
                .filter(|s| s.from == from)
                .filter(|s| Frame::decode(&s.bytes).is_ok_and(|f| f.t == kind))
                .count();
            net.drop_filter = None;
            let t = net.now;
            assert!(
                run_until(&mut net, 15 * MIN, |n| if answer {
                    state(n, &id).as_deref() == Some("established")
                } else {
                    state(n, &id).as_deref() == Some("acknowledged")
                }),
                "{whom}, {broken} min"
            );
            let took = (net.now - t) / SEC;
            line.push(format!(
                "{} {broken} min: {took} s ({tries} sent)",
                if answer { "answer" } else { "request" }
            ));
            println!("PC10 {}", line.last().expect("one"));
            assert!(took <= 65, "{whom}, {broken} min: {took} s");
            assert!(
                tries <= 6 + broken as usize,
                "{whom}, {broken} min: {tries}"
            );
            if !answer {
                net.call("alice", |n, now| n.accept_request(&id, &bob, now))
                    .expect("accept");
            }
            assert!(meet(&mut net, 5 * MIN, "alice", "bob"));
        }
    }

    // Nobody there for a day: half an hour once a minute, then seldom.
    let mut net = SimNet::unpaired(&["alice", "bob"], 53_120).expect("net");
    let bi = net.idx("bob");
    net.drop_filter = Some(Box::new(move |s: &Sent| s.from == bi));
    let long = InviteOptions {
        lifetime_s: 2 * 86_400,
        ..opts(false)
    };
    let (_, uri) = net
        .call("alice", |n, now| n.create_invitation(&long, now))
        .expect("invite");
    net.call("bob", |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use");
    net.run_for(24 * HOUR).expect("run");
    let at: Vec<u64> = net
        .log
        .iter()
        .filter(|s| s.from == bi)
        .filter(|s| Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::EnrollReq))
        .map(|s| s.at)
        .collect();
    let first = at[0];
    let young = at.iter().filter(|t| **t < first + ENROLL_EAGER_MS).count();
    let gaps: Vec<u64> = at
        .windows(2)
        .filter(|w| w[0] >= first + ENROLL_EAGER_MS)
        .map(|w| w[1] - w[0])
        .collect();
    println!(
        "PC10 a day: {} requests, {young} in the first half hour",
        at.len()
    );
    assert!(young <= 36, "{young}");
    assert!(gaps.iter().all(|g| *g >= RETRY_CAP_MS * 3 / 4), "{gaps:?}");
    report(&format!(
        "PC10 an enrollment whose datagrams were lost for a while, the time it took after that: {}; nobody there: {young} requests in the first half hour, {} in a day",
        line.join("; "),
        at.len()
    ));
}

/// PC11 (asked for by the first expert, for the real network): what the
/// application reads of the way agrees with what the way was: the round trip,
/// and the share of datagrams lost, there or back. While the contact is away
/// neither moves; once it is no contact, it is not in the list.
#[test]
fn pc11_the_ways_as_they_were() {
    let mut line = Vec::new();
    for (k, loss) in [0.0, 0.1].into_iter().enumerate() {
        let (mut net, g) = pair(53_140 + k as u64, 600, loss);
        let bob = net.npub("bob");
        let way = |net: &mut SimNet| {
            let v = net.n("alice").ways_reader().read();
            assert!(v.len() <= 1, "{v:?}");
            v.into_iter().find(|w| w.npub == bob)
        };
        let since = net.log.len();
        let before = way(&mut net).expect("a way");
        for i in 0..400 {
            say_now(&mut net, "alice", &g, &format!("text {i}"));
            net.run_for(5 * SEC).expect("run");
        }
        assert!(net.settle(HOUR).expect("settle"));
        let w = way(&mut net).expect("a way");
        let (events, _) = sent(&net, "alice", "bob", since, FrameType::Event);
        let units = w.sent - before.sent;
        let lost = (w.again - before.again).saturating_sub(w.twice - before.twice);
        let share = lost as f64 / units as f64;
        println!("PC11 {loss}: {events} sent, {lost} lost, {w:?}");
        assert_eq!(units, events as u64);
        // 600 to 750 ms each way, and up to 200 until the answer leaves
        let (half, most) = (w.half_ms.expect("half"), w.most_ms.expect("most"));
        assert!((1_200..=1_700).contains(&half), "{half}");
        assert!(half <= most && most <= 1_700, "{most}");
        assert!(w.longest_ms >= w.most_ms);
        // a datagram counts as lost if it or its answer was: 0.19 of them,
        // less those answered by the next ACK
        if loss == 0.0 {
            assert_eq!(lost, 0);
        } else {
            assert!((0.06..=0.25).contains(&share), "{share}");
        }
        line.push(format!(
            "{} % lost each way: half {half} ms, 95 of 100 {most} ms, {:.0} % lost",
            loss * 100.0,
            share * 100.0
        ));

        let b = net.idx("bob");
        net.crash(b);
        say_now(&mut net, "alice", &g, "nobody there");
        net.run_for(5 * HOUR).expect("run");
        let gone = way(&mut net).expect("a way");
        assert_eq!((gone.sent, gone.again), (w.sent, w.again));
        assert!(gone.asked > w.asked + 20, "{gone:?}");
    }

    let mut net = SimNet::unpaired(&["alice", "bob"], 53_142).expect("net");
    let id = asked(&mut net);
    let bob = net.npub("bob");
    assert!(run_until(&mut net, 5 * MIN, |n| {
        state(n, &id).as_deref() == Some("acknowledged")
    }));
    net.call("alice", |n, now| n.accept_request(&id, &bob, now))
        .expect("accept");
    assert!(meet(&mut net, 15 * MIN, "alice", "bob"));
    talk(&mut net, "alice", "bob", "PC11");
    assert_eq!(net.n("alice").ways_reader().read().len(), 1);
    net.call("alice", |n, now| n.revoke_contact(&bob, now))
        .expect("revoke");
    net.run_for(HOUR).expect("run");
    assert_eq!(net.n("alice").ways_reader().read(), []);

    report(&format!(
        "PC11 the ways as the application reads them, 600 to 750 ms one way: {}",
        line.join("; ")
    ));
}

/// PC12 (the first expert's row HD2): both nodes run on while the way between
/// them is gone for 5, 10 or 30 minutes, and neither is told when it is back.
/// A text each way, written at some time meanwhile, is there a minute later.
#[test]
fn pc12_the_way_is_back() {
    let mut line = Vec::new();
    for (k, gone) in [5, 10, 30].into_iter().enumerate() {
        let mut took = Vec::new();
        for j in 0..seeds(12) {
            let (mut net, g) = pair(53_150 + 100 * k as u64 + j, 25, 0.0);
            for i in 0..5 {
                say_now(&mut net, "alice", &g, &format!("a{i}"));
                say_now(&mut net, "bob", &g, &format!("b{i}"));
                net.run_for(3 * SEC).expect("run");
            }
            assert!(net.settle(HOUR).expect("settle"));
            let t = net.now + gone * MIN;
            net.partitions.push(Partition {
                from_ms: net.now,
                until_ms: t,
                side: [net.idx("alice")].into_iter().collect(),
            });
            net.run_for(j % 5 * 30 * SEC).expect("run");
            let texts = [("alice", "bob", "from her"), ("bob", "alice", "from him")];
            for (from, _, text) in texts {
                say_now(&mut net, from, &g, text);
            }
            net.run_until(t).expect("run");
            while texts
                .iter()
                .any(|(_, to, text)| !there(&mut net, to, &g, text))
            {
                net.run_for(500).expect("run");
                assert!(net.now < t + HOUR, "{gone} min, {j}");
            }
            took.push((net.now - t) / SEC);
            for (_, to, text) in texts {
                once_each(&mut net, to, &g, &[text.to_owned()]);
            }
        }
        took.sort_unstable();
        let (half, most) = (took[took.len() / 2], took[took.len() - 1]);
        println!("PC12 {gone} min: {took:?}");
        assert!(most <= 62, "{gone} min: {took:?}");
        line.push(format!("{gone} min: half {half} s, longest {most} s"));
    }
    report(&format!(
        "PC12 a text each way after the way between two running nodes was gone: {}",
        line.join("; ")
    ));
}

/// PC13 (P5.5): this device is in another network and is told so. Its
/// contacts were taken to be away for a minute to a day; those something
/// waits for are reached at once, and nobody else hears a word.
#[test]
fn pc13_another_network() {
    let names = ["alice", "b1", "b2", "b3", "b4", "b5", "b6", "b7", "idle"];
    let gone = [1, 4, 15, 40, 3 * 60, 9 * 60, 23 * 60];
    let mut line = Vec::new();
    for told in [true, false] {
        let mut net = SimNet::new(&names, 53_190).expect("net");
        let groups: Vec<Vec<u8>> = names[1..]
            .iter()
            .map(|n| found(&mut net, "alice", &[n], &["alice"]))
            .collect();
        net.faults.base_delay_ms = 500;
        net.faults.jitter_ms = 200;
        for (g, n) in groups.iter().zip(&names[1..]) {
            say_now(&mut net, "alice", g, "before");
            say_now(&mut net, n, g, "before");
        }
        assert!(net.settle(HOUR).expect("settle"));
        // the way to each ends at its time
        let back = net.now + 24 * HOUR;
        let cut = std::rc::Rc::new(std::cell::RefCell::new(std::collections::BTreeSet::new()));
        let c = cut.clone();
        net.drop_filter = Some(Box::new(move |s: &Sent| {
            c.borrow().contains(&s.from) || s.to.is_some_and(|t| c.borrow().contains(&t))
        }));
        for (k, min) in gone.iter().enumerate().rev() {
            net.run_until(back - min * MIN).expect("run");
            cut.borrow_mut().insert(k + 1);
            say_now(&mut net, "alice", &groups[k], "on the way");
        }
        net.run_until(back).expect("run");
        // another network: the ways are there again
        cut.borrow_mut().clear();
        let since = net.log.len();
        if told {
            net.call("alice", |n, now| n.network_changed(now))
                .expect("network_changed");
        }
        let mut took = Vec::new();
        for (k, g) in groups[..gone.len()].iter().enumerate() {
            let who = names[k + 1];
            assert!(
                run_until(&mut net, 26 * HOUR, |n| there(n, who, g, "on the way")),
                "{who}"
            );
            took.push((net.now - back) as f64 / 1_000.0);
        }
        net.run_for(MIN).expect("run");
        for (k, g) in groups[..gone.len()].iter().enumerate() {
            once_each(&mut net, names[k + 1], g, &["on the way".to_owned()]);
        }
        let last = took.iter().copied().fold(0.0, f64::max);
        println!("PC13 told {told}: {took:?}");
        if told {
            assert!(last <= 10.0, "{took:?}");
            assert_eq!(
                frames(&net, "alice", "idle", since).len(),
                0,
                "a word to the idle one"
            );
        } else {
            assert!(last > 30.0, "{took:?}");
        }
        line.push(format!(
            "{} {last:.1} s",
            if told {
                "told of it: the last one after"
            } else {
                "not told: after"
            }
        ));
    }
    report(&format!(
        "PC13 the way out is another one, seven contacts taken to be away for 1 min to 23 h with a text for each, {}; a contact nothing waited for heard nothing",
        line.join("; ")
    ));
}

/// PC9: random histories on ways that change: the delay (50 ms to 6 s one
/// way), its spread and the loss (up to 30 %) are drawn anew every few
/// minutes, nodes start again, texts of all lengths. In the end each text is
/// stored once at each of the others, and nobody sent without measure.
#[test]
fn pc9_random_ways() {
    let one: Option<u64> = std::env::var("PACE_SEED").ok().and_then(|v| v.parse().ok());
    let runs: Vec<u64> = one.map_or_else(|| (0..seeds(6)).collect(), |s| vec![s]);
    let (mut messages, mut events, mut acks, mut longest) = (0usize, 0, 0, 0);
    for seed in &runs {
        let mut r = Rng::new(0x5053_0009 ^ seed.wrapping_mul(0x9e37_79b9));
        let names = ["alice", "bob", "carol"];
        let mut net = SimNet::new(&names, 53_900 + seed).expect("net");
        let g = found(&mut net, "alice", &["bob", "carol"], &["alice"]);
        let since = net.log.len();
        let mut said: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for step in 0..60u32 {
            if step.is_multiple_of(6) {
                net.faults.base_delay_ms = 50 + (r.unit().powi(2) * 6_000.0) as u64;
                net.faults.jitter_ms = net.faults.base_delay_ms * r.below(100) / 100;
                net.faults.loss = r.unit() * 0.3;
                net.faults.dup = r.unit() * 0.05;
            }
            let who = names[r.below(3) as usize];
            match r.below(20) {
                0 => {
                    let i = net.idx(who);
                    net.restart(i).expect("restart");
                }
                n => {
                    let len = if n == 1 {
                        30_000
                    } else {
                        10 + r.below(300) as usize
                    };
                    let many = if n == 2 { 30 } else { 1 };
                    for k in 0..many {
                        let t = format!("{step} {k} {}", "x".repeat(len));
                        say_now(&mut net, who, &g, &t);
                        said.entry(who).or_default().push(t);
                    }
                }
            }
            net.run_for(r.below(40_000)).expect("run");
        }
        let t = net.now;
        assert!(net.settle(12 * HOUR).expect("settle"), "seed {seed}");
        longest = longest.max((net.now - t) / SEC);
        for (who, want) in &said {
            messages += want.len();
            for other in names.iter().filter(|n| *n != who) {
                once_each(&mut net, other, &g, want);
            }
        }
        for a in names {
            for b in names.iter().filter(|b| **b != a) {
                events += sent(&net, a, b, since, FrameType::Event).0;
                acks += sent(&net, a, b, since, FrameType::Ack).0;
            }
        }
    }
    println!("PC9 {messages} messages, {events} EVENT datagrams, {acks} ACKs, longest {longest} s");
    report(&format!(
        "PC9 {} random histories: {messages} messages to two others each, {events} datagrams, {acks} ACKs; the last known {longest} s after the end at most",
        runs.len()
    ));
}

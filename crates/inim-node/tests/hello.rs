//! Phase 4 WP4 patch D3: `HELLO` when a lane opens and the reset it brings
//! at the peer, on the simulated network, through ADR-025's actions and
//! events only. Rows HL1 … HL3 of docs/plans/p4-test-matrix.md (ADR-005
//! "Implementation notes (patch D3)"); no register row closes here.
//!
//! They run with routers that take one New Session per 200 ms at a
//! Destination (`ns_limit`).
//!
//! HL1: after a start and after a restart of the router (`bounce`), each
//! lane, when it opens, sends one `HELLO` to each contact placed in it, one
//! every 250 ms for the node; its first E3 sends another to those not heard
//! on it since (Phase 5 patch P5.5; until then there was only that one).
//! HL2: a contact's `HELLO` brings A6 and A5 for its lane, then its `ACK`,
//! then every frame waiting for it, one unit per 250 ms; at most one reset
//! in 5 s (a `HELLO` within them is not answered, its retry after them
//! resets; a retry of the `HELLO` that reset is only acknowledged); a
//! reset's answers are never a revocation's.
//! HL3: with routers that keep a stale ECIES session (`stale_sessions`), the
//! text sent while the peer was away arrives within a minute of its lane's
//! E3, and not at all without its `HELLO`.
//! HL4: every datagram to a contact that has not answered leaves 250 ms
//! after the previous one, the `HELLO` first; a `HELLO` lost is sent again
//! with the frame layer's delays until it is acknowledged or its contact
//! is heard, at most five times; after a restart of its router a running
//! node sends a contact the `HELLO` first.
//! HL5, HL6 (docs/plans/p5-test-matrix.md, "P5.5"): a lane that is not open;
//! what the `HELLO` at its opening is worth.
mod support;

use inim_node::sim::{Sent, SimNet};
use inim_node::{
    COLD_GAP_MS, DeliveryState, FIRST_RETRY_MS, HELLO_ATTEMPTS, HELLO_GAP_MS, HELLO_RESET_MIN_MS,
    InviteOptions, Npub, RevocationState,
};
use inim_transport_api::{Action, ActionKind, Event, Kind, LocalId, Role};
use inim_wire::{AckBody, AckLevel, FRAME_SIZE, Frame, FrameType, HelloBody};
use support::*;

// ------------------------------------------------------------- helpers

fn opts() -> InviteOptions {
    InviteOptions {
        lifetime_s: 600,
        auto_accept: true,
        name: None,
    }
}

fn run_until(net: &mut SimNet, max_ms: u64, mut pred: impl FnMut(&mut SimNet) -> bool) -> bool {
    let until = net.now + max_ms;
    loop {
        if pred(net) {
            return true;
        }
        match net.next_event() {
            Some(t) if t <= until => {
                net.step().expect("step");
            }
            _ => return pred(net),
        }
    }
}

fn established(net: &mut SimNet, inviter: &str, invitee: &str, id: &[u8; 16]) -> bool {
    let (a, b) = (net.npub(inviter), net.npub(invitee));
    if !net.is_up(net.idx(inviter)) || !net.is_up(net.idx(invitee)) {
        return false;
    }
    let s1 = net.n(invitee).enrollment_state(id, &a).expect("state");
    let s2 = net
        .n(inviter)
        .db()
        .claim(id, &b)
        .expect("claim")
        .map(|c| c.state);
    s1.as_deref() == Some("established") && s2.as_deref() == Some("established")
}

/// A one-time invitation, then the rotation (C1) complete.
fn enroll(net: &mut SimNet, inviter: &str, invitee: &str) {
    let (id, uri) = net
        .call(inviter, |n, now| n.create_invitation(&opts(), now))
        .expect("create_invitation");
    net.call(invitee, |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use_invitation");
    assert!(
        run_until(net, 300_000, |n| established(n, inviter, invitee, &id)
            && rotated(n, inviter, invitee)),
        "{inviter} → {invitee} not established and rotated"
    );
}

fn one_to_one(net: &mut SimNet, a: &str, b: &str) -> Vec<u8> {
    let bn = net.npub(b);
    net.n(a)
        .group_of_two_for_test(&bn)
        .expect("groups")
        .expect("a 1:1 group")
}

fn has_text(net: &mut SimNet, who: &str, g: &[u8], text: &str) -> usize {
    if !net.is_up(net.idx(who)) {
        return 0;
    }
    texts(net, who, g).iter().filter(|(_, t)| t == text).count()
}

/// One message each way in the 1:1 group of `a` and `b`, delivered once.
fn talk(net: &mut SimNet, a: &str, b: &str, tag: &str) {
    let g = one_to_one(net, a, b);
    let ta = format!("{tag}: {a} to {b}");
    let tb = format!("{tag}: {b} to {a}");
    say_now(net, a, &g, &ta);
    say_now(net, b, &g, &tb);
    assert!(
        run_until(net, 600_000, |n| has_text(n, b, &g, &ta) > 0
            && has_text(n, a, &g, &tb) > 0),
        "{tag}: messages not delivered"
    );
    assert_eq!(has_text(net, b, &g, &ta), 1, "{tag}");
    assert_eq!(has_text(net, a, &g, &tb), 1, "{tag}");
}

fn lane(net: &SimNet, who: &str, n: u8) -> (LocalId, [u8; 32]) {
    let (id, s) = net.session_of(who, Role::Lane { n }).expect("lane");
    (id, s.hash)
}

/// A `HELLO` in the log: (time, sender, receiver, sender's local
/// Destination, body, frame id).
type HelloSent = (u64, usize, usize, LocalId, HelloBody, [u8; 16]);

/// The `HELLO`s in the log from `s0` on (each attempt).
fn hellos(net: &SimNet, s0: usize) -> Vec<HelloSent> {
    net.log[s0..]
        .iter()
        .filter_map(|s: &Sent| {
            let f = Frame::decode(&s.bytes).ok()?;
            if f.t != FrameType::Hello {
                return None;
            }
            let b = HelloBody::decode(&f.body).ok()?;
            Some((s.at, s.from, s.to?, s.local_from, b, f.id))
        })
        .collect()
}

/// The first E3 of `who`'s `id` at or after `t`.
fn e3_after(net: &SimNet, who: &str, id: LocalId, t: u64) -> Option<u64> {
    let i = net.idx(who);
    net.publications
        .iter()
        .find(|p| p.node == i && p.id == id && p.at >= t)
        .map(|p| p.at)
}

fn hello_bytes(id: u8) -> Vec<u8> {
    let b = HelloBody {
        versions: vec![1],
        features: Vec::new(),
        max_frame: FRAME_SIZE as u64,
    }
    .encode()
    .expect("hello");
    Frame::new(FrameType::Hello, [id; 16], b)
        .encode()
        .expect("frame")
}

/// A datagram of `from`'s lane arriving at `to`'s lane `id`, handed to
/// `to`'s node without collecting its actions.
fn hello_event(id: LocalId, from: [u8; 32], frame: u8) -> Event {
    Event::Datagram {
        id,
        from,
        kind: Kind::D3,
        bytes: hello_bytes(frame),
    }
}

/// The datagrams from node `a` to node `b` in the log from `s0` on: (time,
/// frame).
fn datagrams(net: &SimNet, s0: usize, a: usize, b: usize) -> Vec<(u64, Frame)> {
    net.log[s0..]
        .iter()
        .filter(|s| s.from == a && s.to == Some(b))
        .filter_map(|s| Frame::decode(&s.bytes).ok().map(|f| (s.at, f)))
        .collect()
}

/// The frame ids that `a`'s `ACK`s to `b` from `s0` on name RECEIVED.
fn acked(net: &SimNet, s0: usize, a: usize, b: usize) -> Vec<[u8; 16]> {
    datagrams(net, s0, a, b)
        .into_iter()
        .filter(|(_, f)| f.t == FrameType::Ack)
        .flat_map(|(_, f)| AckBody::decode(&f.body).expect("ack").entries)
        .filter(|e| e.level == AckLevel::Received)
        .map(|e| e.id)
        .collect()
}

/// When `b` first heard from `a` at or after `t0` (a datagram of `a`'s
/// handed to `b`).
fn first_heard(net: &SimNet, a: usize, b: usize, t0: u64) -> Option<u64> {
    net.delivered
        .iter()
        .find(|d| d.1 == a && d.2 == b && d.0 >= t0)
        .map(|d| d.0)
}

/// `a`'s datagrams to `b` sent from `t0` on before `a` first heard from `b`
/// after `t0` (while `b` is cold to `a`).
fn cold_sends(net: &SimNet, s0: usize, a: usize, b: usize, t0: u64) -> Vec<(u64, Frame)> {
    let heard = first_heard(net, b, a, t0).unwrap_or(u64::MAX);
    datagrams(net, s0, a, b)
        .into_iter()
        .filter(|(t, _)| *t >= t0 && *t < heard)
        .collect()
}

/// The gaps between [`cold_sends`].
fn cold_gaps(net: &SimNet, s0: usize, a: usize, b: usize, t0: u64) -> Vec<u64> {
    let at: Vec<u64> = cold_sends(net, s0, a, b, t0)
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    at.windows(2).map(|w| w[1] - w[0]).collect()
}

/// The actions of node `i` on Destination `id` naming `remote`, from `a0`.
fn actions_for(
    net: &SimNet,
    a0: usize,
    i: usize,
    id: LocalId,
    remote: [u8; 32],
) -> Vec<(usize, u64, ActionKind, Option<[u8; 32]>)> {
    net.actions[a0..]
        .iter()
        .enumerate()
        .filter(|(_, a)| a.node == i && a.id == id && a.remote == Some(remote))
        .map(|(k, a)| (a0 + k, a.at, a.kind, a.cred))
        .collect()
}

fn quiet_but(net: &SimNet, e8: usize, what: &str) {
    assert_eq!(net.refusals.len(), e8, "{what}: E8 {:?}", net.refusals);
    assert_eq!(net.status5, 0, "{what}: E2");
    assert_eq!(net.mismatches, 0, "{what}: E6");
}

// ------------------------------------------------------------------ HL1

#[test]
fn hl1_hello_after_a_start() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol", "dave", "erin"], 601).expect("net");
    net.ns_limit = true;
    net.set_lane_keys("alice", 2).expect("lane keys");
    for p in ["bob", "carol", "dave", "erin"] {
        enroll(&mut net, "alice", p);
    }
    let (l1, _) = lane(&net, "alice", 1);
    let (l2, _) = lane(&net, "alice", 2);
    let (bn, cn, dn, en) = (
        net.npub("bob"),
        net.npub("carol"),
        net.npub("dave"),
        net.npub("erin"),
    );
    assert_eq!(net.n("alice").lane_of(&bn), Some(l1));
    assert_eq!(net.n("alice").lane_of(&cn), Some(l1));
    assert_eq!(net.n("alice").lane_of(&dn), Some(l2));
    assert_eq!(net.n("alice").lane_of(&en), Some(l2));
    net.call("alice", |n, now| n.revoke_contact(&en, now))
        .expect("revoke");
    assert!(run_until(&mut net, 300_000, |n| n
        .n("alice")
        .revocation_status(&en)
        .expect("status")
        .is_some_and(|s| s.state == RevocationState::RouterConfirmed)));
    // (c) lane 2 opened for a placement, Erin's revocation's E3: no HELLO
    let before = net.n("alice").stat("hello_sent");
    assert_eq!(before, 0, "no HELLO before a start or an E5 down");
    let (ai, bi, ci, di, ei) = (
        net.idx("alice"),
        net.idx("bob"),
        net.idx("carol"),
        net.idx("dave"),
        net.idx("erin"),
    );
    let expect = |h: &[HelloSent], tag: &str| {
        let from_alice: Vec<_> = h.iter().filter(|x| x.1 == ai).collect();
        // each frame id once, at its first attempt (a retry reuses the id)
        let mut first: Vec<&HelloSent> = Vec::new();
        for x in &from_alice {
            if !first.iter().any(|f| f.5 == x.5) {
                first.push(x);
            }
        }
        for (peer, l) in [(bi, l1), (ci, l1), (di, l2)] {
            let n = first.iter().filter(|x| x.2 == peer && x.3 == l).count();
            assert_eq!(n, 1, "{tag}: one HELLO to node {peer} from lane {l}");
        }
        assert!(
            !from_alice.iter().any(|x| x.2 == ei),
            "{tag}: none to the revoked Erin"
        );
        assert_eq!(first.len(), 3, "{tag}: {from_alice:?}");
        let mut at: Vec<u64> = first.iter().map(|x| x.0).collect();
        at.sort_unstable();
        for w in at.windows(2) {
            assert!(w[1] - w[0] >= HELLO_GAP_MS, "{tag}: gap {at:?}");
        }
        for x in &first {
            assert_eq!(x.4.versions, vec![1]);
            assert!(x.4.features.is_empty());
            assert_eq!(x.4.max_frame, FRAME_SIZE as u64);
        }
        (at, from_alice.len() - first.len())
    };

    // (a) Alice's node restarts
    let (s0, t0) = (net.log.len(), net.now);
    net.restart(ai).expect("restart");
    assert!(run_until(&mut net, 60_000, |n| n
        .n("alice")
        .stat("hello_sent")
        == 3));
    net.run_for(5_000).expect("run");
    let h = hellos(&net, s0);
    let (at_a, again_a) = expect(&h, "start");
    for (l, peers) in [(l1, [bi, ci].as_slice()), (l2, [di].as_slice())] {
        let e3 = e3_after(&net, "alice", l, t0).expect("E3 after the start");
        for x in h.iter().filter(|x| x.1 == ai && peers.contains(&x.2)) {
            assert!(x.0 >= e3, "start: HELLO at {} before E3 at {e3}", x.0);
        }
    }

    // (b) more than 60 s later Alice's router restarts
    net.run_for(61_000).expect("run");
    let (s1, t1) = (net.log.len(), net.now);
    net.bounce("alice").expect("bounce");
    assert!(run_until(&mut net, 60_000, |n| n
        .n("alice")
        .stat("hello_sent")
        == 6));
    net.run_for(5_000).expect("run");
    let h = hellos(&net, s1);
    let (at_b, again_b) = expect(&h, "bounce");
    for (l, peers) in [(l1, [bi, ci].as_slice()), (l2, [di].as_slice())] {
        let e3 = e3_after(&net, "alice", l, t1 + 1).expect("E3 after the bounce");
        for x in h.iter().filter(|x| x.1 == ai && peers.contains(&x.2)) {
            assert!(x.0 >= e3, "bounce: HELLO at {} before E3 at {e3}", x.0);
        }
    }
    for p in ["bob", "carol", "dave"] {
        assert_eq!(net.n(p).stat("hello_reset"), 2, "{p}");
    }
    assert_eq!(net.n("erin").stat("hello"), 0, "Erin");
    talk(&mut net, "alice", "bob", "HL1");

    // (d) Alice's router restarts, her E3s come 8 s after her lanes are up
    // again, and nothing of Bob reaches her before: he gets another `HELLO`
    // then, a new one; Carol and Dave, heard after the first, do not (Phase 5
    // patch P5.5)
    net.run_for(61_000).expect("run");
    net.publish_delay_ms = 8_000;
    let (s3, t3) = (net.log.len(), net.now);
    let deaf = std::rc::Rc::new(std::cell::Cell::new(true));
    let d = deaf.clone();
    net.drop_filter = Some(Box::new(move |s| d.get() && s.from == bi));
    net.bounce("alice").expect("bounce");
    assert!(run_until(&mut net, 60_000, |n| {
        e3_after(n, "alice", l1, t3 + 1).is_some() && e3_after(n, "alice", l2, t3 + 1).is_some()
    }));
    let e3_d = e3_after(&net, "alice", l1, t3 + 1).expect("E3 of lane 1");
    // (until the second one has left: a repeat of the first may be on its way,
    // and once Bob has answered it she needs no other)
    net.run_for(1_000).expect("run");
    deaf.set(false);
    net.run_for(60_000).expect("run");
    let h: Vec<HelloSent> = hellos(&net, s3).into_iter().filter(|x| x.1 == ai).collect();
    let to = |who: usize| -> Vec<(u64, [u8; 16])> {
        let mut v: Vec<(u64, [u8; 16])> = Vec::new();
        for x in h.iter().filter(|x| x.2 == who) {
            if !v.iter().any(|(_, f)| *f == x.5) {
                v.push((x.0, x.5));
            }
        }
        v
    };
    let up = t3 + 1_000;
    for w in [ci, di] {
        let v = to(w);
        assert_eq!(v.len(), 1, "one HELLO to node {w}: {h:?}");
        assert!(
            (up..up + 1_000).contains(&v[0].0),
            "{} after the bounce",
            v[0].0 - t3
        );
    }
    let v = to(bi);
    assert_eq!(v.len(), 2, "two HELLOs to Bob: {h:?}");
    assert!((up..up + 1_000).contains(&v[0].0) && v[1].0 >= e3_d);
    assert!(v[1].0 < e3_d + 1_000, "{} ms after the E3", v[1].0 - e3_d);
    assert_eq!(net.n("alice").stat("hello_not_needed"), 2);
    assert_eq!(
        net.n("bob").stat("hello_reset"),
        4,
        "Bob: one reset for each"
    );
    assert_eq!(net.n("carol").stat("hello_reset"), 3);
    talk(&mut net, "alice", "bob", "HL1 after the second");
    net.publish_delay_ms = 0;
    quiet_but(&net, 0, "HL1");
    report(&format!(
        "HL1 HELLO after a start: {} to Bob, Carol (lane 1) and Dave (lane 2) when each lane opens, none to the revoked Erin, gaps ≥ {HELLO_GAP_MS} ms (at {:?} ms after the start, {again_a} sent again); after a bounce again {} (at {:?} ms, {again_b} sent again); none from a placement's lane or a revocation's E3; resets at the peers 2 each; after another restart of the router with the E3s 8 s late and Bob not heard until then: one HELLO each when the lanes opened, and another to Bob alone {} ms after the E3; New Sessions dropped {}",
        at_a.len(),
        at_a.iter().map(|t| t - t0).collect::<Vec<_>>(),
        at_b.len(),
        at_b.iter().map(|t| t - t1).collect::<Vec<_>>(),
        v[1].0 - e3_d,
        net.ns_dropped,
    ));
}

// ------------------------------------------------------------------ HL2

#[test]
fn hl2_reset_on_hello() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol", "dave"], 602).expect("net");
    net.ns_limit = true;
    for p in ["bob", "carol", "dave"] {
        enroll(&mut net, "alice", p);
        talk(&mut net, "alice", p, "HL2 before");
    }
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let (al, _) = lane(&net, "alice", 1);
    let (_, bh) = lane(&net, "bob", 1);
    let (_, ch) = lane(&net, "carol", 1);
    let (_, dh) = lane(&net, "dave", 1);
    let held = net
        .actions
        .iter()
        .rev()
        .find(|a| a.node == ai && a.kind == ActionKind::A5 && a.remote == Some(bh))
        .and_then(|a| a.cred)
        .expect("Alice's A5 for Bob's lane");

    // (a) Bob away; Alice's text; Bob back
    // (what Alice's router sends him before the reset is lost: it holds the
    // session of before. Her attempts follow the round trip since Phase 5
    // patch 3, and one of them would else arrive just before the reset.)
    net.stale_sessions = true;
    let g = one_to_one(&mut net, "alice", "bob");
    net.crash(bi);
    say_now(&mut net, "alice", &g, "HL2 while away");
    net.run_for(20_000).expect("run");
    // a datagram of Bob's lane 1 s before his start: Bob is no longer
    // silent, so only the HELLO makes the text due before its next retry
    let ping = Frame::new(FrameType::Ping, [0x43; 16], Vec::new())
        .encode()
        .expect("ping");
    net.inject_at(ai, al, bh, &ping).expect("inject");
    net.run_for(1_000).expect("run");
    let (a0, s0, t_start) = (net.actions.len(), net.log.len(), net.now);
    net.start(bi).expect("start");
    assert!(run_until(&mut net, 120_000, |n| n
        .n("alice")
        .stat("hello_reset")
        == 1));
    let acts = actions_for(&net, a0, ai, al, bh);
    let k6 = acts
        .iter()
        .position(|a| a.2 == ActionKind::A6)
        .expect("A6 for Bob's lane");
    let (i6, t_reset, _, _) = acts[k6];
    let (i5, t5, kind5, cred5) = acts[k6 + 1];
    assert_eq!(kind5, ActionKind::A5, "A5 right after the A6: {acts:?}");
    assert_eq!(cred5, Some(held), "the credential she held");
    assert_eq!(t5, t_reset);
    assert!(
        !acts
            .iter()
            .any(|a| a.2 == ActionKind::A7 && a.1 >= t_reset && a.0 < i5),
        "no A7 to Bob's lane before the A5: {acts:?}"
    );
    assert!(i6 < i5);
    assert!(run_until(&mut net, 120_000, |n| has_text(
        n,
        "bob",
        &g,
        "HL2 while away"
    ) > 0));
    assert_eq!(has_text(&mut net, "bob", &g, "HL2 while away"), 1);
    assert_eq!(net.n("alice").stat("hello_reset_cleared"), 1);
    // after the A5: the HELLO's ACK, then the text one gap later (Bob is
    // cold again)
    let hello_id = hellos(&net, s0)
        .iter()
        .find(|x| x.1 == bi)
        .map(|x| x.5)
        .expect("Bob's HELLO");
    let after: Vec<(u64, Frame)> = datagrams(&net, s0, ai, bi)
        .into_iter()
        .filter(|(at, _)| *at >= t_reset)
        .collect();
    let (t_ack, ack) = after.first().cloned().expect("a datagram after the reset");
    assert_eq!(ack.t, FrameType::Ack, "the ACK first: {after:?}");
    assert!(t_ack < t_reset + COLD_GAP_MS, "the ACK at {t_ack}");
    assert!(
        AckBody::decode(&ack.body)
            .expect("ack")
            .entries
            .iter()
            .any(|e| e.id == hello_id && e.level == AckLevel::Received),
        "the ACK names Bob's HELLO"
    );
    let resend = after
        .iter()
        .find(|(_, f)| f.t == FrameType::Event)
        .map(|(at, _)| *at)
        .unwrap_or_else(|| {
            let all: Vec<(u64, FrameType)> = datagrams(&net, s0, ai, bi)
                .into_iter()
                .map(|(at, f)| (at - t_start, f.t))
                .collect();
            panic!("the text again: reset at {} {all:?}", t_reset - t_start)
        });
    assert_eq!(
        resend,
        t_ack + COLD_GAP_MS,
        "one gap after the ACK: {after:?}"
    );
    // its attempt before: less than the shortest retry delay (3 s − 20 %)
    let before = net.actions[..i6]
        .iter()
        .rev()
        .find(|a| a.node == ai && a.kind == ActionKind::A7 && a.remote == Some(bh))
        .map(|a| a.at)
        .expect("an attempt before the reset");
    assert!(
        resend - before < FIRST_RETRY_MS * 8 / 10,
        "the retry was not due: last attempt {before}, again {resend}"
    );
    let gaps = cold_gaps(&net, s0, ai, bi, t_reset);
    assert!(
        gaps.iter().all(|g| *g >= COLD_GAP_MS),
        "Alice to Bob after the reset, until she heard him: gaps {gaps:?}"
    );

    // (b) a new HELLO 2 s later: not answered; the same 6 s after the
    // first reset: a reset; the same once more: acknowledged only
    let kinds_from = |net: &SimNet, a: usize| -> Vec<ActionKind> {
        actions_for(net, a, ai, al, bh)
            .iter()
            .map(|a| a.2)
            .filter(|k| *k != ActionKind::A7)
            .collect()
    };
    net.run_until(t_reset + 2_000).expect("run");
    let (a1, s1) = (net.actions.len(), net.log.len());
    net.inject_at(ai, al, bh, &hello_bytes(0x42))
        .expect("inject");
    assert!(kinds_from(&net, a1).is_empty(), "limited: no A6, A5");
    assert_eq!(net.n("alice").stat("hello_limited"), 1);
    net.run_until(t_reset + 6_000).expect("run");
    assert!(
        !acked(&net, s1, ai, bi).contains(&[0x42; 16]),
        "the limited HELLO not acknowledged"
    );
    let (a2, s2) = (net.actions.len(), net.log.len());
    net.inject_at(ai, al, bh, &hello_bytes(0x42))
        .expect("inject");
    let kinds = kinds_from(&net, a2);
    assert_eq!(&kinds[..2], &[ActionKind::A6, ActionKind::A5], "{kinds:?}");
    assert_eq!(net.n("alice").stat("hello_reset"), 2);
    net.run_until(t_reset + 7_000).expect("run");
    let a2b = net.actions.len();
    net.inject_at(ai, al, bh, &hello_bytes(0x42))
        .expect("inject");
    assert!(kinds_from(&net, a2b).is_empty(), "a retry: no A6, A5");
    assert_eq!(net.n("alice").stat("hello_repeat"), 1);
    net.run_for(1_000).expect("run");
    let named = acked(&net, s2, ai, bi);
    assert_eq!(
        named.iter().filter(|id| **id == [0x42; 16]).count(),
        2,
        "the reset and its retry acknowledged: {named:?}"
    );

    // (c) a HELLO from no contact
    let a3 = net.actions.len();
    let resets = net.n("alice").stat("hello_reset");
    net.inject_at(ai, al, [0x55; 32], &hello_bytes(0x44))
        .expect("inject");
    assert!(
        !net.actions[a3..].iter().any(|a| a.node == ai),
        "no action for a stranger's HELLO"
    );
    assert_eq!(net.n("alice").stat("hello_reset"), resets);

    // (d) Carol's HELLO and her revocation before the transport answers
    let cn: Npub = net.npub("carol");
    let c0 = net.closed.len();
    let now = net.now;
    net.node(ai)
        .on_transport_event(hello_event(al, ch, 0x45), now)
        .expect("hello");
    net.node(ai).revoke_contact(&cn, now).expect("revoke");
    net.collect(ai);
    assert!(run_until(&mut net, 300_000, |n| n
        .n("alice")
        .revocation_status(&cn)
        .expect("status")
        .is_some_and(|s| s.state == RevocationState::RouterConfirmed)));
    assert_eq!(net.n("alice").stat("hello_reset_cleared"), 3);
    let closed: Vec<(usize, LocalId, ActionKind, u64)> = net.closed[c0..]
        .iter()
        .filter(|c| c.0 == ai && c.1 == al)
        .cloned()
        .collect();
    let a6s: Vec<(usize, LocalId, ActionKind, u64)> = closed
        .iter()
        .filter(|c| c.2 == ActionKind::A6)
        .cloned()
        .collect();
    assert_eq!(
        a6s.len(),
        2,
        "the reset's A6, then the revocation's: {closed:?}"
    );
    let e4 = closed
        .iter()
        .find(|c| c.2 == ActionKind::A4)
        .map_or(0, |c| c.3);
    let st = net
        .n("alice")
        .revocation_status(&cn)
        .expect("status")
        .expect("Carol's");
    assert!(st.applied && st.router_confirmed);
    assert_eq!(st.sessions_closed, e4 + a6s[1].3, "its own E4 and E9");
    assert!(
        !net.sessions("alice")[&al].keyring.contains_key(&ch),
        "Carol's lane off Alice's key ring"
    );

    // (e) Dave's HELLO whose A6 the transport refuses, and his revocation
    let dn: Npub = net.npub("dave");
    let mut first = true;
    net.refuse_filter = Some(Box::new(move |i, a| {
        let hit = i == ai
            && first
            && matches!(a, Action::ClearCredential { remote_hash, .. } if *remote_hash == dh);
        if hit {
            first = false;
        }
        hit
    }));
    let now = net.now;
    net.node(ai)
        .on_transport_event(hello_event(al, dh, 0x46), now)
        .expect("hello");
    net.node(ai).revoke_contact(&dn, now).expect("revoke");
    net.collect(ai);
    assert!(run_until(&mut net, 300_000, |n| n
        .n("alice")
        .revocation_status(&dn)
        .expect("status")
        .is_some_and(|s| s.state == RevocationState::RouterConfirmed)));
    assert_eq!(net.n("alice").stat("hello_reset_refused"), 1);
    quiet_but(&net, 1, "HL2");
    assert_eq!(net.refusals[0].action, ActionKind::A6);
    report(&format!(
        "HL2 reset on HELLO: Bob's HELLO {} ms after his start, A6 and A5 (the held credential) for his lane, its ACK {} ms later, the text again {COLD_GAP_MS} ms after the ACK and delivered once, Alice's datagrams to Bob ≥ {COLD_GAP_MS} ms apart until she heard him; a new HELLO 2 s later not answered, the same 6 s after the reset reset again, the same again only acknowledged; a stranger's ignored; Carol's reset E9 kept from her revocation (sessions_closed {} = E4 {e4} + E9 {}); Dave's refused A6 failed no revocation; New Sessions dropped {}",
        t_reset - t_start,
        t_ack - t_reset,
        st.sessions_closed,
        a6s[1].3,
        net.ns_dropped,
    ));
}

// ------------------------------------------------------------------ HL3

/// Alice and Bob; Bob away while Alice sends; the time from the first E3
/// of Bob's lane after his return to the text in his store (`None`: not
/// there `limit` ms after that E3).
fn away_and_back(net: &mut SimNet, how: &str, text: &str, limit: u64) -> Option<u64> {
    let bi = net.idx("bob");
    let g = one_to_one(net, "alice", "bob");
    let (bl, _) = lane(net, "bob", 1);
    let t_back;
    if how == "node" {
        net.crash(bi);
        say_now(net, "alice", &g, text);
        net.run_for(30_000).expect("run");
        t_back = net.now;
        net.start(bi).expect("start");
    } else {
        t_back = net.now;
        net.bounce("bob").expect("bounce");
        say_now(net, "alice", &g, text);
    }
    let bl = if how == "node" {
        lane(net, "bob", 1).0
    } else {
        bl
    };
    assert!(run_until(net, 60_000, |n| e3_after(n, "bob", bl, t_back).is_some()));
    let e3 = e3_after(net, "bob", bl, t_back).expect("E3");
    let mut at = None;
    run_until(net, e3 + limit - net.now, |n| {
        if at.is_none() && has_text(n, "bob", &g, text) > 0 {
            at = Some(n.now);
        }
        at.is_some()
    });
    at.map(|t| t - e3)
}

#[test]
fn hl3_hello_brings_the_text() {
    // (a) Bob's node away
    let mut net = SimNet::unpaired(&["alice", "bob"], 603).expect("net");
    net.stale_sessions = true;
    net.ns_limit = true;
    enroll(&mut net, "alice", "bob");
    talk(&mut net, "alice", "bob", "HL3 before");
    let a = away_and_back(&mut net, "node", "HL3 node away", 60_000).expect("delivered");
    let g = one_to_one(&mut net, "alice", "bob");
    assert_eq!(has_text(&mut net, "bob", &g, "HL3 node away"), 1);
    say_now(&mut net, "bob", &g, "HL3 from Bob");
    assert!(run_until(&mut net, 60_000, |n| has_text(
        n,
        "alice",
        &g,
        "HL3 from Bob"
    ) > 0));
    assert_eq!(has_text(&mut net, "alice", &g, "HL3 from Bob"), 1);

    // (b) Bob's router restarts
    net.run_for(61_000).expect("run");
    let b = away_and_back(&mut net, "router", "HL3 router away", 60_000).expect("delivered");
    assert_eq!(has_text(&mut net, "bob", &g, "HL3 router away"), 1);
    quiet_but(&net, 0, "HL3");
    let stale_ab = net.stale_dropped;

    // (c) control: Bob's HELLOs lost
    let mut net = SimNet::unpaired(&["alice", "bob"], 604).expect("net");
    net.stale_sessions = true;
    net.ns_limit = true;
    enroll(&mut net, "alice", "bob");
    talk(&mut net, "alice", "bob", "HL3 control before");
    let bi = net.idx("bob");
    net.drop_filter = Some(Box::new(move |s| {
        s.from == bi && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::Hello)
    }));
    let c = away_and_back(&mut net, "node", "HL3 control", 300_000);
    assert!(c.is_none(), "delivered without HELLO after {c:?} ms");
    assert!(net.stale_dropped > 0, "the stale session dropped them");
    quiet_but(&net, 0, "HL3 control");
    report(&format!(
        "HL3 HELLO brings the text (stale sessions): Bob's node away, delivered {a} ms after his lane's E3; Bob's router restarted, delivered {b} ms after its E3 (stale drops {stale_ab}); control without his HELLO: not delivered in 300 s, {} datagrams dropped on the stale session",
        net.stale_dropped
    ));
}

// ------------------------------------------------------------------ HL4

/// Alice and Bob enrolled and talking, with stale sessions and the New
/// Session limit.
fn hl4_net(seed: u64) -> SimNet {
    let mut net = SimNet::unpaired(&["alice", "bob"], seed).expect("net");
    net.stale_sessions = true;
    net.ns_limit = true;
    enroll(&mut net, "alice", "bob");
    talk(&mut net, "alice", "bob", "HL4 before");
    net
}

#[test]
fn hl4_hello_paced_and_retried() {
    // (a) Bob's node away with Alice's text waiting; back, he writes at once
    let mut net = hl4_net(605);
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let g = one_to_one(&mut net, "alice", "bob");
    net.crash(bi);
    say_now(&mut net, "alice", &g, "HL4 while away");
    net.run_for(30_000).expect("run");
    let (s0, t_start) = (net.log.len(), net.now);
    net.start(bi).expect("start");
    say_now(&mut net, "bob", &g, "HL4 back");
    let (bl, _) = lane(&net, "bob", 1);
    assert!(run_until(&mut net, 60_000, |n| e3_after(
        n, "bob", bl, t_start
    )
    .is_some()));
    let e3 = e3_after(&net, "bob", bl, t_start).expect("E3");
    assert!(run_until(&mut net, 60_000, |n| has_text(
        n,
        "bob",
        &g,
        "HL4 while away"
    ) > 0
        && has_text(n, "alice", &g, "HL4 back") > 0));
    let t_both = net.now;
    net.run_for(10_000).expect("run");
    assert_eq!(has_text(&mut net, "bob", &g, "HL4 while away"), 1);
    assert_eq!(has_text(&mut net, "alice", &g, "HL4 back"), 1);
    let from_bob: Vec<(u64, FrameType)> = datagrams(&net, s0, bi, ai)
        .into_iter()
        .map(|(at, f)| (at, f.t))
        .collect();
    // his text may leave before the E3; the first datagram from the E3 on
    // is the HELLO
    // a unit may leave before the E3 (a lane is open before its LeaseSet
    // is verified); the HELLO leaves at most one gap after the E3, ahead of
    // the frames waiting
    let hello_at = from_bob
        .iter()
        .find(|(_, t)| *t == FrameType::Hello)
        .map(|(at, _)| *at)
        .expect("Bob's HELLO");
    assert!(
        (e3..=e3 + COLD_GAP_MS).contains(&hello_at),
        "the HELLO at {hello_at}, the E3 at {e3}: {from_bob:?}"
    );
    let behind = from_bob
        .iter()
        .filter(|(at, t)| *at > hello_at && *t == FrameType::Event)
        .count();
    assert!(behind > 0, "frames behind the HELLO: {from_bob:?}");
    let gaps_b = cold_gaps(&net, s0, bi, ai, t_start);
    assert!(
        gaps_b.iter().all(|g| *g >= COLD_GAP_MS),
        "Bob to Alice until he heard her: gaps {gaps_b:?} ({from_bob:?})"
    );
    let t_reset = net
        .actions
        .iter()
        .find(|a| a.node == ai && a.kind == ActionKind::A6 && a.at >= t_start)
        .map(|a| a.at)
        .expect("Alice's reset");
    let gaps_a = cold_gaps(&net, s0, ai, bi, t_reset);
    assert!(
        gaps_a.iter().all(|g| *g >= COLD_GAP_MS),
        "Alice to Bob after the reset until she heard him: gaps {gaps_a:?}"
    );
    assert_eq!(net.ns_dropped, 0, "no New Session dropped");
    assert_eq!(net.n("alice").stat("hello_reset"), 1);
    assert_eq!(net.n("bob").stat("hello_answered"), 1, "Bob had the ACK");
    assert_eq!(net.n("bob").stat("hello_retry"), 0);
    quiet_but(&net, 0, "HL4 (a)");
    let (both_ms, n_b, n_a) = (t_both - e3, gaps_b.len() + 1, gaps_a.len() + 1);

    // (b) Bob's first HELLO lost: the same frame again after 3 s ± 20 %
    let mut net = hl4_net(606);
    let bi = net.idx("bob");
    let g = one_to_one(&mut net, "alice", "bob");
    net.crash(bi);
    say_now(&mut net, "alice", &g, "HL4 first HELLO lost");
    net.run_for(30_000).expect("run");
    let mut first = true;
    net.drop_filter = Some(Box::new(move |s| {
        let hit =
            first && s.from == bi && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::Hello);
        if hit {
            first = false;
        }
        hit
    }));
    let s0 = net.log.len();
    net.start(bi).expect("start");
    assert!(run_until(&mut net, 120_000, |n| has_text(
        n,
        "bob",
        &g,
        "HL4 first HELLO lost"
    ) > 0));
    net.run_for(60_000).expect("run");
    assert_eq!(has_text(&mut net, "bob", &g, "HL4 first HELLO lost"), 1);
    let h: Vec<HelloSent> = hellos(&net, s0).into_iter().filter(|x| x.1 == bi).collect();
    assert_eq!(h.len(), 2, "two attempts: {h:?}");
    assert_eq!(h[0].5, h[1].5, "one frame id");
    let again = h[1].0 - h[0].0;
    assert!(
        (FIRST_RETRY_MS * 8 / 10..=FIRST_RETRY_MS * 12 / 10 + COLD_GAP_MS).contains(&again),
        "the second {again} ms after the first"
    );
    assert_eq!(net.n("alice").stat("hello"), 1);
    assert_eq!(net.n("alice").stat("hello_reset"), 1);
    assert_eq!(net.n("bob").stat("hello_retry"), 1);
    assert_eq!(net.n("bob").stat("hello_answered"), 1);
    quiet_but(&net, 0, "HL4 (b)");

    // (c) every HELLO of Bob's lost: five attempts, then no more
    let mut net = hl4_net(607);
    let bi = net.idx("bob");
    let g = one_to_one(&mut net, "alice", "bob");
    net.crash(bi);
    say_now(&mut net, "alice", &g, "HL4 every HELLO lost");
    net.run_for(30_000).expect("run");
    net.drop_filter = Some(Box::new(move |s| {
        s.from == bi && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::Hello)
    }));
    let s0 = net.log.len();
    net.start(bi).expect("start");
    net.run_for(240_000).expect("run");
    let h: Vec<HelloSent> = hellos(&net, s0).into_iter().filter(|x| x.1 == bi).collect();
    assert_eq!(h.len(), HELLO_ATTEMPTS as usize, "{h:?}");
    assert!(h.iter().all(|x| x.5 == h[0].5), "one frame id");
    let delays: Vec<u64> = h.windows(2).map(|w| w[1].0 - w[0].0).collect();
    for (k, d) in delays.iter().enumerate() {
        let base = FIRST_RETRY_MS << k;
        assert!(
            (base * 8 / 10..=base * 12 / 10 + COLD_GAP_MS).contains(d),
            "attempt {}: {d} ms after the one before ({delays:?})",
            k + 2
        );
    }
    assert_eq!(net.n("bob").stat("hello_given_up"), 1);
    assert_eq!(
        net.n("bob").stat("hello_retry"),
        u64::from(HELLO_ATTEMPTS - 1)
    );
    assert_eq!(net.n("alice").stat("hello"), 0);
    assert_eq!(has_text(&mut net, "bob", &g, "HL4 every HELLO lost"), 0);
    quiet_but(&net, 0, "HL4 (c)");
    let attempts = h.len();

    // (d) Alice's ACKs to Bob lost: Bob hears her text and stops his HELLO
    let mut net = hl4_net(608);
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let g = one_to_one(&mut net, "alice", "bob");
    net.crash(bi);
    say_now(&mut net, "alice", &g, "HL4 ACK lost");
    net.run_for(30_000).expect("run");
    net.drop_filter = Some(Box::new(move |s| {
        s.from == ai && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::Ack)
    }));
    let s0 = net.log.len();
    net.start(bi).expect("start");
    assert!(run_until(&mut net, 60_000, |n| has_text(
        n,
        "bob",
        &g,
        "HL4 ACK lost"
    ) > 0));
    net.run_for(60_000).expect("run");
    assert_eq!(has_text(&mut net, "bob", &g, "HL4 ACK lost"), 1);
    let h: Vec<HelloSent> = hellos(&net, s0).into_iter().filter(|x| x.1 == bi).collect();
    assert_eq!(h.len(), 1, "one attempt: {h:?}");
    assert_eq!(net.n("bob").stat("hello_heard"), 1);
    assert_eq!(net.n("bob").stat("hello_retry"), 0);
    assert_eq!(net.n("alice").stat("hello_reset"), 1);
    quiet_but(&net, 0, "HL4 (d)");

    // (e) Bob's router restarts while he writes three texts: his node runs
    // on, warm towards Alice before; nothing leaves while his lane is not
    // open (Phase 5 patch P5.5), then his HELLO goes first and the texts
    // behind it, one gap apart, until she answers
    let mut net = hl4_net(609);
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let g = one_to_one(&mut net, "alice", "bob");
    let (bl, _) = lane(&net, "bob", 1);
    let (s0, t0) = (net.log.len(), net.now);
    net.bounce("bob").expect("bounce");
    let texts_e: Vec<String> = (1..=3).map(|k| format!("HL4 bounce {k}")).collect();
    for x in &texts_e {
        say_now(&mut net, "bob", &g, x);
    }
    assert!(run_until(&mut net, 60_000, |n| e3_after(
        n,
        "bob",
        bl,
        t0 + 1
    )
    .is_some()));
    let e3_e = e3_after(&net, "bob", bl, t0 + 1).expect("E3");
    assert!(run_until(&mut net, 60_000, |n| texts_e
        .iter()
        .all(|x| has_text(n, "alice", &g, x) > 0)));
    net.run_for(10_000).expect("run");
    for x in &texts_e {
        assert_eq!(has_text(&mut net, "alice", &g, x), 1, "{x}");
    }
    let all_e = datagrams(&net, s0, bi, ai);
    let opened = t0 + 1_000;
    assert!(
        all_e.iter().all(|(at, _)| *at >= opened),
        "nothing before the lane opened: {all_e:?}"
    );
    let cold_e: Vec<FrameType> = cold_sends(&net, s0, bi, ai, e3_e)
        .into_iter()
        .map(|(_, f)| f.t)
        .collect();
    assert!(
        cold_e[0] == FrameType::Hello
            && cold_e.iter().filter(|t| **t == FrameType::Hello).count() == 1,
        "Bob to Alice until he heard her: {cold_e:?}"
    );
    let gaps_e = cold_gaps(&net, s0, bi, ai, opened);
    assert!(gaps_e.iter().all(|g| *g >= COLD_GAP_MS), "{gaps_e:?}");
    assert_eq!(net.ns_dropped, 0, "no New Session dropped");
    assert_eq!(net.n("alice").stat("hello_reset"), 1);
    quiet_but(&net, 0, "HL4 (e)");
    report(&format!(
        "HL4 HELLO paced and retried: Bob back writing at once, his HELLO at most {COLD_GAP_MS} ms after his lane opened, ahead of {behind} frames, his {n_b} datagrams to Alice until he heard her ≥ {COLD_GAP_MS} ms apart (gaps {gaps_b:?}), Alice's {n_a} after her reset likewise (gaps {gaps_a:?}), New Sessions dropped 0, both texts {both_ms} ms after the E3; first HELLO lost: the same frame {again} ms later, one reset; every HELLO lost: {attempts} attempts {delays:?} ms apart, then given up; Alice's ACKs lost: Bob heard her text and sent no second HELLO; Bob's router restarted while he wrote three texts: nothing before his lane opened, then his HELLO first and the texts behind it, delivered once, New Sessions dropped 0"
    ));
}

// ------------------------------------------------------------- HL5, HL6

/// What Alice's node says of her message `id` at Bob.
fn state_at(net: &mut SimNet, g: &[u8], id: &str, at: &str) -> DeliveryState {
    let p = net.npub(at);
    net.n("alice")
        .deliveries(g, id)
        .expect("deliveries")
        .into_iter()
        .find(|d| d.npub == p)
        .map(|d| d.state)
        .expect("a recipient")
}

/// HL5 (P5.5): while a lane is not open nothing is handed over for it, and
/// nobody is blamed for the silence.
#[test]
fn hl5_a_lane_that_is_not_open() {
    let mut net = SimNet::unpaired(&["alice", "bob"], 610).expect("net");
    net.stale_sessions = true;
    net.ns_limit = true;
    enroll(&mut net, "alice", "bob");
    talk(&mut net, "alice", "bob", "HL5 before");
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let g = one_to_one(&mut net, "alice", "bob");
    let bn = net.npub("bob");
    let mut took = Vec::new();
    // her router restarts under her, and she starts with a router that is not
    // there yet
    for start in [false, true] {
        net.up_delay_ms = 600_000;
        // one is on its way, and lost, when that happens
        let deaf = std::rc::Rc::new(std::cell::Cell::new(true));
        let d = deaf.clone();
        net.drop_filter = Some(Box::new(move |_| d.get()));
        let lost = format!("HL5 on its way {start}");
        say_now(&mut net, "alice", &g, &lost);
        net.run_for(300).expect("run");
        let (s0, t0, dropped) = (net.log.len(), net.now, net.down_dropped);
        assert!(net.log.last().is_some_and(|s| s.from == ai), "it left");
        if start {
            net.restart(ai).expect("restart");
        } else {
            net.bounce("alice").expect("bounce");
        }
        let text = format!("HL5 waits {start}");
        let id = say_now(&mut net, "alice", &g, &text);
        let mind = say_now(&mut net, "alice", &g, "HL5 never mind");
        net.run_for(5_000).expect("run");
        assert_eq!(state_at(&mut net, &g, &id, "bob"), DeliveryState::Queued);
        let w = net
            .call("alice", |n, now| n.cancel_message(&g, &mind, now))
            .expect("cancel");
        assert!(w.gone, "it never left: {w:?}");
        net.run_for(500_000).expect("run");
        assert_eq!(state_at(&mut net, &g, &id, "bob"), DeliveryState::Queued);
        assert_eq!(net.log.len(), s0, "not one datagram");
        assert_eq!(net.down_dropped, dropped, "nor one the transport dropped");
        let ways = net.n("alice").ways_reader().read();
        let way = ways.iter().find(|w| w.npub == bn);
        assert!(start || way.is_none_or(|w| w.asked == 0), "{way:?}");
        deaf.set(false);
        assert!(run_until(&mut net, 200_000, |n| {
            has_text(n, "bob", &g, &text) > 0 && has_text(n, "bob", &g, &lost) > 0
        }));
        let up = t0 + 600_000;
        took.push(net.now - up);
        assert!(net.now - up <= 1_500, "{} ms after it opened", net.now - up);
        net.run_for(60_000).expect("run");
        assert_eq!(has_text(&mut net, "bob", &g, &text), 1);
        assert_eq!(has_text(&mut net, "bob", &g, "HL5 never mind"), 0);
        assert_eq!(state_at(&mut net, &g, &id, "bob"), DeliveryState::Delivered);
        net.up_delay_ms = 0;
    }
    assert!(net.n("alice").stat("message_cancelled") >= 1);
    let _ = bi;
    quiet_but(&net, 0, "HL5");
    report(&format!(
        "HL5 no router for ten minutes, twice (it restarts; she starts without it): a text waits as `queued`, not one datagram is handed over, one taken back is gone; there {took:?} ms after the lane opened"
    ));
}

/// HL6 (P5.5): the contact's router holds the session of before, and the list
/// is read back 32 s after the lane opened: the text comes long before.
#[test]
fn hl6_hello_when_it_opens() {
    let mut said = Vec::new();
    // when the floodfills have her list: at once, 2 s and 10 s after she
    // opened, and only when it is read back
    for (k, stored) in [300, 2_000, 10_000, 32_000].into_iter().enumerate() {
        let mut net = SimNet::unpaired(&["alice", "bob"], 620 + k as u64).expect("net");
        net.stale_sessions = true;
        net.ns_limit = true;
        enroll(&mut net, "alice", "bob");
        talk(&mut net, "alice", "bob", "HL6 before");
        let (ai, bi) = (net.idx("alice"), net.idx("bob"));
        let g = one_to_one(&mut net, "alice", "bob");
        net.crash(ai);
        say_now(&mut net, "bob", &g, "HL6 while she was away");
        net.run_for(120_000).expect("run");
        net.up_delay_ms = 4_000;
        net.stored_delay_ms = Some(stored);
        net.publish_delay_ms = 32_000;
        let (s0, up) = (net.log.len(), net.now + 4_000);
        net.start(ai).expect("start");
        assert!(run_until(&mut net, 120_000, |n| has_text(
            n,
            "alice",
            &g,
            "HL6 while she was away"
        ) > 0));
        let at = net.now - up;
        said.push((stored, at));
        net.run_for(120_000).expect("run");
        let mut ids: Vec<[u8; 16]> = Vec::new();
        for h in hellos(&net, s0).into_iter().filter(|h| h.1 == ai) {
            assert!(h.0 >= up, "none before it opened");
            if !ids.contains(&h.5) {
                ids.push(h.5);
            }
        }
        if stored == 32_000 {
            assert!(at <= 32_000 + 3_000, "{at}");
            assert_eq!(ids.len(), 2, "one when it opened, one when it was read");
        } else {
            assert!(
                at <= stored + 7_000,
                "{at} with the list there after {stored}"
            );
            assert_eq!(ids.len(), 1, "she heard him before the list was read");
        }
        if stored == 300 {
            assert!(at <= 3_000, "{at}");
        }
        assert_eq!(has_text(&mut net, "alice", &g, "HL6 while she was away"), 1);
        assert_eq!(net.n("bob").stat("hello_reset"), ids.len() as u64);
        let _ = bi;
        quiet_but(&net, 0, "HL6");
    }
    // the list is read back 2 s after the opening, and nobody was heard yet:
    // another `HELLO`, but not before it can bring a reset, and the first is
    // not said again sooner for it
    let mut net = SimNet::unpaired(&["alice", "bob"], 640).expect("net");
    enroll(&mut net, "alice", "bob");
    talk(&mut net, "alice", "bob", "HL6 before");
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    net.crash(ai);
    net.run_for(120_000).expect("run");
    net.publish_delay_ms = 2_000;
    let until = net.now + 9_000;
    net.drop_filter = Some(Box::new(move |s| s.from == bi && s.at < until));
    let (s0, up) = (net.log.len(), net.now);
    net.start(ai).expect("start");
    net.run_for(60_000).expect("run");
    let all: Vec<(u64, [u8; 16])> = (hellos(&net, s0).into_iter())
        .filter(|h| h.1 == ai)
        .map(|h| (h.0 - up, h.5))
        .collect();
    let first = all[0].1;
    let second = all.iter().find(|h| h.1 != first).expect("another");
    assert!(second.0 >= all[0].0 + HELLO_RESET_MIN_MS, "{all:?}");
    assert!(second.0 <= all[0].0 + HELLO_RESET_MIN_MS + 500, "{all:?}");
    let again: Vec<u64> = (all.iter().skip(1))
        .filter(|h| h.1 == first)
        .map(|h| h.0 - all[0].0)
        .collect();
    assert!(
        again.iter().all(|t| *t >= FIRST_RETRY_MS * 4 / 5),
        "{all:?}"
    );
    assert_eq!(net.n("bob").stat("hello_reset"), 2);
    report(&format!(
        "HL6 she starts, her list is read back 32 s after the lane opened, and his router holds the session of before: his text is there {} after it opened",
        said.iter()
            .map(|(s, a)| format!("{a} ms (floodfills have the list after {s} ms)"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
}

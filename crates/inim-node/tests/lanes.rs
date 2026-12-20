//! Phase 4 WP3 patch 2: lanes on the simulated network — an emptied extra
//! lane closes and its keys go (ADR-023 item 6), the cap of eight lanes and
//! the numbers of new lanes (item 7); a lane freed without a revocation
//! (LN4, 2026-12-21). Rows LN1 … LN4 of
//! docs/plans/p4-test-matrix.md; placement and the card per lane are B1's
//! EN8.
mod support;

use std::collections::BTreeSet;

use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_node::sim::SimNet;
use inim_node::{InviteOptions, NodeError, NodeEvent, RevocationState};
use inim_transport_api::{ActionKind, LocalId, Role};
use support::*;

/// The lane idle time of the rows (s).
const IDLE_S: u64 = 60;

// ------------------------------------------------------------- helpers

fn opts(auto: bool) -> InviteOptions {
    InviteOptions {
        lifetime_s: 3600,
        auto_accept: auto,
        name: None,
    }
}

fn invite(net: &mut SimNet, who: &str, o: &InviteOptions) -> ([u8; 16], String) {
    net.call(who, |n, now| n.create_invitation(o, now))
        .expect("create_invitation")
}

fn use_uri(net: &mut SimNet, who: &str, uri: &str) -> [u8; 16] {
    net.call(who, |n, now| n.use_invitation(uri, None, None, now))
        .expect("use_invitation")
}

/// Steps until `pred` holds or `max_ms` of virtual time passed.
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
            _ => {
                net.run_until(until).expect("run");
                return pred(net);
            }
        }
    }
}

fn established(net: &mut SimNet, inviter: &str, invitee: &str, id: &[u8; 16]) -> bool {
    let a = net.npub(inviter);
    let b = net.npub(invitee);
    if !net.is_up(net.idx(invitee)) || !net.is_up(net.idx(inviter)) {
        return false;
    }
    let inv = net.n(invitee).enrollment_state(id, &a).expect("state");
    let claim = net
        .n(inviter)
        .db()
        .claim(id, &b)
        .expect("claim")
        .map(|c| c.state);
    inv.as_deref() == Some("established") && claim.as_deref() == Some("established")
}

/// A complete enrollment of `invitee` by `inviter` (auto-accept).
fn enroll(net: &mut SimNet, inviter: &str, invitee: &str) -> [u8; 16] {
    let (id, uri) = invite(net, inviter, &opts(true));
    use_uri(net, invitee, &uri);
    assert!(
        run_until(net, 300_000, |n| established(n, inviter, invitee, &id)),
        "{inviter} → {invitee} not established"
    );
    id
}

/// The groups of `a` whose members are exactly `a` and `b`.
fn groups_with(net: &mut SimNet, a: &str, b: &str) -> Vec<Vec<u8>> {
    let want: BTreeSet<Vec<u8>> = [net.npub(a).to_vec(), net.npub(b).to_vec()].into();
    let n = net.n(a);
    let mut out = Vec::new();
    for g in n.host().storage.list_groups().expect("groups") {
        let ms: BTreeSet<Vec<u8>> = n
            .host()
            .engine
            .members(&g)
            .map(|ms| ms.iter().map(|m| m.id.as_slice().to_vec()).collect())
            .unwrap_or_default();
        if ms == want {
            out.push(g.as_slice().to_vec());
        }
    }
    out
}

/// One message each way in the 1:1 group of `a` and `b`, delivered once.
fn talk(net: &mut SimNet, a: &str, b: &str, tag: &str) {
    let gs = groups_with(net, a, b);
    assert_eq!(gs.len(), 1, "one 1:1 group of {a} and {b}");
    let g = gs[0].clone();
    let ta = format!("{tag}: {a} to {b}");
    let tb = format!("{tag}: {b} to {a}");
    say_now(net, a, &g, &ta);
    say_now(net, b, &g, &tb);
    assert!(
        run_until(net, 300_000, |n| {
            texts(n, b, &g).iter().any(|(_, t)| *t == ta)
                && texts(n, a, &g).iter().any(|(_, t)| *t == tb)
        }),
        "{tag}: messages not delivered"
    );
    let at_b = texts(net, b, &g).iter().filter(|(_, t)| *t == ta).count();
    assert_eq!(at_b, 1, "{tag}: delivered once");
}

/// The id of `who`'s lane `n` in its database, if it has one.
fn lane_row(net: &mut SimNet, who: &str, n: u8) -> Option<LocalId> {
    net.n(who)
        .db()
        .local_dests()
        .expect("local dests")
        .into_iter()
        .find(|d| d.role == Role::Lane { n })
        .map(|d| d.id)
}

/// When `who` handed an action of `kind` for `id` (the first), if it did.
fn handed(net: &SimNet, who: &str, id: LocalId, kind: ActionKind, since: u64) -> Option<u64> {
    let i = net.idx(who);
    net.actions
        .iter()
        .find(|a| a.node == i && a.id == id && a.kind == kind && a.at >= since)
        .map(|a| a.at)
}

/// `who` revokes `peer`; the virtual time the revocation became
/// `router_confirmed`.
fn revoke(net: &mut SimNet, who: &str, peer: &str) -> u64 {
    let p = net.npub(peer);
    net.call(who, |n, now| n.revoke_contact(&p, now))
        .expect("revoke_contact");
    assert!(
        run_until(net, 120_000, |n| n
            .n(who)
            .revocation_status(&p)
            .ok()
            .flatten()
            .is_some_and(|s| s.state == RevocationState::RouterConfirmed)),
        "{who}'s revocation of {peer} not confirmed"
    );
    net.now
}

// ------------------------------------------------------------------ LN1

/// LN1 (ADR-023 item 6): an emptied extra lane closes `lane_idle_s` after
/// its revocation settled, its row and keys go, it is not opened again;
/// lane 1 never closes.
#[test]
fn ln1_an_emptied_lane_closes() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 301).expect("net");
    net.set_lane_keys("alice", 1).expect("lane size");
    net.set_lane_idle("alice", IDLE_S).expect("idle");
    let ai = net.idx("alice");
    enroll(&mut net, "alice", "bob");
    enroll(&mut net, "alice", "carol");
    let l1 = lane_row(&mut net, "alice", 1).expect("lane 1");
    let l2 = lane_row(&mut net, "alice", 2).expect("lane 2");
    let carol = net.npub("carol");
    assert_eq!(net.n("alice").lane_of(&carol), Some(l2), "Carol in lane 2");
    // E3 6.5 s after its A3: the revocation is router_confirmed well after
    // the lane emptied, so a lane closed while its revocation was pending
    // would show
    net.publish_delay_ms = 6_500;
    let t_call = net.now;
    let t = revoke(&mut net, "alice", "carol");
    assert!(t >= t_call + 6_500, "confirmed after the publication delay");
    assert!(
        !run_until(&mut net, IDLE_S * 1000 - 1, |n| handed(
            n,
            "alice",
            l2,
            ActionKind::A2,
            t
        )
        .is_some()),
        "lane 2 closed before its time"
    );
    assert!(
        run_until(&mut net, 10_000, |n| handed(
            n,
            "alice",
            l2,
            ActionKind::A2,
            t
        )
        .is_some()),
        "lane 2 not closed 10 s after its time"
    );
    let at = handed(&net, "alice", l2, ActionKind::A2, t).expect("A2");
    assert!(
        at >= t + IDLE_S * 1000 && at <= t + IDLE_S * 1000 + 10_000,
        "A2 {} ms after the confirmation",
        at - t
    );
    assert_eq!(lane_row(&mut net, "alice", 2), None, "row and keys deleted");
    assert!(net.session_of("alice", Role::Lane { n: 2 }).is_none());
    assert_eq!(net.n("alice").stat("lane_retired"), 1);
    let after = net.now;
    net.restart(ai).expect("restart");
    net.run_for(60_000).expect("run");
    assert!(
        net.actions
            .iter()
            .all(|a| !(a.node == ai && a.id == l2 && a.at > after)),
        "nothing more for lane 2, no A1 after the restart"
    );
    talk(&mut net, "alice", "bob", "LN1 lane 1");
    // lane 1, emptied, stays
    let t1 = revoke(&mut net, "alice", "bob");
    net.run_for(2 * IDLE_S * 1000).expect("run");
    assert_eq!(handed(&net, "alice", l1, ActionKind::A2, t1), None);
    assert_eq!(lane_row(&mut net, "alice", 1), Some(l1), "lane 1 kept");
    assert!(net.refusals.is_empty(), "E8 {:?}", net.refusals);
    report(&format!(
        "LN1 an emptied lane closes: Carol's revocation router_confirmed {} ms after the call (publication delay 6.5 s), lane 2 closed (A2) {} ms after the confirmation (idle {IDLE_S} s), its row and keys deleted, nothing for it after Alice's restart; Alice–Bob deliver; lane 1 emptied, still open {} s later; no E8",
        t - t_call,
        at - t,
        2 * IDLE_S
    ));
}

// ------------------------------------------------------------------ LN2

/// LN2: the closing time survives a restart; a lane that gets a peer before
/// its time keeps open.
#[test]
fn ln2_closing_time_kept_and_dropped() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol", "dave", "erin"], 302).expect("net");
    net.set_lane_keys("alice", 1).expect("lane size");
    net.set_lane_idle("alice", IDLE_S).expect("idle");
    let ai = net.idx("alice");
    enroll(&mut net, "alice", "bob");
    enroll(&mut net, "alice", "carol");
    let l2 = lane_row(&mut net, "alice", 2).expect("lane 2");
    let t = revoke(&mut net, "alice", "carol");
    net.run_for(30_000).expect("run");
    let restart = net.now;
    net.restart(ai).expect("restart");
    assert!(
        run_until(&mut net, IDLE_S * 1000, |n| handed(
            n,
            "alice",
            l2,
            ActionKind::A2,
            t
        )
        .is_some()),
        "lane 2 not closed after the restart"
    );
    let at = handed(&net, "alice", l2, ActionKind::A2, t).expect("A2");
    assert!(
        at >= t + IDLE_S * 1000 && at <= t + IDLE_S * 1000 + 10_000,
        "A2 {} ms after the confirmation",
        at - t
    );
    assert!(at < restart + IDLE_S * 1000, "kept, not counted again");
    // Dave opens a new lane numbered 2; emptied, it gets Erin before its
    // time and stays
    enroll(&mut net, "alice", "dave");
    let l2b = lane_row(&mut net, "alice", 2).expect("a new lane 2");
    assert_ne!(l2b, l2, "a new id");
    let t2 = revoke(&mut net, "alice", "dave");
    let close_at = net
        .n("alice")
        .db()
        .local_dests()
        .expect("dests")
        .into_iter()
        .find(|d| d.id == l2b)
        .and_then(|d| d.close_at);
    assert!(close_at.is_some(), "a closing time once empty");
    net.run_for(20_000).expect("run");
    enroll(&mut net, "alice", "erin");
    let erin = net.npub("erin");
    assert_eq!(net.n("alice").lane_of(&erin), Some(l2b), "Erin in lane 2");
    let kept = net
        .n("alice")
        .db()
        .local_dests()
        .expect("dests")
        .into_iter()
        .find(|d| d.id == l2b)
        .and_then(|d| d.close_at);
    assert_eq!(kept, None, "its closing time dropped");
    net.run_for(2 * IDLE_S * 1000).expect("run");
    assert_eq!(handed(&net, "alice", l2b, ActionKind::A2, t2), None);
    talk(&mut net, "alice", "erin", "LN2 lane 2");
    assert!(net.refusals.is_empty(), "E8 {:?}", net.refusals);
    report(&format!(
        "LN2 the closing time kept and dropped: Alice restarted 30 s after lane 2 emptied, lane 2 closed {} ms after the confirmation (not counted again); Dave opened a new lane 2, emptied, Erin placed in it before its time: no closing time, open {} s later, messages both ways; no E8",
        at - t,
        2 * IDLE_S
    ));
}

// ------------------------------------------------------------------ LN3

/// LN3 (ADR-023 item 7): eight lanes are the cap; a request that finds
/// them full waits and is told; a retired lane's number is used again.
#[test]
fn ln3_cap_and_lane_numbers() {
    let names = [
        "alice", "c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8", "zoe",
    ];
    let mut net = SimNet::unpaired(&names, 303).expect("net");
    net.set_lane_keys("alice", 1).expect("lane size");
    net.set_lane_idle("alice", IDLE_S).expect("idle");
    for c in &names[1..9] {
        enroll(&mut net, "alice", c);
    }
    for n in 1..=8u8 {
        assert!(lane_row(&mut net, "alice", n).is_some(), "lane {n}");
    }
    // Alice as an invitee: her eight lanes are full
    let (_, zuri) = invite(&mut net, "zoe", &opts(true));
    let r = net.call("alice", |n, now| n.use_invitation(&zuri, None, None, now));
    assert!(
        matches!(r, Err(NodeError::Refused("lanes_full"))),
        "invitee: {r:?}"
    );
    // a ninth request on an auto-accept invitation waits and is told
    net.events("alice");
    let (id, uri) = invite(&mut net, "alice", &opts(true));
    use_uri(&mut net, "zoe", &uri);
    let zoe = net.npub("zoe");
    assert!(
        run_until(&mut net, 120_000, |n| n
            .n("alice")
            .db()
            .claim(&id, &zoe)
            .ok()
            .flatten()
            .is_some()),
        "the request did not arrive"
    );
    net.run_for(5_000).expect("run");
    let state = net
        .n("alice")
        .db()
        .claim(&id, &zoe)
        .expect("claim")
        .map(|c| c.state);
    assert_eq!(state.as_deref(), Some("pending"));
    assert_eq!(net.n("alice").stat("auto_accept_lanes_full"), 1);
    assert!(
        net.events("alice")
            .iter()
            .any(|e| matches!(e, NodeEvent::EnrollRequest { npub, .. } if *npub == zoe)),
        "told"
    );
    let r = net.call("alice", |n, now| n.accept_request(&id, &zoe, now));
    assert!(
        matches!(r, Err(NodeError::Refused("lanes_full"))),
        "accept: {r:?}"
    );
    // lane 3 retired: its number is used again
    let l3 = lane_row(&mut net, "alice", 3).expect("lane 3");
    let t = revoke(&mut net, "alice", "c3");
    assert!(
        run_until(&mut net, IDLE_S * 1000 + 10_000, |n| handed(
            n,
            "alice",
            l3,
            ActionKind::A2,
            t
        )
        .is_some()),
        "lane 3 not closed"
    );
    let since = net.now;
    net.call("alice", |n, now| n.accept_request(&id, &zoe, now))
        .expect("accept after the retirement");
    let ai = net.idx("alice");
    assert!(
        net.actions.iter().any(|a| a.node == ai
            && a.kind == ActionKind::A1
            && a.at >= since
            && a.role == Some(Role::Lane { n: 3 })),
        "a new lane numbered 3"
    );
    assert!(
        run_until(&mut net, 300_000, |n| established(n, "alice", "zoe", &id)),
        "zoe not established"
    );
    let l3b = lane_row(&mut net, "alice", 3).expect("new lane 3");
    assert_ne!(l3b, l3);
    assert_eq!(net.n("alice").lane_of(&zoe), Some(l3b));
    talk(&mut net, "alice", "zoe", "LN3 lane 3");
    assert!(net.refusals.is_empty(), "E8 {:?}", net.refusals);
    report(
        "LN3 the cap: eight contacts in lanes 1 … 8; Alice using an invitation refused lanes_full; a ninth auto-accept request pending and told (EnrollRequest), no error out of the event, accepting it refused lanes_full; lane 3 retired after its contact's revocation, the request accepted into a new lane numbered 3, messages both ways; no E8",
    );
}

// ------------------------------------------------------------------ LN4

/// LN4: a lane freed without a revocation closes too. Bob's request on an
/// invitation already used by Carol is never answered (Alice's enrollment
/// Destination for it is gone); when Bob gives it up (`rejected`), the end
/// takes the bootstrap key out of his lane 2's client list and allowlist (A3,
/// A4), and their answers (E3, E4) sync the lanes: lane 2 gets its closing
/// time and closes `lane_idle_s` later, with no wake of its own. Every path
/// that frees a lane in enrollment and revocation ends this way; patch C2b's
/// offer slot, with no key in the lists, calls `sync_lanes` itself (OF7).
#[test]
fn ln4_a_lane_freed_by_an_ended_request_closes() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol", "dan"], 304).expect("net");
    net.set_lane_keys("bob", 1).expect("lane size");
    net.set_lane_idle("bob", IDLE_S).expect("idle");
    enroll(&mut net, "dan", "bob");
    let l1 = lane_row(&mut net, "bob", 1).expect("bob's lane 1");
    let (id, uri) = invite(&mut net, "alice", &opts(true));
    use_uri(&mut net, "carol", &uri);
    assert!(
        run_until(&mut net, 300_000, |n| established(n, "alice", "carol", &id)),
        "carol not established"
    );
    use_uri(&mut net, "bob", &uri);
    let l2 = lane_row(&mut net, "bob", 2).expect("bob's request in his lane 2");
    let alice = net.npub("alice");
    let t_use = net.now;
    let mut before = net.now;
    let ended = loop {
        let st = net.n("bob").enrollment_state(&id, &alice).expect("state");
        if st.as_deref() == Some("rejected") {
            break true;
        }
        assert_eq!(st.as_deref(), Some("requested"), "until it is given up");
        if net.now > t_use + 14_400_000 {
            break false;
        }
        before = net.now;
        if net.next_event().is_none() {
            break false;
        }
        net.step().expect("step");
    };
    assert!(ended, "bob's request not given up within 4 h");
    let t = net.now;
    // the end: the lists of lane 2 without the bootstrap key
    let a3 = handed(&net, "bob", l2, ActionKind::A3, before);
    let a4 = handed(&net, "bob", l2, ActionKind::A4, before);
    assert!(
        a3.is_some() && a4.is_some(),
        "A3 {a3:?} A4 {a4:?} at the end"
    );
    assert!(
        !run_until(&mut net, IDLE_S * 1000 - 1, |n| handed(
            n,
            "bob",
            l2,
            ActionKind::A2,
            t
        )
        .is_some()),
        "lane 2 closed before its time"
    );
    assert!(
        run_until(&mut net, 10_000, |n| handed(
            n,
            "bob",
            l2,
            ActionKind::A2,
            t
        )
        .is_some()),
        "lane 2 not closed 10 s after its time"
    );
    let at = handed(&net, "bob", l2, ActionKind::A2, t).expect("A2");
    assert_eq!(lane_row(&mut net, "bob", 2), None, "row and keys deleted");
    assert_eq!(lane_row(&mut net, "bob", 1), Some(l1), "lane 1 kept");
    assert_eq!(net.n("bob").stat("lane_retired"), 1);
    assert!(net.refusals.is_empty(), "E8 {:?}", net.refusals);
    report(&format!(
        "LN4 a lane freed without a revocation closes: Bob's request on Carol's used invitation in his lane 2, given up (rejected) {} s after it was made, A3 and A4 of lane 2 at the end, lane 2 closed (A2) {} ms after the end (idle {IDLE_S} s), its row and keys deleted, lane 1 kept; no E8",
        (t - t_use) / 1000,
        at - t
    ));
}

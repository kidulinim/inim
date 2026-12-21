//! Phase 4 WP4 patch D3: a one-time invitation revoked by its inviter
//! (`revoke_invitation`), on the simulated network through ADR-025's
//! actions and events only. Row IR1 of docs/plans/p4-test-matrix.md (ADR-005
//! "Implementation notes (patch D3)"); no register row closes here.
//!
//! A revoked invitation ends as an expiry does — its key leaves the
//! enrollment Destination's list, a request waiting for a decision is
//! answered `expired` — and its state reads `revoked`, also after a start.
mod support;

use inim_node::sim::SimNet;
use inim_node::{ENROLL_CLOSE_S, InviteOptions, NodeError, NodeEvent};

/// The enrollment Destination closes within this long of the restart:
/// `ENROLL_CLOSE_S` after the last request settled (Bob's answer is given up
/// after its attempts).
const CLOSE_WITHIN_S: u64 = 1_800;
const _: () = assert!(ENROLL_CLOSE_S < CLOSE_WITHIN_S);
use inim_transport_api::{ActionKind, Role};
use support::*;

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

fn invite(net: &mut SimNet, auto_accept: bool) -> ([u8; 16], String) {
    let o = InviteOptions {
        lifetime_s: 3_600,
        auto_accept,
        name: None,
    };
    net.call("alice", |n, now| n.create_invitation(&o, now))
        .expect("create_invitation")
}

fn state(net: &mut SimNet, id: &[u8; 16]) -> Option<String> {
    net.n("alice").invitation_state(id).expect("state")
}

fn in_state(net: &mut SimNet, who: &str, id: &[u8; 16]) -> Option<String> {
    let a = net.npub("alice");
    net.n(who).enrollment_state(id, &a).expect("state")
}

#[test]
fn ir1_revoke_invitation() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol", "dave"], 605).expect("net");
    let (bn, cn, dn) = (net.npub("bob"), net.npub("carol"), net.npub("dave"));

    // I1 under ask, Bob's request waiting
    let (i1, u1) = invite(&mut net, false);
    net.call("bob", |n, now| n.use_invitation(&u1, None, None, now))
        .expect("use");
    assert!(run_until(&mut net, 120_000, |n| n
        .n("alice")
        .enrollment_requests()
        .expect("requests")
        .iter()
        .any(|r| r.id == i1 && r.npub == bn)));
    let (e, _) = net
        .session_of("alice", Role::Enrollment)
        .expect("enrollment");
    let ik1 = net
        .n("alice")
        .db()
        .invite_out(&i1)
        .expect("row")
        .expect("I1")
        .ik_pub;
    let ai = net.idx("alice");
    let (a0, t0) = (net.actions.len(), net.now);
    net.call("alice", |n, now| n.revoke_invitation(&i1, now))
        .expect("revoke I1");
    assert_eq!(state(&mut net, &i1).as_deref(), Some("revoked"));
    assert!(
        net.actions[a0..]
            .iter()
            .any(|a| a.node == ai && a.id == e && a.kind == ActionKind::A3),
        "an A3 of the enrollment Destination"
    );
    assert!(run_until(&mut net, 60_000, |n| n.publications.iter().any(
        |p| p.node == ai && p.id == e && p.at >= t0 && !p.keys.contains(&ik1)
    )));
    assert!(
        !net.n("alice")
            .enrollment_requests()
            .expect("requests")
            .iter()
            .any(|r| r.npub == bn),
        "Bob's request no longer listed"
    );
    assert!(run_until(&mut net, 120_000, |n| in_state(n, "bob", &i1)
        .as_deref()
        == Some("expired")));
    let t_bob = net.now - t0;
    let r = net.call("alice", |n, now| n.revoke_invitation(&i1, now));
    assert!(
        matches!(r, Err(NodeError::Refused("not_outstanding"))),
        "{r:?}"
    );
    let r = net.call("alice", |n, now| n.revoke_invitation(&[0x77; 16], now));
    assert!(
        matches!(r, Err(NodeError::Refused("unknown_invitation"))),
        "{r:?}"
    );

    // I2 auto-accepted by Carol: consumed, not revocable
    let (i2, u2) = invite(&mut net, true);
    net.call("carol", |n, now| n.use_invitation(&u2, None, None, now))
        .expect("use");
    assert!(run_until(&mut net, 300_000, |n| in_state(n, "carol", &i2)
        .as_deref()
        == Some("established")
        && n.n("alice")
            .db()
            .claim(&i2, &cn)
            .expect("claim")
            .is_some_and(|c| c.state == "established")));
    assert_eq!(state(&mut net, &i2).as_deref(), Some("consumed"));
    let r = net.call("alice", |n, now| n.revoke_invitation(&i2, now));
    assert!(
        matches!(r, Err(NodeError::Refused("not_outstanding"))),
        "{r:?}"
    );

    // I3 revoked unused; Dave uses it afterwards
    let (i3, u3) = invite(&mut net, false);
    let t3 = net.now;
    net.call("alice", |n, now| n.revoke_invitation(&i3, now))
        .expect("revoke I3");
    assert!(run_until(&mut net, 60_000, |n| n
        .publications
        .iter()
        .any(|p| p.node == ai && p.id == e && p.at >= t3)));
    let di = net.idx("dave");
    net.call("dave", |n, now| n.use_invitation(&u3, None, None, now))
        .expect("use I3");
    assert!(
        run_until(&mut net, 120_000, |n| n
            .off_list
            .iter()
            .any(|o| o.node == di && o.to_node == ai && o.to_id == e)),
        "Dave's sends find the list without I3's key"
    );
    assert!(
        net.n("alice")
            .db()
            .claim(&i3, &dn)
            .expect("claim")
            .is_none(),
        "no request of Dave's at Alice"
    );
    let expired: Vec<[u8; 16]> = net
        .events("alice")
        .into_iter()
        .filter_map(|ev| match ev {
            NodeEvent::InvitationExpired { id } => Some(id),
            _ => None,
        })
        .collect();
    assert!(
        !expired.contains(&i1) && !expired.contains(&i3),
        "no InvitationExpired for a revoked invitation: {expired:?}"
    );

    // after a start: still revoked; the enrollment Destination closes
    net.restart(ai).expect("restart");
    assert_eq!(state(&mut net, &i1).as_deref(), Some("revoked"));
    assert_eq!(state(&mut net, &i3).as_deref(), Some("revoked"));
    let t_r = net.now;
    let closed = run_until(&mut net, CLOSE_WITHIN_S * 1_000, |n| {
        n.actions
            .iter()
            .any(|a| a.node == ai && a.id == e && a.kind == ActionKind::A2)
    });
    assert!(closed, "the enrollment Destination closed");
    let t_close = net
        .actions
        .iter()
        .find(|a| a.node == ai && a.id == e && a.kind == ActionKind::A2)
        .map_or(0, |a| a.at);
    assert!(net.refusals.is_empty(), "E8 {:?}", net.refusals);
    assert_eq!(net.status5, 0, "E2");
    assert_eq!(net.mismatches, 0, "E6");
    report(&format!(
        "IR1 revoke_invitation: I1 revoked with Bob's request waiting: state revoked, the enrollment list without its key, Bob expired after {t_bob} ms; again not_outstanding, unknown id unknown_invitation; I2 consumed by Carol not_outstanding; I3 revoked unused, Dave's sends off the list, no request of his; revoked after a start; the enrollment Destination closed {} s after the start",
        t_close.saturating_sub(t_r) / 1000
    ));
}

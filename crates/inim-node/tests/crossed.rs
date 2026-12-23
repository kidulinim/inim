//! Phase 4 WP4 patch D4 on the simulated network: two people use each
//! other's invitations or links (rows CR1 … CR9) and a contact whose access
//! was revoked but whom the router still lets through (row RV1); and an
//! enrollment given up under way (row CR10, patch D10). Rows of
//! docs/plans/p4-test-matrix.md, "Patch D4" and "Patch D10".
mod support;

use inim_node::db::BoxReading;
use inim_node::sim::{Partition, Rng, SimNet};
use inim_node::{
    CrashPoint, InviteOptions, LinkOptions, NodeError, NodeEvent, SearchOptions, SearchStart,
};
use inim_transport_api::Role;
use inim_wire::contact::{ContactCard, EnrollReq};
use inim_wire::{Frame, FrameType};
use support::*;

// ------------------------------------------------------------- helpers

/// `n` seeds in CI, `n` × `CROSSED_X` with that variable set (longer local
/// runs).
fn seeds(n: u64) -> u64 {
    n * std::env::var("CROSSED_X")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

fn opts(auto: bool) -> InviteOptions {
    InviteOptions {
        lifetime_s: 86_400,
        auto_accept: auto,
        name: None,
    }
}

fn invite(net: &mut SimNet, who: &str, auto: bool) -> ([u8; 16], String) {
    net.call(who, |n, now| n.create_invitation(&opts(auto), now))
        .expect("create_invitation")
}

fn use_uri(net: &mut SimNet, who: &str, uri: &str) {
    net.call(who, |n, now| n.use_invitation(uri, None, None, now))
        .expect("use_invitation");
}

/// A group of `founder` and `members`, joined by all of them.
fn group_of(net: &mut SimNet, founder: &str, members: &[&str]) -> Vec<u8> {
    let m: Vec<_> = members.iter().map(|x| net.npub(x)).collect();
    let _ = net.events(founder);
    let op = net
        .call(founder, |n, now| n.create_group("d4", &m, &[], now))
        .expect("create_group");
    let mut group = None;
    assert!(
        run_until(net, 300_000, |n| {
            for e in n.events(founder) {
                if let NodeEvent::GroupCreated { op: o, group: g } = e
                    && o == op
                {
                    group = Some(g);
                }
            }
            group.is_some()
        }),
        "group created"
    );
    let g = group.expect("group");
    net.run_for(60_000).expect("run");
    for w in members {
        say_now(net, w, &g, &format!("{w} is in"));
    }
    net.run_for(60_000).expect("run");
    let at = texts(net, founder, &g).len();
    assert_eq!(at, members.len(), "{founder} hears every member");
    g
}

/// The events of `who` an application would read as a failed or a double
/// enrollment.
fn failures(net: &mut SimNet, who: &str) -> usize {
    net.events(who)
        .iter()
        .filter(|e| matches!(e, NodeEvent::EnrollmentFailed { .. }))
        .count()
}

fn clean(net: &SimNet, what: &str) {
    assert!(net.refusals.is_empty(), "{what}: E8 {:?}", net.refusals);
    assert_eq!(net.mismatches, 0, "{what}: E6");
}

/// How often both sides had accepted: (acceptances rolled back, answers
/// dropped).
fn crossed(net: &mut SimNet) -> (u64, u64) {
    let mut out = (0, 0);
    for w in ["alice", "bob"] {
        out.0 += net.n(w).stat("enroll_crossed_yielded");
        out.1 += net.n(w).stat("enroll_crossed_kept");
    }
    out
}

// ------------------------------------------------------------------ CR1

/// CR1: each uses the other's one-time invitation (`auto_accept`), 0 to
/// 10 s apart, in both orders.
#[test]
fn cr1_both_ask_at_once() {
    let (mut met, mut runs) = (0, 0);
    for (x, y) in [("alice", "bob"), ("bob", "alice")] {
        for (i, gap) in [0u64, 50, 200, 1_000, 10_000].iter().enumerate() {
            for s in 0..seeds(1) {
                let what = format!("{x} first, {gap} ms");
                let mut net =
                    SimNet::unpaired(&["alice", "bob"], 4_100 + i as u64 * 10 + s).expect("net");
                let (ix, ux) = invite(&mut net, x, true);
                let (iy, uy) = invite(&mut net, y, true);
                net.run_for(60_000).expect("run");
                use_uri(&mut net, x, &uy);
                net.run_for(*gap).expect("run");
                match net.call(y, |n, now| n.use_invitation(&ux, None, None, now)) {
                    Ok(_) | Err(NodeError::Refused("already_contact")) => {}
                    Err(e) => panic!("{what}: {e:?}"),
                }
                assert!(
                    meet(&mut net, 300_000, x, y),
                    "{}",
                    say_why(&mut net, &what, x, y)
                );
                assert_eq!(failures(&mut net, x) + failures(&mut net, y), 0, "{what}");
                talk(&mut net, x, y, &what);
                clean(&net, &what);
                runs += 1;
                if crossed(&mut net).0 > 0 {
                    met += 1;
                    // the enrollment of the smaller npub's invitation goes
                    // on; the other's invitation reads as used
                    let (nx, ny) = (net.npub(x), net.npub(y));
                    let (small, large, id) = if nx < ny { (nx, y, iy) } else { (ny, x, ix) };
                    for (w, o) in [(x, ny), (y, nx)] {
                        let p = net.n(w).db().peer_lanes().expect("peers");
                        let p = p.iter().find(|p| p.npub == o).expect("contact");
                        assert_eq!(p.inviter, Some(small), "{what}: at {w}");
                    }
                    assert_eq!(
                        net.n(large)
                            .invitation_state(&id)
                            .expect("state")
                            .as_deref(),
                        Some("consumed"),
                        "{what}"
                    );
                }
            }
        }
    }
    assert!(met >= 2, "both accepted in {met} runs only");
    report(&format!(
        "CR1 each uses the other's invitation 0 ... 10 s apart, both orders: {runs} runs, one contact each way, one 1:1 group, the same SAS, no failure event, nothing left open; both had accepted in {met} runs"
    ));
}

// ------------------------------------------------------------------ CR2

/// CR2: each asked while the other was away; then both come online
/// together, or one after the other.
#[test]
fn cr2_asked_while_away() {
    let mut met = 0;
    for (k, (x, y)) in [("alice", "bob"), ("bob", "alice")].into_iter().enumerate() {
        for together in [true, false] {
            for s in 0..seeds(1) {
                let what = format!("{x} away first, together {together}");
                let mut net =
                    SimNet::unpaired(&["alice", "bob"], 4_300 + k as u64 * 10 + s).expect("net");
                let (xi, yi) = (net.idx(x), net.idx(y));
                let (_, ux) = invite(&mut net, x, true);
                let (_, uy) = invite(&mut net, y, true);
                net.run_for(60_000).expect("run");
                net.crash(xi);
                use_uri(&mut net, y, &ux);
                net.run_for(600_000).expect("run");
                net.crash(yi);
                net.start(xi).expect("start");
                use_uri(&mut net, x, &uy);
                net.run_for(600_000).expect("run");
                if together {
                    net.restart(xi).expect("restart");
                }
                net.start(yi).expect("start");
                assert!(
                    meet(&mut net, 900_000, x, y),
                    "{}",
                    say_why(&mut net, &what, x, y)
                );
                talk(&mut net, x, y, &what);
                clean(&net, &what);
                met += u64::from(crossed(&mut net).0 > 0);
            }
        }
    }
    report(&format!(
        "CR2 each asked while the other was away, then online together or in turn: {} runs, one contact each way, one 1:1 group, nothing left open; both had accepted in {met} runs",
        4 * seeds(1)
    ));
}

// ------------------------------------------------------------------ CR3

/// CR3: invitations that ask their owner (`ask`). A request of somebody I
/// asked for myself needs no decision, whichever came first; a request of
/// anybody else still waits.
#[test]
fn cr3_asking_is_consent() {
    for (x, y) in [("alice", "bob"), ("bob", "alice")] {
        for gap in [0u64, 20_000, 7_200_000] {
            let what = format!("{x} first, {gap} ms");
            let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 4_400 + gap).expect("net");
            let (ix, ux) = invite(&mut net, x, false);
            let (_, uy) = invite(&mut net, y, false);
            net.run_for(60_000).expect("run");
            use_uri(&mut net, y, &ux);
            net.run_for(gap).expect("run");
            if gap > 0 {
                // y's request waits for x's decision
                let ny = net.npub(y);
                assert_eq!(
                    net.n(x)
                        .enrollment_requests()
                        .expect("requests")
                        .iter()
                        .map(|r| r.npub)
                        .collect::<Vec<_>>(),
                    [ny],
                    "{what}"
                );
            }
            use_uri(&mut net, x, &uy);
            assert!(
                meet(&mut net, 300_000, x, y),
                "{}",
                say_why(&mut net, &what, x, y)
            );
            assert!(
                net.n(x).enrollment_requests().expect("requests").is_empty()
                    && net.n(y).enrollment_requests().expect("requests").is_empty(),
                "{what}: nothing to decide"
            );
            let ny = net.npub(y);
            assert!(
                matches!(
                    net.call(x, |n, now| n.accept_request(&ix, &ny, now)),
                    Err(NodeError::Refused(_))
                ),
                "{what}: a late decision"
            );
            talk(&mut net, x, y, &what);
            // Carol asks x too, and x never asked for her: she waits.
            let (_, u2) = invite(&mut net, x, false);
            use_uri(&mut net, "carol", &u2);
            net.run_for(300_000).expect("run");
            let cn = net.npub("carol");
            assert_eq!(
                net.n(x)
                    .enrollment_requests()
                    .expect("requests")
                    .iter()
                    .map(|r| r.npub)
                    .collect::<Vec<_>>(),
                [cn],
                "{what}: Carol waits"
            );
            clean(&net, &what);
        }
    }
    // The request that waits is enough: y revoked its own invitation
    // before x used it.
    for (x, y) in [("alice", "bob"), ("bob", "alice")] {
        let what = format!("{x} asks through {y}'s revoked invitation");
        let mut net = SimNet::unpaired(&["alice", "bob"], 4_450).expect("net");
        let (_, ux) = invite(&mut net, x, false);
        let (iy, uy) = invite(&mut net, y, false);
        net.run_for(60_000).expect("run");
        use_uri(&mut net, y, &ux);
        net.run_for(60_000).expect("run");
        net.call(y, |n, now| n.revoke_invitation(&iy, now))
            .expect("revoke");
        net.run_for(1_000).expect("run");
        use_uri(&mut net, x, &uy);
        let nx = net.npub(x);
        assert!(
            (0..300).any(|_| {
                net.run_for(1_000).expect("run");
                let (gx, gy) = (groups_with(&mut net, x, y), groups_with(&mut net, y, x));
                gx.len() == 1 && gx == gy && net.n(y).db().is_active_peer(&nx).expect("peer")
            }),
            "{}",
            say_why(&mut net, &what, x, y)
        );
        talk(&mut net, x, y, &what);
    }
    report(
        "CR3 invitations that ask: the request of somebody asked for too is accepted without a decision, 0, 20 s and 2 h apart, both orders (6 runs), one contact, one group; also when the other's own invitation was revoked by then (2 runs); a request of anybody else still waits",
    );
}

// ------------------------------------------------------------------ CR4

/// CR4: x revoked its invitation (its enrollment address open for another
/// one, or closed) before y's request reached it; y's own is valid.
#[test]
fn cr4_one_invitation_revoked() {
    for (x, y) in [("alice", "bob"), ("bob", "alice")] {
        for open in [true, false] {
            let what = format!("{x} revoked, its address open {open}");
            let mut net = SimNet::unpaired(&["alice", "bob"], 4_500).expect("net");
            let xi = net.idx(x);
            let (ix, ux) = invite(&mut net, x, true);
            if open {
                invite(&mut net, x, true);
            }
            let (_, uy) = invite(&mut net, y, true);
            net.run_for(60_000).expect("run");
            net.crash(xi);
            use_uri(&mut net, y, &ux);
            net.run_for(60_000).expect("run");
            net.start(xi).expect("start");
            net.call(x, |n, now| n.revoke_invitation(&ix, now))
                .expect("revoke");
            use_uri(&mut net, x, &uy);
            // y's own request ends with the contact, or is answered
            // `expired`: it does not go on
            let nx = net.npub(x);
            let ended = |s: Option<String>| {
                ["established", "expired"].contains(&s.as_deref().unwrap_or("none"))
            };
            assert!(
                (0..300).any(|_| {
                    net.run_for(1_000).expect("run");
                    let (gx, gy) = (groups_with(&mut net, x, y), groups_with(&mut net, y, x));
                    gx.len() == 1
                        && gx == gy
                        && loose_ends(&mut net, x, y).is_empty()
                        && ended(net.n(y).enrollment_state(&ix, &nx).expect("state"))
                }),
                "{}",
                say_why(&mut net, &what, x, y)
            );
            talk(&mut net, x, y, &what);
            clean(&net, &what);
        }
    }
    report(
        "CR4 one of the two invitations revoked before its request arrived (address open or closed), both orders (4 runs): the other enrollment makes the contact within 300 s, one group, no request left open",
    );
}

// ------------------------------------------------------------------ CR5

/// CR5: both accepted, and one of them crashes at each step.
#[test]
fn cr5_crashes() {
    let points = [
        CrashPoint::EnrollAfterRequestPersisted,
        CrashPoint::EnrollAfterClaimPersisted,
        CrashPoint::EnrollAfterAcceptPersisted,
        CrashPoint::EnrollAfterCrossedRolledBack,
        CrashPoint::EnrollAfterResponseStored,
        CrashPoint::EnrollAfterResponseDelivered,
        CrashPoint::EnrollAfterGroupCreated,
        CrashPoint::EnrollAfterEstablished,
    ];
    let mut hit = 0;
    let mut at_cross = 0;
    for (i, p) in points.iter().enumerate() {
        for who in ["alice", "bob"] {
            let what = format!("{p:?} on {who}");
            let mut net = SimNet::unpaired(&["alice", "bob"], 4_600 + 10 * i as u64).expect("net");
            // `ask`: only what each asked for itself accepts
            let (_, ua) = invite(&mut net, "alice", false);
            let (_, ub) = invite(&mut net, "bob", false);
            net.run_for(60_000).expect("run");
            let wi = net.idx(who);
            net.n(who).arm_crash(*p);
            for (n, u) in [("alice", &ub), ("bob", &ua)] {
                match net.call(n, |n, now| n.use_invitation(u, None, None, now)) {
                    Ok(_) | Err(NodeError::Crashed(_)) => {}
                    Err(e) => panic!("{what}: {e:?}"),
                }
            }
            let down = run_until(&mut net, 60_000, |n| !n.is_up(wi));
            if down {
                hit += 1;
                at_cross += u64::from(*p == CrashPoint::EnrollAfterCrossedRolledBack);
                net.run_for(5_000).expect("run");
                net.start(wi).expect("restart");
            }
            assert!(
                meet(&mut net, 900_000, "alice", "bob"),
                "{}",
                say_why(&mut net, &what, "alice", "bob")
            );
            talk(&mut net, "alice", "bob", &what);
            clean(&net, &what);
        }
    }
    assert_eq!(at_cross, 1, "the larger npub rolls back, once");
    // Only the request that was being taken can make the contact: x asked
    // through an invitation y had revoked, and x's node dies with y's
    // request stored, not yet accepted.
    for (x, y) in [("alice", "bob"), ("bob", "alice")] {
        let what = format!("{x} dies taking {y}'s request");
        let mut net = SimNet::unpaired(&["alice", "bob"], 4_690).expect("net");
        let (_, ux) = invite(&mut net, x, false);
        let (iy, uy) = invite(&mut net, y, false);
        net.run_for(60_000).expect("run");
        net.call(y, |n, now| n.revoke_invitation(&iy, now))
            .expect("revoke");
        net.run_for(60_000).expect("run");
        use_uri(&mut net, x, &uy);
        net.run_for(60_000).expect("run");
        let ny = net.npub(y);
        assert!(net.n(x).enrollment_requests().expect("requests").is_empty());
        let xi = net.idx(x);
        net.n(x).arm_crash(CrashPoint::EnrollAfterClaimPersisted);
        use_uri(&mut net, y, &ux);
        assert!(run_until(&mut net, 60_000, |n| !n.is_up(xi)), "{what}");
        net.run_for(5_000).expect("run");
        net.start(xi).expect("restart");
        assert!(
            (0..300).any(|_| {
                net.run_for(1_000).expect("run");
                groups_with(&mut net, x, y).len() == 1 && groups_with(&mut net, y, x).len() == 1
            }),
            "{}",
            say_why(&mut net, &what, x, y)
        );
        assert!(net.n(x).db().is_active_peer(&ny).expect("peer"), "{what}");
        talk(&mut net, x, y, &what);
    }
    report(&format!(
        "CR5 crossed enrollments with a crash of either side at each of {} points: {hit} crashes, each resumed to one contact each way, one 1:1 group, nothing left open; and 2 with only the request being taken able to make the contact",
        points.len()
    ));
}

// ------------------------------------------------------------------ CR6

/// CR6: the same with public links, whose requests wait for a decision:
/// link and link, link and one-time invitation.
#[test]
fn cr6_links() {
    for (k, (x, y)) in [("alice", "bob"), ("bob", "alice")].into_iter().enumerate() {
        for both in [true, false] {
            let what = format!(
                "{x}'s link, {y}'s {}",
                if both { "link" } else { "invitation" }
            );
            let mut net = SimNet::unpaired(&["alice", "bob"], 4_700 + k as u64).expect("net");
            let lo = LinkOptions::default();
            let (_, ux) = net
                .call(x, |n, now| n.create_link(&lo, now))
                .expect("create_link");
            let uy = if both {
                net.call(y, |n, now| n.create_link(&lo, now))
                    .expect("create_link")
                    .1
            } else {
                invite(&mut net, y, false).1
            };
            net.run_for(60_000).expect("run");
            use_uri(&mut net, x, &uy);
            use_uri(&mut net, y, &ux);
            assert!(
                meet(&mut net, 300_000, x, y),
                "{}",
                say_why(&mut net, &what, x, y)
            );
            talk(&mut net, x, y, &what);
            clean(&net, &what);
        }
    }
    // A contact's waiting request goes with the enrollment. Alice has room
    // for one more contact (lanes of one key): Bob's request waits, her own
    // to him takes the last lane, so his is not accepted, though she asked
    // for him too.
    let names = ["alice", "bob", "c1", "c2", "c3", "c4", "c5", "c6", "c7"];
    let mut net = SimNet::unpaired(&names, 4_750).expect("net");
    net.set_lane_keys("alice", 1).expect("lane size");
    for c in &names[2..] {
        let (_, u) = invite(&mut net, "alice", true);
        use_uri(&mut net, c, &u);
        assert!(meet(&mut net, 300_000, "alice", c), "{c}");
    }
    let bob = net.npub("bob");
    let (i1, u1) = invite(&mut net, "alice", false);
    let (_, ub) = invite(&mut net, "bob", false);
    net.run_for(60_000).expect("run");
    use_uri(&mut net, "bob", &u1);
    net.run_for(60_000).expect("run");
    let waiting = |net: &mut SimNet| {
        net.n("alice")
            .enrollment_requests()
            .expect("requests")
            .len()
    };
    assert_eq!(waiting(&mut net), 1, "Bob's request waits");
    use_uri(&mut net, "alice", &ub);
    assert_eq!(waiting(&mut net), 1, "no lane for it");
    assert!(
        run_until(&mut net, 300_000, |n| {
            n.n("alice").db().is_active_peer(&bob).expect("peer")
        }),
        "Bob accepts Alice's"
    );
    assert_eq!(waiting(&mut net), 0, "none of a contact is listed");
    assert!(
        matches!(
            net.call("alice", |n, now| n.accept_request(&i1, &bob, now)),
            Err(NodeError::Refused("already_contact"))
        ),
        "nor accepted any more"
    );
    let left = |net: &mut SimNet| {
        net.n("alice")
            .db()
            .claim(&i1, &bob)
            .expect("claim")
            .is_some()
    };
    assert!(left(&mut net), "kept until the contact is established");
    assert!(
        (0..300).any(|_| {
            net.run_for(1_000).expect("run");
            !left(&mut net)
        }),
        "then deleted"
    );
    assert_eq!(groups_with(&mut net, "alice", "bob").len(), 1);
    talk(&mut net, "alice", "bob", "the last lane");
    clean(&net, "the last lane");
    report(
        "CR6 each asks through the other's public link, or a link and a one-time invitation: 4 runs, one contact each way, one 1:1 group, no decision needed, nothing left open; a request that found no free lane while its sender became a contact by the other enrollment: neither listed nor accepted from then on, deleted when established",
    );
}

// ------------------------------------------------------------------ CR8

/// `who` gives up its open request to `peer`.
fn give_up(net: &mut SimNet, who: &str, peer: &str) {
    let p = net.npub(peer);
    net.call(who, |n, now| n.block(&p, now)).expect("block");
    net.call(who, |n, now| n.unblock(&p, now)).expect("unblock");
}

/// What is still open between `who` and `peer`: requests and claims without
/// an end. A request given up reads `rejected` for good, one answered
/// `consumed` too, `closed` at the inviter.
fn open_ends(net: &mut SimNet, who: &str, peer: &str) -> Vec<String> {
    loose_ends(net, who, peer)
        .into_iter()
        .filter(|s| {
            !["my request rejected", "my request consumed", " closed"]
                .iter()
                .any(|end| s.ends_with(end))
        })
        .collect()
}

/// One contact each way and one 1:1 group of `groups` in all, nothing open,
/// within `max_ms`; each user accepts any request it is shown.
fn meet_accepting(net: &mut SimNet, max_ms: u64, a: &str, b: &str, groups: usize) -> bool {
    let until = net.now + max_ms;
    while net.now < until {
        net.run_for(1_000).expect("run");
        for (w, o) in [(a, b), (b, a)] {
            if !net.is_up(net.idx(w)) {
                continue;
            }
            let p = net.npub(o);
            for r in net.n(w).enrollment_requests().expect("requests") {
                if r.npub == p {
                    let _ = net.call(w, |n, now| n.accept_request(&r.id, &p, now));
                }
            }
        }
        if net.is_up(net.idx(a))
            && net.is_up(net.idx(b))
            && open_ends(net, a, b).is_empty()
            && open_ends(net, b, a).is_empty()
        {
            let (ga, gb) = (groups_with(net, a, b), groups_with(net, b, a));
            if ga.len() == groups && gb.len() == groups {
                return true;
            }
        }
    }
    false
}

/// CR8: x asked y and gave that up; y read the request and asks x itself,
/// which accepts. The answer of y to the request given up reaches nobody:
/// x's own is taken, whoever has the smaller npub.
#[test]
fn cr8_request_given_up() {
    let mut met = 0;
    for (x, y) in [("alice", "bob"), ("bob", "alice")] {
        for auto in [true, false] {
            for again in [false, true] {
                let what = format!("{x} gave up, auto {auto}, asked again {again}");
                let mut net = SimNet::unpaired(&["alice", "bob"], 5_000).expect("net");
                let (nx, ny) = (net.npub(x), net.npub(y));
                let (ix, ux) = invite(&mut net, x, auto);
                let (iy, uy) = invite(&mut net, y, false);
                let (iz, uz) = invite(&mut net, y, false);
                net.run_for(60_000).expect("run");
                use_uri(&mut net, x, &uy);
                net.run_for(60_000).expect("run");
                assert_eq!(net.n(y).enrollment_requests().expect("r").len(), 1);
                give_up(&mut net, x, y);
                if again {
                    // a second request of x, open but never received: y
                    // revoked its invitation
                    net.call(y, |n, now| n.revoke_invitation(&iz, now))
                        .expect("revoke");
                    net.run_for(60_000).expect("run");
                    use_uri(&mut net, x, &uz);
                }
                net.run_for(60_000).expect("run");
                use_uri(&mut net, y, &ux);
                if !auto && !again {
                    net.run_for(60_000).expect("run");
                    net.call(x, |n, now| n.accept_request(&ix, &ny, now))
                        .expect("accept");
                }
                assert!(
                    (0..300).any(|_| {
                        net.run_for(1_000).expect("run");
                        open_ends(&mut net, x, y).is_empty()
                            && open_ends(&mut net, y, x).is_empty()
                            && groups_with(&mut net, x, y).len() == 1
                    }),
                    "{}",
                    say_why(&mut net, &what, x, y)
                );
                for (w, o) in [(x, ny), (y, nx)] {
                    let p = net.n(w).db().peer_lanes().expect("peers");
                    let p = p.iter().find(|p| p.npub == o).expect("contact");
                    assert_eq!(p.inviter, Some(nx), "{what}: at {w}");
                }
                assert_eq!(
                    net.n(x)
                        .enrollment_state(&iy, &ny)
                        .expect("state")
                        .as_deref(),
                    Some("rejected"),
                    "{what}"
                );
                talk(&mut net, x, y, &what);
                clean(&net, &what);
                met += net.n(y).stat("enroll_crossed_yielded");
            }
        }
    }
    assert_eq!(met, 8, "y had accepted the request given up in every run");
    report(
        "CR8 x gave its request up after y read it, then y asks x: both orders, x's invitation `ask` or not, with and without another open request of x (8 runs), y takes x's answer, one contact each way, one 1:1 group within 300 s",
    );
}

// ------------------------------------------------------------------ CR9

/// CR9: the user asks again: through another invitation or link while the
/// first request was accepted too late, and through the same public link
/// whatever became of the request before.
#[test]
fn cr9_asks_again() {
    let mut runs = 0;
    // y accepted the request x had given up: x's next one takes its place
    for (x, y) in [("alice", "bob"), ("bob", "alice")] {
        for how in ["invitation", "link", "same link", "same link at once"] {
            let what = format!("{x} asks again through {y}'s {how}");
            let mut net = SimNet::unpaired(&["alice", "bob"], 5_100).expect("net");
            let nx = net.npub(x);
            let lo = LinkOptions::default();
            let (il, ul) = net
                .call(y, |n, now| n.create_link(&lo, now))
                .expect("create_link");
            let (iy, uy) = invite(&mut net, y, false);
            let (_, uz) = invite(&mut net, y, false);
            net.run_for(60_000).expect("run");
            let (first, id) = if how.starts_with("same link") {
                (&ul, il)
            } else {
                (&uy, iy)
            };
            // at once: both requests are made within one second, and the
            // second is the newer one all the same
            let at_once = how.ends_with("at once");
            if at_once {
                let ms = 1_000 - net.now % 1_000;
                net.run_for(ms).expect("run");
            }
            let second = net.now / 1_000;
            use_uri(&mut net, x, first);
            net.run_for(if at_once { 900 } else { 60_000 })
                .expect("run");
            assert_eq!(second == net.now / 1_000, at_once, "{what}");
            assert_eq!(net.n(y).enrollment_requests().expect("r").len(), 1);
            give_up(&mut net, x, y);
            net.call(y, |n, now| n.accept_request(&id, &nx, now))
                .expect("accept");
            use_uri(&mut net, x, if how == "invitation" { &uz } else { &ul });
            let _ = net.events(y);
            assert!(
                meet_accepting(&mut net, 300_000, x, y, 1),
                "{}",
                say_why(&mut net, &what, x, y)
            );
            assert!(
                net.events(y).iter().any(|e| matches!(
                    e,
                    NodeEvent::EnrollmentFailed { id: i, npub, reason: "request_replaced" }
                        if *i == id && *npub == nx
                )),
                "{what}: the acceptance is rolled back"
            );
            talk(&mut net, x, y, &what);
            clean(&net, &what);
            runs += 1;
        }
    }
    // the same link again, after each end a request can have
    for how in [
        "gave up",
        "timed out",
        "rejected",
        "both removed",
        "removed under way",
    ] {
        let what = format!("the same link, {how}");
        let mut net = SimNet::unpaired(&["alice", "bob"], 5_200).expect("net");
        let (alice, bob) = (net.npub("alice"), net.npub("bob"));
        let (id, uri) = net
            .call("alice", |n, now| {
                n.create_link(&LinkOptions::default(), now)
            })
            .expect("create_link");
        net.run_for(60_000).expect("run");
        use_uri(&mut net, "bob", &uri);
        net.run_for(60_000).expect("run");
        let state = |net: &mut SimNet| net.n("bob").enrollment_state(&id, &alice).expect("state");
        assert_eq!(state(&mut net).as_deref(), Some("acknowledged"), "{what}");
        // while the request is open the link asks nothing new
        let before = net.n("bob").stat("enroll_requested");
        use_uri(&mut net, "bob", &uri);
        assert_eq!(net.n("bob").stat("enroll_requested"), before, "{what}");
        match how {
            "gave up" => give_up(&mut net, "bob", "alice"),
            "timed out" => net.run_for(15 * 86_400_000).expect("run"),
            "rejected" => {
                net.call("alice", |n, now| n.reject_request(&id, &bob, now))
                    .expect("reject");
                net.run_for(15 * 86_400_000).expect("run");
            }
            "removed under way" => {
                // Bob took Alice's answer; her node dies before the group
                let ai = net.idx("alice");
                net.n("alice")
                    .arm_crash(CrashPoint::EnrollAfterResponseDelivered);
                net.call("alice", |n, now| n.accept_request(&id, &bob, now))
                    .expect("accept");
                assert!(run_until(&mut net, 60_000, |n| !n.is_up(ai)), "{what}");
                assert_eq!(state(&mut net).as_deref(), Some("accepted"), "{what}");
                net.call("bob", |n, now| n.revoke_contact(&alice, now))
                    .expect("revoke");
                net.start(ai).expect("start");
                net.run_for(60_000).expect("run");
                net.call("alice", |n, now| n.revoke_contact(&bob, now))
                    .expect("revoke");
            }
            _ => {
                assert!(meet_accepting(&mut net, 300_000, "alice", "bob", 1));
                // and none while Alice is a contact
                use_uri(&mut net, "bob", &uri);
                assert_eq!(net.n("bob").stat("enroll_requested"), before, "{what}");
                net.call("alice", |n, now| n.revoke_contact(&bob, now))
                    .expect("revoke");
                net.call("bob", |n, now| n.revoke_contact(&alice, now))
                    .expect("revoke");
            }
        }
        use_uri(&mut net, "bob", &uri);
        assert_eq!(state(&mut net).as_deref(), Some("requested"), "{what}");
        net.run_for(60_000).expect("run");
        assert_eq!(
            net.n("alice")
                .enrollment_requests()
                .expect("requests")
                .iter()
                .map(|r| r.npub)
                .collect::<Vec<_>>(),
            [bob],
            "{what}: the new request waits for Alice"
        );
        let old = groups_with(&mut net, "bob", "alice").len();
        net.call("alice", |n, now| n.accept_request(&id, &bob, now))
            .expect("accept");
        assert!(
            (0..300).any(|_| {
                net.run_for(1_000).expect("run");
                open_ends(&mut net, "alice", "bob").is_empty()
                    && open_ends(&mut net, "bob", "alice").is_empty()
                    && groups_with(&mut net, "bob", "alice").len() == old + 1
            }),
            "{}",
            say_why(&mut net, &what, "alice", "bob")
        );
        assert_eq!(state(&mut net).as_deref(), Some("established"), "{what}");
        clean(&net, &what);
        runs += 1;
    }
    // of two requests of one npub only the newer counts, in whatever order
    // they arrive; the older is not shown
    for link_first in [false, true] {
        let what = format!("two requests, the link's first {link_first}");
        let mut net = SimNet::unpaired(&["alice", "bob"], 5_250).expect("net");
        let (bob, ai) = (net.npub("bob"), net.idx("alice"));
        let (il, ul) = net
            .call("alice", |n, now| {
                n.create_link(&LinkOptions::default(), now)
            })
            .expect("create_link");
        let (io, uo) = invite(&mut net, "alice", false);
        net.run_for(60_000).expect("run");
        let ((i1, u1), (i2, u2)) = if link_first {
            ((il, ul), (io, uo))
        } else {
            ((io, uo), (il, ul))
        };
        let listed = |net: &mut SimNet| {
            let r = net.n("alice").enrollment_requests().expect("requests");
            r.iter().map(|r| r.id).collect::<Vec<_>>()
        };
        use_uri(&mut net, "bob", &u1);
        net.run_for(60_000).expect("run");
        assert_eq!(listed(&mut net), [i1], "{what}");
        let first = net
            .log
            .iter()
            .find(|s| Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::EnrollReq))
            .cloned()
            .expect("the first request");
        give_up(&mut net, "bob", "alice");
        use_uri(&mut net, "bob", &u2);
        net.run_for(60_000).expect("run");
        assert_eq!(listed(&mut net), [i2], "{what}");
        // a copy of the first that took longer
        let from = net
            .session_of("bob", Role::Lane { n: 1 })
            .expect("bob's lane")
            .1
            .hash;
        let to = first.local_to.expect("resolved");
        net.inject_at(ai, to, from, &first.bytes).expect("inject");
        assert_eq!(listed(&mut net), [i2], "{what}: the late copy");
        assert!(matches!(
            net.call("alice", |n, now| n.accept_request(&i1, &bob, now)),
            Err(NodeError::Refused("no_pending_request"))
        ));
        assert!(
            meet_accepting(&mut net, 300_000, "alice", "bob", 1),
            "{}",
            say_why(&mut net, &what, "alice", "bob")
        );
        clean(&net, &what);
        runs += 1;
    }
    // Bob is told that Carol took the invitation, and asks through another:
    // neither the end of the first answer at Alice nor Bob's forgetting it a
    // minute later takes the key the second request needs
    let what = "answered, then another invitation";
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 5_260).expect("net");
    let (alice, bi) = (net.npub("alice"), net.idx("bob"));
    let (i1, u1) = invite(&mut net, "alice", false);
    let (_, u2) = invite(&mut net, "alice", false);
    net.run_for(60_000).expect("run");
    use_uri(&mut net, "carol", &u1);
    use_uri(&mut net, "bob", &u1);
    net.run_for(60_000).expect("run");
    // Bob's node hears the answer, his ACKs are lost
    net.drop_filter = Some(Box::new(move |s| {
        s.from == bi && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::Ack)
    }));
    let carol = net.npub("carol");
    net.call("alice", |n, now| n.accept_request(&i1, &carol, now))
        .expect("accept");
    assert!(run_until(&mut net, 60_000, |n| {
        n.n("bob").enrollment_state(&i1, &alice).expect("state") == Some("consumed".into())
    }));
    use_uri(&mut net, "bob", &u2);
    assert!(run_until(&mut net, 60_000, |n| {
        !n.n("alice").enrollment_requests().expect("r").is_empty()
    }));
    let stored = net.n("alice").db().claims().expect("claims");
    assert!(
        stored.iter().any(|c| c.id == i1 && c.state == "answered"),
        "{what}: the first answer is still out"
    );
    net.drop_filter = None;
    net.run_for(120_000).expect("run");
    let stored = net.n("alice").db().claims().expect("claims");
    assert!(
        stored.iter().any(|c| c.id == i1 && c.state == "closed"),
        "{what}: it ended"
    );
    assert!(
        meet_accepting(&mut net, 300_000, "alice", "bob", 1),
        "{}",
        say_why(&mut net, what, "alice", "bob")
    );
    clean(&net, what);
    runs += 1;
    // a one-time invitation takes one request of mine: said, not ignored
    let mut net = SimNet::unpaired(&["alice", "bob"], 5_300).expect("net");
    let (_, u) = invite(&mut net, "alice", false);
    net.run_for(60_000).expect("run");
    use_uri(&mut net, "bob", &u);
    net.run_for(60_000).expect("run");
    give_up(&mut net, "bob", "alice");
    assert!(matches!(
        net.call("bob", |n, now| n.use_invitation(&u, None, None, now)),
        Err(NodeError::Refused("invitation_used"))
    ));
    report(&format!(
        "CR9 asked again: {runs} runs; through another invitation, a link or the same link when the request given up had been accepted meanwhile (that acceptance rolled back, request_replaced), and through the same link after the request was given up, timed out, was rejected, or both removed the contact, established or under way: the new request waits for its owner and makes the contact within 300 s; of two requests only the newer is shown, whatever comes last; the end of an answer leaves the next request of the same lane its key; a one-time invitation asked through before is refused (invitation_used)"
    ));
}

// ------------------------------------------------------------------ CR7

/// CR7: random gaps, policies, losses, cuts and restarts; in half of the
/// runs one of the two had asked before and given that up.
#[test]
fn cr7_random() {
    let (mut met, mut restarts, mut given_up, mut late) = (0, 0, 0, 0);
    let runs = seeds(20);
    for seed in 0..runs {
        let mut r = Rng::new(0xD4_0000 + seed);
        let mut net = SimNet::unpaired(&["alice", "bob"], 4_800 + seed).expect("net");
        let (auto_a, auto_b) = (r.below(2) == 0, r.below(2) == 0);
        let (_, ua) = invite(&mut net, "alice", auto_a);
        let (_, ub) = invite(&mut net, "bob", auto_b);
        net.run_for(60_000).expect("run");
        net.faults.loss = r.unit() * 0.4;
        net.faults.dup = r.unit() * 0.2;
        net.faults.jitter_ms = r.below(3_000);
        // One of the two has asked the other before, through another
        // invitation or a link, and gives that up; the other's user may
        // have accepted it, before or after.
        let gave = r.below(2) == 0;
        let mut how = "";
        if gave {
            let (g, o) = if r.below(2) == 0 {
                ("alice", "bob")
            } else {
                ("bob", "alice")
            };
            let (id, uri) = if r.below(2) == 0 {
                invite(&mut net, o, false)
            } else {
                net.call(o, |n, now| n.create_link(&LinkOptions::default(), now))
                    .expect("create_link")
            };
            net.run_for(60_000).expect("run");
            use_uri(&mut net, g, &uri);
            let t = r.below(20_000);
            net.run_for(t).expect("run");
            let (ng, no) = (net.npub(g), net.npub(o));
            let accept = r.below(3);
            if accept == 1 {
                let _ = net.call(o, |n, now| n.accept_request(&id, &ng, now));
                let t = r.below(4) * r.below(200);
                net.run_for(t).expect("run");
            }
            // its first enrollment may be under way: then it goes on
            if net
                .n(g)
                .enrollment_state(&id, &no)
                .expect("state")
                .is_some_and(|s| s == "requested" || s == "acknowledged")
            {
                give_up(&mut net, g, o);
                given_up += 1;
                how = ", one gave up";
            }
            if accept == 2 {
                let _ = net.call(o, |n, now| n.accept_request(&id, &ng, now));
            }
            late += u64::from(net.n(o).db().is_active_peer(&ng).expect("peer"));
            let t = r.below(20_000);
            net.run_for(t).expect("run");
        }
        let what = format!(
            "seed {seed}, loss {:.2}, auto {auto_a}/{auto_b}{how}",
            net.faults.loss
        );
        let (first, second) = if r.below(2) == 0 {
            (("alice", &ub), ("bob", &ua))
        } else {
            (("bob", &ua), ("alice", &ub))
        };
        for (i, (w, u)) in [first, second].into_iter().enumerate() {
            if i == 1 {
                let gap = r.below(4) * r.below(5_000);
                net.run_for(gap).expect("run");
            }
            match net.call(w, |n, now| n.use_invitation(u, None, None, now)) {
                Ok(_) | Err(NodeError::Refused("already_contact")) => {}
                Err(e) => panic!("{what}: {e:?}"),
            }
        }
        for _ in 0..r.below(5) {
            let t = r.below(20_000);
            net.run_for(t).expect("run");
            if r.below(2) == 0 {
                let i = r.below(2) as usize;
                net.restart(i).expect("restart");
                restarts += 1;
            } else {
                let p = Partition {
                    from_ms: net.now,
                    until_ms: net.now + r.below(120_000),
                    side: [0].into(),
                };
                net.partitions.push(p);
            }
        }
        assert!(
            if gave {
                meet_accepting(&mut net, 7_200_000, "alice", "bob", 1)
            } else {
                meet(&mut net, 7_200_000, "alice", "bob")
            },
            "{}",
            say_why(&mut net, &what, "alice", "bob")
        );
        net.faults = Default::default();
        talk(&mut net, "alice", "bob", &what);
        clean(&net, &what);
        met += u64::from(crossed(&mut net).0 > 0);
    }
    assert!(met > 0, "both accepted in no run");
    assert!(given_up > 0 && late > 0, "nobody gave up a request in time");
    report(&format!(
        "CR7 random gaps, policies, losses to 40 %, duplicates, cuts, {restarts} restarts: {runs} runs, one contact each way, one 1:1 group, nothing left open; both had accepted in {met} runs; in {given_up} one of them had asked before and given that up, the other holding it accepted in {late}"
    ));
}

// ----------------------------------------------------------------- CR10

/// The ways one asks another.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Link,
    /// A one-time invitation whose policy is `ask`.
    Once,
    /// By npub: a request in its box (patch D10).
    Box,
}

/// What `of` gives out for `way`.
fn door(net: &mut SimNet, of: &str, way: Way) -> String {
    match way {
        Way::Link => {
            net.call(of, |n, now| n.create_link(&LinkOptions::default(), now))
                .expect("create_link")
                .1
        }
        Way::Once => invite(net, of, false).1,
        Way::Box => {
            net.call(of, |n, now| n.set_box_reading(BoxReading::Daily, now))
                .expect("box_reading");
            String::new()
        }
    }
}

fn ask(net: &mut SimNet, who: &str, whom: &str, way: Way, uri: &str) {
    if way == Way::Box {
        let p = net.npub(whom);
        let r = net
            .call(who, |n, now| n.search(&p, &SearchOptions::default(), now))
            .expect("search");
        assert!(matches!(r, SearchStart::Placed(_)));
    } else {
        use_uri(net, who, uri);
    }
}

/// Bob asks Alice, she accepts; one of the two gives that up when the other
/// holds it as a contact already, and asks anew.
fn left_under_way(first: Way, second: Way, group_made: bool, seed: u64) -> (u64, bool) {
    let what = format!("{first:?}, then {second:?}, group made {group_made}, seed {seed}");
    let mut net = SimNet::unpaired(&["alice", "bob"], seed).expect("net");
    let (x, y) = if seed.is_multiple_of(2) {
        ("alice", "bob")
    } else {
        ("bob", "alice")
    };
    let (nx, ny) = (net.npub(x), net.npub(y));
    // y asks x; x accepts
    let dx = door(&mut net, x, first);
    net.run_for(60_000).expect("run");
    use_uri(&mut net, y, &dx);
    assert!(
        run_until(&mut net, 60_000, |n| {
            n.n(x).enrollment_requests().expect("requests").len() == 1
        }),
        "{what}: asked"
    );
    let id = net.n(x).enrollment_requests().expect("requests")[0].id;
    // who leaves: x, once y has taken its answer; or y, once x has made the
    // group, whose Welcome y does not get
    let (leaver, holder) = if group_made { (y, x) } else { (x, y) };
    if group_made {
        let lane = net.n(y).db().peer_lanes().expect("peers").len();
        assert_eq!(lane, 0);
        let from = net.idx(x);
        // x's enrollment frames go through, what leaves its lane does not
        net.drop_filter = Some(Box::new(move |s| {
            s.from == from && s.kind != inim_node::DatagramKind::D2
        }));
    }
    net.call(x, |n, now| n.accept_request(&id, &ny, now))
        .expect("accept_request");
    let state = |n: &mut SimNet| -> String {
        if group_made {
            let c = n.n(x).db().claim(&id, &ny).expect("claim").expect("claim");
            c.state
        } else {
            let s = n.n(y).enrollment_state(&id, &nx).expect("state");
            s.unwrap_or_default()
        }
    };
    let want = if group_made { "welcomed" } else { "accepted" };
    assert!(
        run_until(&mut net, 120_000, |n| state(n) == want),
        "{what}: {} instead of {want}",
        state(&mut net)
    );
    // blocked and unblocked, or removed
    if (seed / 2).is_multiple_of(2) {
        give_up(&mut net, leaver, holder);
    } else {
        let p = net.npub(holder);
        net.call(leaver, |n, now| n.revoke_contact(&p, now))
            .expect("revoke_contact");
    }
    net.drop_filter = None;
    let gap = [0, 700, 10_000][seed as usize % 3];
    net.run_for(gap).expect("run");
    let dh = door(&mut net, holder, second);
    ask(&mut net, leaver, holder, second, &dh);
    let asked = net.now;
    let mut shown = false;
    let met = run_until(&mut net, 300_000, |n| {
        if second == Way::Box && (n.now - asked) % 30_000 < 1_000 {
            let _ = n.call(holder, |m, now| m.box_screen(true, now));
        }
        shown |= !n.n(holder).enrollment_requests().expect("r").is_empty();
        open_ends(n, x, y).is_empty()
            && open_ends(n, y, x).is_empty()
            && groups_with(n, x, y).len() == 1
            && groups_with(n, x, y) == groups_with(n, y, x)
    });
    assert!(met, "{}", say_why(&mut net, &what, x, y));
    assert!(!shown, "{what}: asked again what both had agreed to");
    let left = net.n(holder).stat("enroll_given_up");
    assert!(left > 0, "{what}: not by the rule");
    let took = net.now - asked;
    talk(&mut net, x, y, &what);
    clean(&net, &what);
    (took, x == "alice")
}

/// CR10: an enrollment given up when the other side holds its sender as a
/// contact already (found by the first expert, 2026-12-23): the new request
/// is later than the card the other holds, so it replaces what was begun,
/// without a question. On `main` the other side dropped it for good.
#[test]
fn cr10_given_up_under_way() {
    let (mut runs, mut worst) = (0, 0);
    for first in [Way::Link, Way::Once] {
        for second in [Way::Link, Way::Once, Way::Box] {
            for group_made in [false, true] {
                for s in 0..seeds(1) {
                    let seed = 9_900 + runs + 100 * s;
                    let (t, _) = left_under_way(first, second, group_made, seed);
                    worst = worst.max(t);
                    runs += 1;
                }
            }
        }
    }

    // Asked and accepted within one second: my own request, a second ahead
    // because it is my second to him, is no proof that I gave him up. (The
    // card in my answer is not older than it.)
    let mut ahead = 0;
    for i in 0..12u64 {
        let mut net = SimNet::unpaired(&["alice", "bob"], 9_960 + i).expect("net");
        let (la, lb) = (
            door(&mut net, "alice", Way::Link),
            door(&mut net, "bob", Way::Link),
        );
        net.run_for(60_000).expect("run");
        let whole = 1_000 - net.now % 1_000;
        net.run_for(whole).expect("run");
        // Bob's request leaves so that it arrives within Alice's second
        use_uri(&mut net, "bob", &la);
        net.run_for(i * 90).expect("run");
        use_uri(&mut net, "alice", &lb);
        give_up(&mut net, "alice", "bob");
        use_uri(&mut net, "alice", &lb);
        let nb = net.npub("bob");
        let open = |net: &mut SimNet| {
            let rs = net.n("alice").db().invite_ins().expect("in");
            let r = rs.iter().find(|r| r.state == "requested");
            r.map(|r| EnrollReq::decode(&r.request).expect("request").created_at)
        };
        let mine = open(&mut net).expect("open request");
        let accepted = run_until(&mut net, 5_000, |n| {
            n.n("alice").db().is_active_peer(&nb).expect("peer")
        });
        if accepted && mine > net.now / 1_000 {
            ahead += 1;
        }
        assert!(
            meet_accepting(&mut net, 300_000, "alice", "bob", 1),
            "{}",
            say_why(&mut net, &format!("one second, {i}"), "alice", "bob")
        );
        for w in ["alice", "bob"] {
            assert_eq!(net.n(w).stat("enroll_given_up"), 0, "{w}, {i}");
        }
        // what each holds of the other is not older than what it was asked
        let p = net.n("bob").db().peer_lanes().expect("peers");
        let card = ContactCard::decode(&p[0].card).expect("card");
        assert!(card.created_at >= mine || p[0].inviter == Some(nb), "{i}");
        clean(&net, "one second");
    }
    assert!(ahead > 0, "no request ahead of its acceptance");

    // The answer she gave up on arrives after her own request was accepted:
    // it takes nothing back.
    let mut net = SimNet::unpaired(&["alice", "bob"], 9_975).expect("net");
    let (la, lb) = (
        door(&mut net, "alice", Way::Link),
        door(&mut net, "bob", Way::Link),
    );
    let (na, nb) = (net.npub("alice"), net.npub("bob"));
    net.run_for(60_000).expect("run");
    let answer = |s: &inim_node::sim::Sent| {
        Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::EnrollResp)
    };
    net.drop_filter = Some(Box::new(answer));
    use_uri(&mut net, "bob", &la);
    net.run_for(20_000).expect("run");
    let id = net.n("alice").enrollment_requests().expect("requests")[0].id;
    net.call("alice", |n, now| n.accept_request(&id, &nb, now))
        .expect("accept_request");
    net.run_for(5_000).expect("run");
    let late = net.log.iter().rfind(|s| answer(s)).cloned();
    let late = late.expect("her answer");
    let from = net
        .session_of("alice", Role::Link { link_id: id })
        .expect("her link")
        .1
        .hash;
    give_up(&mut net, "alice", "bob");
    use_uri(&mut net, "alice", &lb);
    assert!(run_until(&mut net, 60_000, |n| {
        n.n("bob").db().is_active_peer(&na).expect("peer")
    }));
    let (to, local) = (net.idx("bob"), late.local_to.expect("resolved"));
    net.inject_at(to, local, from, &late.bytes).expect("inject");
    assert_eq!(net.n("bob").stat("enroll_resp_given_up"), 1);
    let claims = net.n("bob").db().claims().expect("claims");
    assert!(
        claims
            .iter()
            .any(|c| c.claimant == na && c.state == "accepted")
    );
    net.drop_filter = None;
    assert!(
        meet_accepting(&mut net, 300_000, "alice", "bob", 1),
        "{}",
        say_why(&mut net, "a late answer", "alice", "bob")
    );
    clean(&net, "a late answer");

    // My lane does not move while my own request to somebody I accepted is
    // open: made anew, it would read as given up.
    let mut net = SimNet::unpaired(&["alice", "bob"], 9_980).expect("net");
    let (x, y) = if net.npub("alice") < net.npub("bob") {
        ("alice", "bob")
    } else {
        ("bob", "alice")
    };
    let (lx, ly) = (door(&mut net, x, Way::Link), door(&mut net, y, Way::Link));
    net.run_for(60_000).expect("run");
    use_uri(&mut net, x, &ly);
    net.run_for(20_000).expect("run");
    use_uri(&mut net, y, &lx);
    let mut busy = 0;
    for _ in 0..300 {
        let ny = net.npub(y);
        let open = net.n(x).db().is_active_peer(&ny).expect("p") && !one_contact(&mut net, x, y);
        if open {
            match net.call(x, |n, now| n.migrate_lane(1, now)) {
                Err(NodeError::Refused("lane_busy")) => busy += 1,
                other => panic!("moved under way: {other:?}"),
            }
        }
        net.run_for(1_000).expect("run");
    }
    assert!(busy > 0 && one_contact(&mut net, x, y));
    net.call(x, |n, now| n.migrate_lane(1, now)).expect("moves");
    net.run_for(60_000).expect("run");
    talk(&mut net, x, y, "moved");
    for w in ["alice", "bob"] {
        assert_eq!(net.n(w).stat("enroll_given_up"), 0, "{w}");
    }

    report(&format!(
        "CR10 given up when the other holds it as a contact already, before the group and after it, asked again by a link, an invitation and npub: {runs} runs, one contact each way, one 1:1 group within {} s, no question; my own request a second ahead of my acceptance ({ahead} of 12 runs) is no such proof; a late answer to a request given up takes nothing back; the lane of an open crossing does not move",
        worst / 1_000
    ));
}

/// CR10, at random: either gives up at any moment before the enrollment is
/// established, up to three times, and asks again (the first expert's
/// campaign).
#[test]
fn cr10_random() {
    let (mut gave, mut held, mut late) = (0, 0, 0);
    // one seed alone with CROSSED_SEED set
    let one: Option<u64> = std::env::var("CROSSED_SEED")
        .ok()
        .and_then(|v| v.parse().ok());
    let runs = one.map_or(seeds(60), |_| 1);
    let from = one.unwrap_or(0);
    for seed in from..from + runs {
        let mut r = Rng::new(0x0E1_0000 + seed);
        let mut net = SimNet::unpaired(&["alice", "bob"], 10_200 + seed).expect("net");
        let la = door(&mut net, "alice", Way::Link);
        let lb = door(&mut net, "bob", Way::Link);
        net.run_for(60_000).expect("run");
        net.faults.loss = r.unit() * 0.4;
        net.faults.dup = r.unit() * 0.2;
        net.faults.jitter_ms = r.below(3_000);
        let mut how = String::new();
        for _ in 0..1 + r.below(3) {
            for (w, u) in [("alice", &lb), ("bob", &la)] {
                if r.below(4) != 0 {
                    match net.call(w, |n, now| n.use_invitation(u, None, None, now)) {
                        Ok(_) | Err(NodeError::Refused("already_contact")) => {
                            how += &format!(" {w} asks")
                        }
                        Err(e) => panic!("seed {seed}{how}: {w}: {e:?}"),
                    }
                }
                let t = r.below(8_000);
                net.run_for(t).expect("run");
            }
            let t = r.below(4) * r.below(10_000);
            net.run_for(t).expect("run");
            let (g, o) = if r.below(2) == 0 {
                ("alice", "bob")
            } else {
                ("bob", "alice")
            };
            let (pg, po) = (net.npub(g), net.npub(o));
            let begun = !open_ends(&mut net, g, o).is_empty();
            let established = [(g, po), (o, pg)].iter().any(|(w, p)| {
                let db = net.n(w).db();
                let claims = db.claims().expect("claims");
                let ins = db.invite_ins().expect("in");
                claims
                    .iter()
                    .any(|c| c.claimant == *p && c.state == "established")
                    || ins
                        .iter()
                        .any(|i| i.inviter == *p && i.state == "established")
            });
            if begun && !established {
                let there = net.n(o).db().is_active_peer(&pg).expect("p");
                gave += 1;
                held += u64::from(there);
                late += u64::from(!groups_with(&mut net, o, g).is_empty());
                give_up(&mut net, g, o);
                how += &format!(" {g} gives up (held {there})");
                let t = r.below(4) * r.below(10_000);
                net.run_for(t).expect("run");
                let u = if g == "alice" { &lb } else { &la };
                match net.call(g, |n, now| n.use_invitation(u, None, None, now)) {
                    Ok(_) | Err(NodeError::Refused("already_contact")) => how += " again",
                    Err(e) => panic!("seed {seed}{how}: {g}: {e:?}"),
                }
            }
            if r.below(3) == 0 {
                net.restart(r.below(2) as usize).expect("restart");
                how += " restart";
            }
        }
        if !how.contains("asks") {
            continue;
        }
        // the groups both have, the newest last; an earlier one stays when
        // it was finished on one side before the other gave it up
        let mut common: Vec<Vec<u8>> = Vec::new();
        let until = net.now + 7_200_000;
        let mut met = false;
        while !met && net.now < until {
            net.run_for(1_000).expect("run");
            for (w, o) in [("alice", "bob"), ("bob", "alice")] {
                let p = net.npub(o);
                for q in net.n(w).enrollment_requests().expect("requests") {
                    let _ = net.call(w, |n, now| n.accept_request(&q.id, &p, now));
                }
            }
            if !open_ends(&mut net, "alice", "bob").is_empty()
                || !open_ends(&mut net, "bob", "alice").is_empty()
            {
                continue;
            }
            let gb = groups_with(&mut net, "bob", "alice");
            for g in groups_with(&mut net, "alice", "bob") {
                if gb.contains(&g) && !common.contains(&g) {
                    common.push(g);
                }
            }
            met = !common.is_empty();
        }
        let what = format!("seed {seed}, loss {:.2}:{how}", net.faults.loss);
        assert!(met, "{}", say_why(&mut net, &what, "alice", "bob"));
        net.faults = Default::default();
        // one of them carries texts both ways
        for (i, g) in common.iter().enumerate() {
            say_now(&mut net, "alice", g, &format!("a{i}"));
            say_now(&mut net, "bob", g, &format!("b{i}"));
        }
        assert!(
            run_until(&mut net, 600_000, |n| common.iter().enumerate().any(
                |(i, g)| {
                    let has = |n: &mut SimNet, w: &str, t: String| {
                        texts(n, w, g).iter().any(|(_, x)| *x == t)
                    };
                    has(n, "alice", format!("b{i}")) && has(n, "bob", format!("a{i}"))
                }
            )),
            "{what}: no text each way"
        );
        clean(&net, &what);
    }
    assert!(
        held > 0 || one.is_some(),
        "the other held it as a contact in no run"
    );
    report(&format!(
        "CR10 random: {runs} runs with losses to 40 % and restarts, {gave} times given up under way and asked again, {held} of them with the other holding a contact, {late} with its group made: one group both have, nothing left open"
    ));
}

// ------------------------------------------------------------------ RV1

/// RV1: a contact whose access I revoked, whom the router still lets
/// through (as the fork did before 0024, D4 finding 2): nothing of it reaches me.
#[test]
fn rv1_revoked_let_through() {
    for block in [false, true] {
        let what = if block { "blocked" } else { "revoked" };
        let mut net = SimNet::unpaired(&["alice", "bob", "dave"], 4_900).expect("net");
        for p in ["bob", "dave"] {
            let (_, u) = invite(&mut net, "alice", true);
            use_uri(&mut net, p, &u);
            assert!(meet(&mut net, 300_000, "alice", p));
        }
        talk(&mut net, "alice", "bob", "before");
        let group = groups_with(&mut net, "alice", "bob")[0].clone();
        let three = group_of(&mut net, "alice", &["bob", "dave"]);
        let (ai, bi) = (net.idx("alice"), net.idx("bob"));
        let from = net
            .session_of("bob", Role::Lane { n: 1 })
            .expect("bob's lane")
            .1
            .hash;
        let al = net
            .session_of("alice", Role::Lane { n: 1 })
            .expect("alice's lane")
            .0;
        // Bob writes; what he sends does not arrive yet.
        let cut = Partition {
            from_ms: net.now,
            until_ms: net.now + 5_000,
            side: [ai].into(),
        };
        net.partitions.push(cut);
        let k = net.log.len();
        for i in 0..5 {
            say_now(&mut net, "bob", &group, &format!("after {i}"));
        }
        let k3 = net.log.len();
        say_now(&mut net, "bob", &three, "after, to three");
        net.run_for(4_000).expect("run");
        let of = |net: &SimNet, r: std::ops::Range<usize>| -> Vec<Vec<u8>> {
            net.log[r]
                .iter()
                .filter(|s| s.from == bi && s.to == Some(ai))
                .map(|s| s.bytes.clone())
                .collect()
        };
        let end = net.log.len();
        let sent = of(&net, k..end);
        let sent3 = of(&net, k3..end);
        assert!(sent.len() >= 5, "{what}: Bob sent {}", sent.len());
        let bob = net.npub("bob");
        net.call("alice", |n, now| {
            if block {
                n.block(&bob, now)
            } else {
                n.revoke_contact(&bob, now)
            }
        })
        .expect("revoke");
        net.run_for(60_000).expect("run");
        let had = texts(&mut net, "alice", &group).len() + texts(&mut net, "alice", &three).len();
        let _ = net.events("alice");
        // The router hands it over: from the Destination he had, and what
        // he wrote in our 1:1 group from another one of his (an older lane
        // of his kept open).
        for b in &sent {
            net.inject_at(ai, al, from, b).expect("inject");
        }
        for b in sent.iter().filter(|b| !sent3.contains(b)) {
            net.inject_at(ai, al, [0xB0; 32], b).expect("inject");
        }
        net.run_for(5_000).expect("run");
        assert_eq!(
            texts(&mut net, "alice", &group).len() + texts(&mut net, "alice", &three).len(),
            had,
            "{what}"
        );
        let ev = net.events("alice");
        assert!(ev.is_empty(), "{what}: events {ev:?}");
        let dropped = net.n("alice").stat("dropped_revoked");
        assert!(dropped >= sent.len() as u64, "{what}: dropped {dropped}");
        // The others in the lane go on; Bob comes back with a new
        // enrollment only.
        talk(&mut net, "alice", "dave", "after");
        if block {
            net.call("alice", |n, now| n.unblock(&bob, now))
                .expect("unblock");
        }
        let (_, u) = invite(&mut net, "alice", true);
        let r = net.call("bob", |n, now| n.use_invitation(&u, None, None, now));
        assert!(
            matches!(r, Ok(_) | Err(NodeError::Refused("already_contact"))),
            "{what}: {r:?}"
        );
        clean(&net, what);
    }
    report(
        "RV1 a revoked and a blocked contact whose datagrams the router still hands over, from the Destination it had (1:1 group and a group of three) and from another (1:1): no text, no event, dropped_revoked counted; the lane's other contact talks on",
    );
}

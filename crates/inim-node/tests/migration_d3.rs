//! Phase 4 WP4 patch D3: a lane migration that an unanswered offer or an
//! unanswered request to a public link does not hold, on the simulated
//! network through ADR-025's actions and events only. Rows MG1 and MG2 of
//! docs/plans/p4-test-matrix.md (ADR-005 "Implementation notes (patch D3)",
//! finding 2 of patch D2); no register row closes here.
//!
//! MG1: the offer goes out again with the lane's new card, the link request
//! is rebuilt with it and replaces the old one at the link.
//! MG2: a link that accepted the old request while its answer could not
//! arrive rolls the acceptance back and queues the new request.
mod support;

use inim_node::db::{OfferPolicy, PeerLaneRow};
use inim_node::sim::{SimNet, card_hash};
use inim_node::{InviteOptions, LinkOptions, NodeEvent, Npub};
use inim_transport_api::{ActionKind, LocalId, Role};
use inim_wire::contact::{ContactCard, EnrollReq};
use inim_wire::{Frame, FrameType};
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

fn enroll(net: &mut SimNet, inviter: &str, invitee: &str) {
    let (id, uri) = net
        .call(inviter, |n, now| n.create_invitation(&opts(), now))
        .expect("create_invitation");
    net.call(invitee, |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use_invitation");
    assert!(
        run_until(net, 300_000, |n| established(n, inviter, invitee, &id)
            && rotated(n, inviter, invitee)),
        "{inviter} → {invitee}"
    );
}

fn peer(net: &mut SimNet, who: &str, other: &str) -> Option<PeerLaneRow> {
    let o = net.npub(other);
    net.n(who)
        .db()
        .peer_lanes()
        .expect("peer lanes")
        .into_iter()
        .find(|p| p.npub == o)
}

fn peer_card_hash(net: &mut SimNet, who: &str, other: &str) -> Option<[u8; 32]> {
    peer(net, who, other)
        .and_then(|p| ContactCard::decode(&p.card).ok())
        .map(|c| card_hash(&c))
}

fn lane(net: &SimNet, who: &str, n: u8) -> (LocalId, [u8; 32]) {
    let (id, s) = net.session_of(who, Role::Lane { n }).expect("lane");
    (id, s.hash)
}

fn one_to_one(net: &mut SimNet, a: &str, b: &str) -> Vec<u8> {
    let bn = net.npub(b);
    net.n(a)
        .group_of_two_for_test(&bn)
        .expect("groups")
        .expect("a 1:1 group")
}

fn has_text(net: &mut SimNet, who: &str, g: &[u8], text: &str) -> usize {
    texts(net, who, g).iter().filter(|(_, t)| t == text).count()
}

/// One message each way in `g` between `a` and `b`, delivered once.
fn talk_in(net: &mut SimNet, g: &[u8], a: &str, b: &str, tag: &str) {
    let ta = format!("{tag}: {a} to {b}");
    let tb = format!("{tag}: {b} to {a}");
    say_now(net, a, g, &ta);
    say_now(net, b, g, &tb);
    assert!(
        run_until(net, 600_000, |n| has_text(n, b, g, &ta) > 0
            && has_text(n, a, g, &tb) > 0),
        "{tag}: not delivered"
    );
    assert_eq!(has_text(net, b, g, &ta), 1, "{tag}");
    assert_eq!(has_text(net, a, g, &tb), 1, "{tag}");
}

/// `owner`'s link, used by `requester`; its request queued at the owner
/// and acknowledged at the requester.
fn link_request(net: &mut SimNet, owner: &str, requester: &str) -> [u8; 16] {
    let o = LinkOptions {
        lifetime_s: None,
        name: None,
    };
    let (id, uri) = net
        .call(owner, |n, now| n.create_link(&o, now))
        .expect("create_link");
    net.call(requester, |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use_invitation");
    let (r, on) = (net.npub(requester), net.npub(owner));
    assert!(run_until(net, 120_000, |n| n
        .n(owner)
        .db()
        .claim(&id, &r)
        .expect("claim")
        .is_some_and(|c| c.state == "pending")
        && n.n(requester)
            .enrollment_state(&id, &on)
            .expect("state")
            .as_deref()
            == Some("acknowledged")));
    id
}

/// The card hash of `requester`'s request stored at `owner`'s link.
fn stored_request_hash(
    net: &mut SimNet,
    owner: &str,
    link: &[u8; 16],
    requester: &str,
) -> Option<[u8; 32]> {
    let r = net.npub(requester);
    net.n(owner)
        .db()
        .claim(link, &r)
        .expect("claim")
        .and_then(|c| EnrollReq::decode(&c.request).ok())
        .map(|q| card_hash(&q.card))
}

fn quiet(net: &SimNet, e8: bool, what: &str) {
    if !e8 {
        assert!(net.refusals.is_empty(), "{what}: E8 {:?}", net.refusals);
    }
    assert_eq!(net.status5, 0, "{what}: E2");
    assert_eq!(net.mismatches, 0, "{what}: E6");
}

// ------------------------------------------------------------------ MG1

#[test]
fn mg1_migration_offers_and_link_requests() {
    let mut net = SimNet::unpaired(&["alice", "carol", "frank", "erin"], 606).expect("net");
    for (who, p) in [("carol", OfferPolicy::Ask), ("frank", OfferPolicy::Ask)] {
        net.call(who, |n, now| n.set_offer_policy(p, now))
            .expect("policy");
        enroll(&mut net, "alice", who);
    }
    let (cn, fnp): (Npub, Npub) = (net.npub("carol"), net.npub("frank"));
    let m = vec![cn, fnp];
    let op = net
        .call("alice", |n, now| n.create_group("mg1", &m, &[], now))
        .expect("create_group");
    let mut g = None;
    assert!(run_until(&mut net, 300_000, |n| {
        if g.is_none() {
            g = n.events("alice").into_iter().find_map(|e| match e {
                NodeEvent::GroupCreated { op: o, group } if o == op => Some(group),
                _ => None,
            });
        }
        g.is_some()
    }));
    let g = g.expect("group");
    let held = |n: &mut SimNet, who: &str, from: Npub| {
        n.n(who)
            .pending_offers()
            .expect("pending")
            .iter()
            .any(|(x, _)| *x == from)
    };
    assert!(
        run_until(&mut net, 600_000, |n| held(n, "frank", cn)
            && held(n, "carol", fnp)),
        "the offers held"
    );
    let link = link_request(&mut net, "erin", "carol");
    let (old, old_hash) = lane(&net, "carol", 1);
    assert!(
        net.n("carol")
            .db()
            .offers_out()
            .expect("offers")
            .iter()
            .any(|o| o.npub == fnp && o.local_id == old),
        "Carol's offer to Frank in her lane 1"
    );
    let ci = net.idx("carol");
    let (s0, t0) = (net.log.len(), net.now);
    let new = net
        .call("carol", |n, now| n.migrate_lane(1, now))
        .expect("migrated at the first call");
    let new_hash = lane(&net, "carol", 1).1;
    assert_ne!(new_hash, old_hash);
    assert!(lane(&net, "carol", 1).0 == new);

    // the offer, with the new card
    let offer_hash = |n: &mut SimNet| {
        n.n("frank")
            .db()
            .offer_in(&cn)
            .expect("offer in")
            .and_then(|o| ContactCard::decode(&o.card).ok())
            .map(|c| card_hash(&c))
    };
    assert!(
        run_until(&mut net, 60_000, |n| offer_hash(n) == Some(new_hash)),
        "Frank's held offer names the new Destination"
    );
    let t_offer = net.now - t0;

    // the link request, rebuilt, after E3 of the new list with its kAB
    let ei = net.idx("erin");
    let (le, _) = net
        .session_of("erin", Role::Link { link_id: link })
        .map(|(id, s)| (id, s.hash))
        .expect("Erin's link Destination");
    let a0 = net.actions.len();
    assert!(
        run_until(&mut net, 120_000, |n| stored_request_hash(
            n, "erin", &link, "carol"
        ) == Some(new_hash)),
        "Erin's stored request names the new Destination"
    );
    let _ = a0;
    assert_eq!(net.n("erin").stat("link_request_replaced"), 1);
    let en = net.npub("erin");
    let kab = net
        .n("carol")
        .db()
        .invite_in(&link, &en)
        .expect("row")
        .expect("Carol's request")
        .kab_pub;
    let t_req = net.log[s0..]
        .iter()
        .find(|s| {
            s.from == ci
                && s.local_from == new
                && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::EnrollReq)
        })
        .map(|s| s.at)
        .expect("the rebuilt request sent");
    let t_pub = net
        .publications
        .iter()
        .find(|p| p.node == ci && p.id == new && p.keys.contains(&kab))
        .map(|p| p.at)
        .expect("the new list with kAB published");
    assert!(t_req >= t_pub, "request at {t_req}, E3 at {t_pub}");
    let at_link: Vec<(ActionKind, Option<[u8; 32]>)> = net
        .actions
        .iter()
        .filter(|a| a.node == ei && a.id == le && a.at >= t0)
        .filter(|a| matches!(a.kind, ActionKind::A5 | ActionKind::A6))
        .map(|a| (a.kind, a.remote))
        .collect();
    assert!(
        at_link.contains(&(ActionKind::A6, Some(old_hash)))
            && at_link.contains(&(ActionKind::A5, Some(new_hash))),
        "Erin's link Destination: A6 old, A5 new: {at_link:?}"
    );

    // both accepted: peers and contacts at the new Destination
    net.call("frank", |n, now| n.accept_offer(&cn, now))
        .expect("Frank accepts");
    net.call("carol", |n, now| n.accept_offer(&fnp, now))
        .expect("Carol accepts");
    assert!(run_until(&mut net, 600_000, |n| peer(n, "carol", "frank")
        .is_some()
        && peer_card_hash(n, "frank", "carol") == Some(new_hash)));
    net.call("erin", |n, now| n.accept_request(&link, &cn, now))
        .expect("Erin accepts");
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "erin", "carol", &link
    )));
    assert_eq!(peer_card_hash(&mut net, "erin", "carol"), Some(new_hash));
    talk_in(&mut net, &g, "carol", "frank", "MG1 group");
    let ce = one_to_one(&mut net, "carol", "erin");
    talk_in(&mut net, &ce, "carol", "erin", "MG1 link");
    assert!(run_until(&mut net, 600_000, |n| peer_card_hash(
        n, "alice", "carol"
    ) == Some(new_hash)));
    quiet(&net, false, "MG1");
    report(&format!(
        "MG1 migration with an unanswered offer and link request: migrated at the first call; Frank's held offer named the new Destination {t_offer} ms later; the request rebuilt and sent {} ms after the new list with kAB was published, replacing the old one at Erin's link (A6 old, A5 new); Frank and Carol peers, Carol and Erin established, messages both ways; Alice's card of Carol updated",
        t_req - t_pub
    ));
}

// ------------------------------------------------------------------ MG2

#[test]
fn mg2_accepted_link_request_replaced() {
    let mut net = SimNet::unpaired(&["carol", "erin"], 607).expect("net");
    let link = link_request(&mut net, "erin", "carol");
    let (ci, ei) = (net.idx("carol"), net.idx("erin"));
    let cn = net.npub("carol");
    let (_, old_hash) = lane(&net, "carol", 1);
    net.drop_filter = Some(Box::new(move |s| {
        s.from == ei
            && s.to == Some(ci)
            && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::EnrollResp)
    }));
    net.call("erin", |n, now| n.accept_request(&link, &cn, now))
        .expect("accept");
    assert!(run_until(&mut net, 60_000, |n| n
        .n("erin")
        .db()
        .claim(&link, &cn)
        .expect("claim")
        .is_some_and(|c| c.state == "accepted")));
    net.run_for(20_000).expect("run");
    let en = net.npub("erin");
    assert_eq!(
        net.n("carol")
            .enrollment_state(&link, &en)
            .expect("state")
            .as_deref(),
        Some("acknowledged"),
        "the answer never arrived"
    );
    let (el, _) = lane(&net, "erin", 1);
    let (le, _) = net
        .session_of("erin", Role::Link { link_id: link })
        .map(|(id, s)| (id, s.hash))
        .expect("link Destination");
    let _ = net.events("erin");
    let t0 = net.now;
    net.call("carol", |n, now| n.migrate_lane(1, now))
        .expect("migrated");
    let new_hash = lane(&net, "carol", 1).1;
    assert!(
        run_until(&mut net, 120_000, |n| stored_request_hash(
            n, "erin", &link, "carol"
        ) == Some(new_hash)
            && n.n("erin")
                .db()
                .claim(&link, &cn)
                .expect("claim")
                .is_some_and(|c| c.state == "pending")),
        "the new request queued"
    );
    let failed: Vec<&'static str> = net
        .events("erin")
        .into_iter()
        .filter_map(|e| match e {
            NodeEvent::EnrollmentFailed { npub, reason, .. } if npub == cn => Some(reason),
            _ => None,
        })
        .collect();
    assert_eq!(failed, vec!["request_replaced"]);
    assert!(peer(&mut net, "erin", "carol").is_none(), "no contact row");
    assert!(
        net.n("erin")
            .enrollment_requests()
            .expect("requests")
            .iter()
            .any(|r| r.id == link && r.npub == cn),
        "listed again"
    );
    let a6: Vec<LocalId> = net
        .actions
        .iter()
        .filter(|a| {
            a.node == ei && a.at >= t0 && a.kind == ActionKind::A6 && a.remote == Some(old_hash)
        })
        .map(|a| a.id)
        .collect();
    assert!(
        a6.contains(&el) && a6.contains(&le),
        "A6 for the old lane: {a6:?}"
    );
    net.drop_filter = None;
    net.call("erin", |n, now| n.accept_request(&link, &cn, now))
        .expect("accept again");
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "erin", "carol", &link
    )));
    assert_eq!(peer_card_hash(&mut net, "erin", "carol"), Some(new_hash));
    let g = one_to_one(&mut net, "carol", "erin");
    talk_in(&mut net, &g, "carol", "erin", "MG2");
    quiet(&net, true, "MG2");
    report(
        "MG2 an accepted link request whose answer could not arrive: Carol migrated, her new request reached Erin, the acceptance rolled back (request_replaced, no contact row, A6 for the old lane at her lane and link Destination) and the new one queued; accepted again: established at the new Destination, messages both ways",
    );
}

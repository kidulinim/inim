//! Phase 4 WP4 patch D1: the two owner decisions of 2026-12-20 in the node,
//! on the simulated network, through the actions and events of ADR-025
//! only. Rows RQ1 and RF1 of docs/plans/p4-test-matrix.md (with the
//! amendments of EN7 and RT4 made with them); no register row closes here.
//!
//! RQ1: a request (one-time invitation or link) leaves only after E3 of its
//! lane's client-list version that holds `kAB_pub`, so the inviter's answer
//! finds that lane's LeaseSet with its key; an A3 that an enrollment waits
//! for and that the transport refused goes out again.
//! RF1: a refused A5 is matched to its peer by E8's `remote`, at any time
//! (no window), and goes out again with the peer's current credential; a
//! refused A6 fails only the revocation of its `remote`.
mod support;

use std::collections::BTreeSet;

use inim_i2cp::keys::x25519_public;
use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_node::sim::{SimNet, SimSession};
use inim_node::{FIRST_RETRY_MS, InviteOptions, LinkOptions, RevocationState};
use inim_transport_api::{Action, ActionKind, LocalId, Refusal, Role};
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

fn in_state(net: &mut SimNet, invitee: &str, id: &[u8; 16], inviter: &str) -> Option<String> {
    let a = net.npub(inviter);
    if !net.is_up(net.idx(invitee)) {
        return None;
    }
    net.n(invitee).enrollment_state(id, &a).expect("state")
}

fn claim_state(net: &mut SimNet, inviter: &str, id: &[u8; 16], claimant: &str) -> Option<String> {
    let b = net.npub(claimant);
    if !net.is_up(net.idx(inviter)) {
        return None;
    }
    net.n(inviter)
        .db()
        .claim(id, &b)
        .expect("claim")
        .map(|c| c.state)
}

fn established(net: &mut SimNet, inviter: &str, invitee: &str, id: &[u8; 16]) -> bool {
    in_state(net, invitee, id, inviter).as_deref() == Some("established")
        && claim_state(net, inviter, id, invitee).as_deref() == Some("established")
}

/// A one-time invitation of `inviter`, its enrollment Destination's list
/// published (a lookup before it fails, which is not this patch's).
fn invite(net: &mut SimNet, inviter: &str) -> ([u8; 16], String) {
    let r = net
        .call(inviter, |n, now| n.create_invitation(&opts(), now))
        .expect("create_invitation");
    assert!(run_until(net, 60_000, |n| n
        .session_of(inviter, Role::Enrollment)
        .is_some_and(|(_, s)| !s.published.is_empty())));
    r
}

fn use_uri(net: &mut SimNet, who: &str, uri: &str) -> [u8; 16] {
    net.call(who, |n, now| n.use_invitation(uri, None, None, now))
        .expect("use_invitation")
}

fn enroll(net: &mut SimNet, inviter: &str, invitee: &str) {
    let (id, uri) = invite(net, inviter);
    use_uri(net, invitee, &uri);
    assert!(
        run_until(net, 300_000, |n| established(n, inviter, invitee, &id)
            && rotated(n, inviter, invitee)),
        "{inviter} → {invitee}"
    );
    // The rotation's A5 handed out and taken.
    net.run_for(5_000).expect("run");
}

fn lane(net: &SimNet, who: &str, n: u8) -> (LocalId, SimSession) {
    let (id, s) = net
        .session_of(who, Role::Lane { n })
        .unwrap_or_else(|| panic!("{who} has no lane {n}"));
    (id, s.clone())
}

/// The times of `who`'s frames of type `t` sent since log index `since`.
fn sent_at(net: &SimNet, who: &str, t: FrameType, since: usize) -> Vec<u64> {
    let f = net.idx(who);
    net.log[since..]
        .iter()
        .filter(|s| s.from == f)
        .filter(|s| Frame::decode(&s.bytes).is_ok_and(|fr| fr.t == t))
        .map(|s| s.at)
        .collect()
}

/// The A3s of `who` on `id` with keys, from action index `since`: (at,
/// version).
fn a3s(net: &SimNet, who: &str, id: LocalId, since: usize) -> Vec<(u64, u64)> {
    let i = net.idx(who);
    net.actions[since..]
        .iter()
        .filter(|a| a.node == i && a.id == id && a.kind == ActionKind::A3 && a.size > 0)
        .map(|a| (a.at, a.version.expect("an A3 has a version")))
        .collect()
}

/// When `who`'s `id` first published a version ≥ `v`.
fn published_at(net: &SimNet, who: &str, id: LocalId, v: u64) -> Option<u64> {
    let i = net.idx(who);
    net.publications
        .iter()
        .filter(|p| p.node == i && p.id == id && p.version >= v)
        .map(|p| p.at)
        .min()
}

fn one_to_one(net: &mut SimNet, a: &str, b: &str) -> Vec<u8> {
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
    assert_eq!(out.len(), 1, "one 1:1 group of {a} and {b}");
    out.remove(0)
}

/// One message each way in the 1:1 group of `a` and `b`, delivered once.
fn talk(net: &mut SimNet, a: &str, b: &str, tag: &str) {
    let g = one_to_one(net, a, b);
    let ta = format!("{tag}: {a} to {b}");
    let tb = format!("{tag}: {b} to {a}");
    say_now(net, a, &g, &ta);
    say_now(net, b, &g, &tb);
    assert!(
        run_until(net, 600_000, |n| {
            texts(n, b, &g).iter().any(|(_, t)| *t == ta)
                && texts(n, a, &g).iter().any(|(_, t)| *t == tb)
        }),
        "{tag}: messages not delivered"
    );
    assert_eq!(
        texts(net, b, &g).iter().filter(|(_, t)| *t == ta).count(),
        1
    );
    assert_eq!(
        texts(net, a, &g).iter().filter(|(_, t)| *t == tb).count(),
        1
    );
}

/// No E2, no E6, and every E8 one of `injected` (node, action).
fn contract(net: &SimNet, injected: &[(usize, ActionKind)], what: &str) {
    assert_eq!(net.status5, 0, "{what}: E2");
    assert_eq!(net.mismatches, 0, "{what}: E6");
    for r in &net.refusals {
        assert!(injected.contains(&(r.node, r.action)), "{what}: E8 {r:?}");
    }
}

/// The only E8 for an A5 was node `i`'s first A5 since action `a0` that
/// `pick` selects; the same A5 (Destination, remote, key) came again no
/// earlier than `FIRST_RETRY_MS` later; any other E8 is an A7 of `i`'s
/// refused `UnknownRemote` before that. Returns (the delay, the A7s
/// refused).
fn a5_again(
    net: &SimNet,
    i: usize,
    a0: usize,
    pick: impl Fn(&inim_node::sim::ActionRecord) -> bool,
    what: &str,
) -> (u64, usize) {
    let a5r: Vec<_> = net
        .refusals
        .iter()
        .filter(|r| r.action == ActionKind::A5)
        .collect();
    assert_eq!(a5r.len(), 1, "{what}: {:?}", net.refusals);
    let r = a5r[0];
    assert_eq!(r.node, i, "{what}");
    let a5: Vec<_> = net.actions[a0..]
        .iter()
        .filter(|a| a.node == i && a.kind == ActionKind::A5 && pick(a))
        .collect();
    assert!(a5.len() >= 2, "{what}: {a5:?}");
    assert_eq!(a5[0].at, r.at, "{what}: the refused one");
    assert!(
        a5[1].at >= r.at + FIRST_RETRY_MS,
        "{what}: after the backoff"
    );
    assert_eq!(
        (a5[1].id, a5[1].remote, a5[1].cred),
        (a5[0].id, a5[0].remote, a5[0].cred),
        "{what}: the same A5"
    );
    let a7: Vec<_> = net
        .refusals
        .iter()
        .filter(|x| x.action == ActionKind::A7)
        .collect();
    assert!(
        a7.iter()
            .all(|x| x.node == i && x.reason == Refusal::UnknownRemote && x.at < a5[1].at),
        "{what}: {a7:?}"
    );
    (a5[1].at - r.at, a7.len())
}

// ------------------------------------------------------------------ RQ1

/// RQ1 (owner decision 2026-12-20; ADR-005 step 4): the request waits for
/// E3 of its lane's version that holds `kAB_pub` — a one-time invitation,
/// a link, a restart before that E3 (with the start's A3 refused too) —
/// and an A3 an enrollment waits for,
/// refused by the transport, goes out again (the requester's with `kAB`,
/// the inviter's with `kBA`).
#[test]
fn rq1_request_after_e3() {
    // (a) one-time invitation, publication delay 6.5 s
    let mut net = SimNet::unpaired(&["alice", "bob"], 501).expect("net");
    net.publish_delay_ms = 6_500;
    let (id, uri) = invite(&mut net, "alice");
    let (bl, _) = lane(&net, "bob", 1);
    let (s0, a0) = (net.log.len(), net.actions.len());
    use_uri(&mut net, "bob", &uri);
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    )));
    let (t_a3, v) = a3s(&net, "bob", bl, a0)[0];
    let t_pub = published_at(&net, "bob", bl, v).expect("published");
    let t_req = sent_at(&net, "bob", FrameType::EnrollReq, s0)[0];
    assert!(t_pub >= t_a3 + 6_500, "the publication delay");
    assert!(t_req >= t_pub, "request at {t_req}, E3 at {t_pub}");
    assert_eq!(net.n("bob").stat("enroll_request_sent"), 1);
    assert!(
        net.off_list.is_empty(),
        "lookups off a list: {:?}",
        net.off_list
    );
    talk(&mut net, "alice", "bob", "RQ1 one-time");
    contract(&net, &[], "RQ1 one-time");
    let wait_once = t_req - t_a3;

    // (b) a link, publication delay 6.5 s
    let mut net = SimNet::unpaired(&["alice", "carol"], 502).expect("net");
    net.publish_delay_ms = 6_500;
    let lo = LinkOptions {
        lifetime_s: None,
        name: None,
    };
    let (lid, luri) = net
        .call("alice", |n, now| n.create_link(&lo, now))
        .expect("create_link");
    let ai = net.idx("alice");
    assert!(run_until(&mut net, 60_000, |n| n.nodes[ai]
        .sessions
        .values()
        .any(
            |s| matches!(s.role, Role::Link { .. }) && !s.published.is_empty()
        )));
    let (cl, _) = lane(&net, "carol", 1);
    let (s0, a0) = (net.log.len(), net.actions.len());
    use_uri(&mut net, "carol", &luri);
    assert!(run_until(&mut net, 120_000, |n| claim_state(
        n, "alice", &lid, "carol"
    )
    .as_deref()
        == Some("pending")));
    let (t_a3, v) = a3s(&net, "carol", cl, a0)[0];
    let t_pub = published_at(&net, "carol", cl, v).expect("published");
    let t_req = sent_at(&net, "carol", FrameType::EnrollReq, s0)[0];
    assert!(
        t_req >= t_pub && t_pub >= t_a3 + 6_500,
        "link: request before E3"
    );
    let c = net.npub("carol");
    net.call("alice", |n, now| n.accept_request(&lid, &c, now))
        .expect("accept");
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "carol", &lid
    )));
    assert!(
        net.off_list.is_empty(),
        "lookups off a list: {:?}",
        net.off_list
    );
    talk(&mut net, "alice", "carol", "RQ1 link");
    contract(&net, &[], "RQ1 link");
    let wait_link = t_req - t_a3;

    // (c) the requester restarts 1 s after using it, before that E3
    let mut net = SimNet::unpaired(&["alice", "bob"], 503).expect("net");
    net.publish_delay_ms = 6_500;
    let (id, uri) = invite(&mut net, "alice");
    let bi = net.idx("bob");
    let (bl, _) = lane(&net, "bob", 1);
    let s0 = net.log.len();
    use_uri(&mut net, "bob", &uri);
    net.run_for(1_000).expect("run");
    assert!(sent_at(&net, "bob", FrameType::EnrollReq, s0).is_empty());
    let (s1, a1) = (net.log.len(), net.actions.len());
    let t_start = net.now;
    net.restart(bi).expect("restart");
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    )));
    let (_, v) = a3s(&net, "bob", bl, a1)[0];
    let t_pub = published_at(&net, "bob", bl, v).expect("published after the start");
    let reqs = sent_at(&net, "bob", FrameType::EnrollReq, s1);
    assert!(
        reqs[0] >= t_pub && t_pub >= t_start + 6_500,
        "restart: request before E3"
    );
    assert_eq!(net.n("bob").stat("enroll_request_sent"), 1);
    talk(&mut net, "alice", "bob", "RQ1 restart");
    contract(&net, &[], "RQ1 restart");

    // (d) the same restart, the start's A3 of that lane refused: it comes
    // again (the request after a start still waits for that lane's version)
    let mut net = SimNet::unpaired(&["alice", "bob"], 506).expect("net");
    net.publish_delay_ms = 6_500;
    let (id, uri) = invite(&mut net, "alice");
    let bi = net.idx("bob");
    let (bl, _) = lane(&net, "bob", 1);
    let s0 = net.log.len();
    use_uri(&mut net, "bob", &uri);
    net.run_for(1_000).expect("run");
    assert!(sent_at(&net, "bob", FrameType::EnrollReq, s0).is_empty());
    let (s1, a1) = (net.log.len(), net.actions.len());
    let mut refused = false;
    net.refuse_filter = Some(Box::new(move |i, a| {
        let Action::SetClients { id, keys, .. } = a else {
            return false;
        };
        if i != bi || *id != bl || keys.is_empty() || refused {
            return false;
        }
        refused = true;
        true
    }));
    net.restart(bi).expect("restart");
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    )));
    assert_eq!(net.refusals.len(), 1, "{:?}", net.refusals);
    let r = net.refusals[0].clone();
    assert_eq!((r.node, r.action), (bi, ActionKind::A3));
    let a3 = a3s(&net, "bob", bl, a1);
    assert!(a3.len() >= 2, "{a3:?}");
    assert_eq!(a3[0].0, r.at, "the start's A3, refused");
    assert!(a3[1].0 >= r.at + FIRST_RETRY_MS, "again after the backoff");
    assert_eq!(a3[1].1, a3[0].1 + 1, "a newer version");
    let t_pub = published_at(&net, "bob", bl, a3[1].1).expect("published");
    let reqs = sent_at(&net, "bob", FrameType::EnrollReq, s1);
    assert!(reqs[0] >= t_pub, "restart and E8: request before E3");
    assert_eq!(net.n("bob").stat("enroll_retry"), 1);
    assert_eq!(net.n("bob").stat("enroll_a3_again"), 1);
    talk(&mut net, "alice", "bob", "RQ1 restart E8");
    contract(&net, &[(bi, ActionKind::A3)], "RQ1 restart E8");
    let again_start = a3[1].0 - r.at;

    // (e) E8 for the requester's A3 that holds kAB
    let mut net = SimNet::unpaired(&["alice", "bob"], 504).expect("net");
    let (id, uri) = invite(&mut net, "alice");
    let bi = net.idx("bob");
    let (bl, _) = lane(&net, "bob", 1);
    let mut refused = false;
    net.refuse_filter = Some(Box::new(move |i, a| {
        let Action::SetClients { id, keys, .. } = a else {
            return false;
        };
        if i != bi || *id != bl || keys.is_empty() || refused {
            return false;
        }
        refused = true;
        true
    }));
    let (s0, a0) = (net.log.len(), net.actions.len());
    use_uri(&mut net, "bob", &uri);
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    )));
    assert_eq!(net.refusals.len(), 1, "{:?}", net.refusals);
    let r = net.refusals[0].clone();
    assert_eq!((r.node, r.action), (bi, ActionKind::A3));
    let a3 = a3s(&net, "bob", bl, a0);
    assert!(a3.len() >= 2, "{a3:?}");
    assert_eq!(a3[0].0, r.at, "the refused one");
    assert!(a3[1].0 >= r.at + FIRST_RETRY_MS, "again after the backoff");
    assert_eq!(a3[1].1, a3[0].1 + 1, "a newer version");
    let t_pub = published_at(&net, "bob", bl, a3[1].1).expect("published");
    let t_req = sent_at(&net, "bob", FrameType::EnrollReq, s0)[0];
    assert!(t_req >= t_pub, "request before the E3 of the A3 again");
    assert_eq!(net.n("bob").stat("enroll_retry"), 1);
    assert_eq!(net.n("bob").stat("enroll_a3_again"), 1);
    talk(&mut net, "alice", "bob", "RQ1 E8 requester");
    contract(&net, &[(bi, ActionKind::A3)], "RQ1 E8 requester");
    let again_req = a3[1].0 - r.at;

    // (f) E8 for the inviter's accepting A3 (it holds kBA)
    let mut net = SimNet::unpaired(&["alice", "bob"], 505).expect("net");
    let (id, uri) = invite(&mut net, "alice");
    let ai = net.idx("alice");
    let (al, _) = lane(&net, "alice", 1);
    let mut refused = false;
    net.refuse_filter = Some(Box::new(move |i, a| {
        let Action::SetClients { id, keys, .. } = a else {
            return false;
        };
        if i != ai || *id != al || keys.is_empty() || refused {
            return false;
        }
        refused = true;
        true
    }));
    let (s0, a0) = (net.log.len(), net.actions.len());
    use_uri(&mut net, "bob", &uri);
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    )));
    assert_eq!(net.refusals.len(), 1, "{:?}", net.refusals);
    let r = net.refusals[0].clone();
    assert_eq!((r.node, r.action), (ai, ActionKind::A3));
    let a3 = a3s(&net, "alice", al, a0);
    assert!(a3.len() >= 2, "{a3:?}");
    assert_eq!(a3[0].0, r.at);
    assert!(a3[1].0 >= r.at + FIRST_RETRY_MS);
    assert_eq!(a3[1].1, a3[0].1 + 1);
    let t_pub = published_at(&net, "alice", al, a3[1].1).expect("published");
    let t_resp = sent_at(&net, "alice", FrameType::EnrollResp, s0)[0];
    assert!(t_resp >= t_pub, "response before the E3 of the A3 again");
    assert_eq!(net.n("alice").stat("enroll_retry"), 1);
    assert_eq!(net.n("alice").stat("enroll_a3_again"), 1);
    talk(&mut net, "alice", "bob", "RQ1 E8 inviter");
    contract(&net, &[(ai, ActionKind::A3)], "RQ1 E8 inviter");
    let again_resp = a3[1].0 - r.at;

    report(&format!(
        "RQ1 the request leaves after E3 of its lane's version with kAB (publication delay 6.5 s): one-time {wait_once} ms and link {wait_link} ms after that A3, no lookup off a list; after a restart 1 s in, after the first E3 since the start, and with the start's A3 of that lane refused, after the E3 of a newer version {again_start} ms later; E8 for the requester's A3 with kAB: a newer version {again_req} ms later, the request after its E3 (enroll_retry 1, enroll_a3_again 1); E8 for the inviter's accepting A3: a newer version {again_resp} ms later, the response after its E3; messages each way delivered once; no E2, E6, no E8 but the injected"
    ));
}

// ------------------------------------------------------------------ RF1

/// RF1 (owner decision 2026-12-20, ADR-025 E8 `remote`): a refused A5 is
/// matched by `remote` to the credential the Destination holds for it, at
/// any time, and goes out again with the current one: a peer's (here one
/// that never rotated: the requester's credential for the inviter's lane)
/// and an enrollment's (the requester's for the enrollment Destination,
/// the inviter's there); an E8 for an A5 naming no remote the Destination
/// holds a credential for changes nothing; a refused A6 fails only the
/// revocation of its `remote`.
#[test]
fn rf1_refusals_matched_by_remote() {
    // (a) the A5 of a start refused
    let mut net = SimNet::unpaired(&["alice", "bob"], 511).expect("net");
    enroll(&mut net, "alice", "bob");
    talk(&mut net, "alice", "bob", "RF1 before");
    let bi = net.idx("bob");
    let (_, al) = lane(&net, "alice", 1);
    let (bl, _) = lane(&net, "bob", 1);
    let cred = {
        let a = net.npub("alice");
        x25519_public(
            &net.n("bob")
                .db()
                .peer_lanes()
                .expect("rows")
                .into_iter()
                .find(|p| p.npub == a)
                .expect("row")
                .credential,
        )
    };
    let alice_hash = al.hash;
    let mut refused = false;
    net.refuse_filter = Some(Box::new(move |i, a| {
        if i != bi || refused || a.kind() != ActionKind::A5 || a.remote() != Some(alice_hash) {
            return false;
        }
        refused = true;
        true
    }));
    let a0 = net.actions.len();
    net.restart(bi).expect("restart");
    assert!(run_until(&mut net, 120_000, |n| n
        .actions
        .iter()
        .skip(a0)
        .filter(|a| a.node == bi && a.kind == ActionKind::A5 && a.remote == Some(alice_hash))
        .count()
        >= 2));
    // Until the A5 again, a send of Bob's to Alice's lane is refused as
    // to an unknown remote (ADR-025 E8): the frame layer sends it again.
    let a5r: Vec<_> = net
        .refusals
        .iter()
        .filter(|r| r.action == ActionKind::A5)
        .cloned()
        .collect();
    assert_eq!(a5r.len(), 1, "{:?}", net.refusals);
    let r = a5r[0].clone();
    assert_eq!((r.node, r.id, r.action), (bi, bl, ActionKind::A5));
    let a7r: Vec<_> = net
        .refusals
        .iter()
        .filter(|r| r.action == ActionKind::A7)
        .cloned()
        .collect();
    assert!(
        a7r.iter().all(|x| x.node == bi
            && x.reason == Refusal::UnknownRemote
            && x.at < r.at + FIRST_RETRY_MS),
        "{a7r:?}"
    );
    let a5: Vec<_> = net.actions[a0..]
        .iter()
        .filter(|a| a.node == bi && a.kind == ActionKind::A5 && a.remote == Some(alice_hash))
        .cloned()
        .collect();
    assert_eq!(a5[0].at, r.at, "the refused one");
    assert!(a5[1].at >= r.at + FIRST_RETRY_MS, "again after the backoff");
    assert_eq!(a5[1].cred, Some(cred), "the current credential");
    assert_eq!(net.n("bob").stat("a5_retry"), 1);
    assert_eq!(net.n("bob").stat("a5_again"), 1);
    assert!(
        net.nodes[bi].sessions[&bl]
            .keyring
            .contains_key(&alice_hash)
    );
    talk(&mut net, "alice", "bob", "RF1 after the start");
    contract(
        &net,
        &[(bi, ActionKind::A5), (bi, ActionKind::A7)],
        "RF1 start",
    );
    let again = a5[1].at - r.at;
    let n7 = a7r.len();

    // (b) an E8 for an A5 naming no peer of that lane
    let ai = net.idx("alice");
    let (la, _) = lane(&net, "alice", 1);
    let a0 = net.actions.len();
    net.call("alice", |n, now| {
        n.on_transport_event(
            inim_transport_api::Event::Refused {
                id: la,
                action: ActionKind::A5,
                version: None,
                reason: Refusal::Control("injected".into()),
                remote: Some([0x42; 32]),
            },
            now,
        )
    })
    .expect("event");
    net.run_for(60_000).expect("run");
    assert_eq!(net.n("alice").stat("refused_a5_unmatched"), 1);
    assert!(
        !net.actions[a0..]
            .iter()
            .any(|a| a.node == ai && a.kind == ActionKind::A5),
        "nothing again"
    );

    // (c) two revocations on one lane, the A6 of one refused
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 512).expect("net");
    enroll(&mut net, "alice", "bob");
    enroll(&mut net, "alice", "carol");
    let ai = net.idx("alice");
    let (_, bs) = lane(&net, "bob", 1);
    let bob_lane = bs.hash;
    net.refuse_filter = Some(Box::new(move |i, a| {
        i == ai && a.kind() == ActionKind::A6 && a.remote() == Some(bob_lane)
    }));
    let (bn, cn) = (net.npub("bob"), net.npub("carol"));
    let lb = net.n("alice").lane_of(&bn).expect("bob's lane");
    let lc = net.n("alice").lane_of(&cn).expect("carol's lane");
    assert_eq!(lb, lc, "both in one lane of Alice's");
    net.call("alice", |n, now| {
        n.revoke_contact(&bn, now)?;
        n.revoke_contact(&cn, now)
    })
    .expect("revoke both");
    assert!(run_until(&mut net, 300_000, |n| n
        .n("alice")
        .revocation_status(&cn)
        .expect("status")
        .is_some_and(|s| s.state == RevocationState::RouterConfirmed)));
    let sb = net
        .n("alice")
        .revocation_status(&bn)
        .expect("status")
        .expect("Bob's revocation");
    assert_eq!(sb.state, RevocationState::Failed, "{sb:?}");
    assert!(net.refusals.iter().all(|r| r.action == ActionKind::A6));
    assert!(!net.refusals.is_empty());
    contract(&net, &[(ai, ActionKind::A6)], "RF1 revocations");

    // (d) the requester's A5 for the inviter's enrollment Destination refused
    let mut net = SimNet::unpaired(&["alice", "bob"], 513).expect("net");
    let (id, uri) = invite(&mut net, "alice");
    let bi = net.idx("bob");
    let eh = net
        .session_of("alice", Role::Enrollment)
        .map(|(_, s)| s.hash)
        .expect("enrollment Destination");
    let mut refused = false;
    net.refuse_filter = Some(Box::new(move |i, a| {
        if i != bi || refused || a.kind() != ActionKind::A5 || a.remote() != Some(eh) {
            return false;
        }
        refused = true;
        true
    }));
    let a0 = net.actions.len();
    use_uri(&mut net, "bob", &uri);
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    )));
    let (again_req, n7_req) = a5_again(&net, bi, a0, |a| a.remote == Some(eh), "requester");
    assert_eq!(net.n("bob").stat("a5_retry"), 1);
    assert_eq!(net.n("bob").stat("a5_again"), 1);
    talk(&mut net, "alice", "bob", "RF1 requester");
    contract(
        &net,
        &[(bi, ActionKind::A5), (bi, ActionKind::A7)],
        "RF1 requester",
    );

    // (e) the inviter's A5 at its enrollment Destination (for the
    // requester's lane, with kAB) refused
    let mut net = SimNet::unpaired(&["alice", "bob"], 514).expect("net");
    let (id, uri) = invite(&mut net, "alice");
    let ai = net.idx("alice");
    let (eid, _) = net
        .session_of("alice", Role::Enrollment)
        .expect("enrollment Destination");
    let mut refused = false;
    net.refuse_filter = Some(Box::new(move |i, a| {
        if i != ai || refused || a.kind() != ActionKind::A5 || a.id() != eid {
            return false;
        }
        refused = true;
        true
    }));
    let a0 = net.actions.len();
    use_uri(&mut net, "bob", &uri);
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    )));
    let (again_inv, n7_inv) = a5_again(&net, ai, a0, |a| a.id == eid, "inviter");
    assert_eq!(net.n("alice").stat("a5_retry"), 1);
    assert_eq!(net.n("alice").stat("a5_again"), 1);
    talk(&mut net, "alice", "bob", "RF1 inviter");
    contract(
        &net,
        &[(ai, ActionKind::A5), (ai, ActionKind::A7)],
        "RF1 inviter",
    );

    report(&format!(
        "RF1 the start's A5 of Bob for Alice's lane refused (remote named): the same A5 with his current credential (never rotated) {again} ms later (a5_retry 1, a5_again 1), {n7} of his sends before it refused as to an unknown remote, messages each way delivered once; an E8 for an A5 naming no remote the lane holds a credential for: refused_a5_unmatched 1, no A5 within 60 s; Alice revoked Bob and Carol (one lane) at once with Bob's A6 refused: Bob's revocation failed, Carol's router_confirmed; the requester's A5 for the enrollment Destination refused: again {again_req} ms later ({n7_req} sends refused before it), established; the inviter's A5 at its enrollment Destination refused: again {again_inv} ms later ({n7_inv} sends refused before it), established; messages each way delivered once; no E2, E6, no E8 but the injected"
    ));
}

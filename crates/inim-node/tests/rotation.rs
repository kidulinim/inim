//! Phase 4 WP4 patch C1: the rotation of the bootstrap credential after an
//! enrollment (ADR-005 step 10, spec §6.5 step 8, both as amended by
//! ADR-025 "Capacity of a lane") and the end of an unrotated bootstrap key,
//! on the simulated network, through the actions and events of ADR-025
//! only. Rows RT1 … RT5 of docs/plans/p4-test-matrix.md: groundwork of D04
//! and AC-T-05 (they close on the stand, owner decision D10); no register
//! row closes here.
//!
//! Names: the holder (the inviter, `alice`) reads the owner's (`bob`'s)
//! lane with `kAB`, a key `bob` made and whose private half crossed the
//! network in his request; the holder makes `kAB'` and the owner replaces
//! `kAB` by it on his list.
mod support;

use std::collections::BTreeSet;

use inim_i2cp::keys::x25519_public;
use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_node::db::{PeerLaneRow, RotationRow};
use inim_node::profile::INIM_APP_KIND;
use inim_node::sim::{Sent, SimNet, SimSession};
use inim_node::{CrashPoint, FIRST_RETRY_MS, InviteOptions, LinkOptions, NodeEvent};
use inim_transport_api::{Action, ActionKind, LocalId, Refusal, Role};
use inim_wire::contact::{D_TAG_ROTATE, EXPIRY_SKEW_S, EnrollReq, Rotate, RotateStep};
use inim_wire::{Frame, FrameType};
use support::*;

/// The longest rotation window (the owner's E3 of the new key → the
/// holder's A5 with it) in a run without loss, restart or E8.
const WINDOW_CLEAN_MS: u64 = 2_000;
/// The same with the owner's datagrams to the holder held until 2 s after
/// that E3, a restart of either side during the rotation, or an E8 for its
/// A3 or A5.
const WINDOW_HELD_MS: u64 = 30_000;

// ------------------------------------------------------------- helpers

fn opts() -> InviteOptions {
    InviteOptions {
        lifetime_s: 600,
        auto_accept: true,
        name: None,
    }
}

fn invite(net: &mut SimNet, who: &str) -> ([u8; 16], String) {
    net.call(who, |n, now| n.create_invitation(&opts(), now))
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

/// A one-time invitation of `invitee` by `inviter` (auto-accept) to
/// `established`, used once the enrollment Destination's list is published
/// (with a publication delay a lookup before it fails, which is B1's and
/// not a rotation's); returns `kAB_pub` from the invitee's request.
fn enroll(net: &mut SimNet, inviter: &str, invitee: &str) -> [u8; 32] {
    let since = net.log.len();
    let (id, uri) = invite(net, inviter);
    assert!(run_until(net, 60_000, |n| n
        .session_of(inviter, Role::Enrollment)
        .is_some_and(|(_, s)| !s.published.is_empty())));
    use_uri(net, invitee, &uri);
    assert!(
        run_until(net, 300_000, |n| established(n, inviter, invitee, &id)),
        "{inviter} → {invitee} not established"
    );
    kab_since(net, invitee, since)
}

/// `requester` asks through a new link of `owner`, who accepts it; returns
/// `kAB_pub`.
fn enroll_by_link(net: &mut SimNet, owner: &str, requester: &str) -> [u8; 32] {
    let since = net.log.len();
    let o = LinkOptions {
        lifetime_s: None,
        name: None,
    };
    let (id, uri) = net
        .call(owner, |n, now| n.create_link(&o, now))
        .expect("create_link");
    use_uri(net, requester, &uri);
    assert!(
        run_until(net, 120_000, |n| claim_state(n, owner, &id, requester)
            .as_deref()
            == Some("pending")),
        "{requester}: not queued"
    );
    let b = net.npub(requester);
    net.call(owner, |n, now| n.accept_request(&id, &b, now))
        .expect("accept_request");
    assert!(
        run_until(net, 300_000, |n| established(n, owner, requester, &id)),
        "{owner} → {requester} not established"
    );
    kab_since(net, requester, since)
}

/// `kAB_pub` of the first request `who` sent since log index `since`.
fn kab_since(net: &SimNet, who: &str, since: usize) -> [u8; 32] {
    let f = net.idx(who);
    let body = net.log[since..]
        .iter()
        .filter(|s| s.from == f)
        .filter_map(|s| Frame::decode(&s.bytes).ok())
        .find(|fr| fr.t == FrameType::EnrollReq)
        .expect("a request")
        .body;
    x25519_public(&EnrollReq::decode(&body).expect("request").kab_priv)
}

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

fn one_to_one(net: &mut SimNet, a: &str, b: &str) -> Vec<u8> {
    let gs = groups_with(net, a, b);
    assert_eq!(gs.len(), 1, "one 1:1 group of {a} and {b}");
    gs[0].clone()
}

/// One message each way in the 1:1 group of `a` and `b`, delivered once.
fn talk(net: &mut SimNet, a: &str, b: &str, tag: &str) {
    let g = one_to_one(net, a, b);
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
    assert_eq!(
        texts(net, b, &g).iter().filter(|(_, t)| *t == ta).count(),
        1,
        "{tag}: delivered once"
    );
    assert_eq!(
        texts(net, a, &g).iter().filter(|(_, t)| *t == tb).count(),
        1,
        "{tag}: delivered once"
    );
}

/// No refusal (E8), no E2, no E6 in the run.
fn contract_clean(net: &SimNet, what: &str) {
    assert!(net.refusals.is_empty(), "{what}: E8 {:?}", net.refusals);
    assert_eq!(net.status5, 0, "{what}: E2");
    assert_eq!(net.mismatches, 0, "{what}: E6");
}

fn lane(net: &SimNet, who: &str, n: u8) -> (LocalId, SimSession) {
    let (id, s) = net
        .session_of(who, Role::Lane { n })
        .unwrap_or_else(|| panic!("{who} has no lane {n}"));
    (id, s.clone())
}

/// The lane of `who` that holds `peer`.
fn lane_of(net: &mut SimNet, who: &str, peer: &str) -> LocalId {
    let p = net.npub(peer);
    net.n(who).lane_of(&p).expect("a lane for the peer")
}

fn session(net: &SimNet, who: &str, id: LocalId) -> SimSession {
    net.nodes[net.idx(who)].sessions[&id].clone()
}

fn peer_lane(net: &mut SimNet, who: &str, peer: &str) -> PeerLaneRow {
    let p = net.npub(peer);
    net.n(who)
        .db()
        .peer_lanes()
        .expect("peer lanes")
        .into_iter()
        .find(|r| r.npub == p)
        .expect("a peer lane row")
}

fn out_row(net: &mut SimNet, holder: &str, owner: &str) -> Option<RotationRow> {
    let o = net.npub(owner);
    net.n(holder).db().rotation(&o, "out").expect("row")
}

fn in_row(net: &mut SimNet, owner: &str, holder: &str) -> Option<RotationRow> {
    let h = net.npub(holder);
    net.n(owner).db().rotation(&h, "in").expect("row")
}

fn in_state_is(net: &mut SimNet, owner: &str, holder: &str, state: &str) -> bool {
    net.is_up(net.idx(owner)) && in_row(net, owner, holder).is_some_and(|r| r.state == state)
}

/// `holder`'s private credential for `owner`'s lane.
fn credential(net: &mut SimNet, holder: &str, owner: &str) -> [u8; 32] {
    *peer_lane(net, holder, owner).credential
}

/// The client key `owner` lists for `holder`.
fn client_key(net: &mut SimNet, owner: &str, holder: &str) -> [u8; 32] {
    peer_lane(net, owner, holder).client_key
}

/// The public half of `holder`'s credential for `owner`'s lane in its
/// router's key ring.
fn ring_key(net: &mut SimNet, holder: &str, owner: &str) -> Option<[u8; 32]> {
    if !net.is_up(net.idx(holder)) || !net.is_up(net.idx(owner)) {
        return None;
    }
    let (hl, ol) = (lane_of(net, holder, owner), lane_of(net, owner, holder));
    let oh = net.nodes[net.idx(owner)].sessions.get(&ol)?.hash;
    net.nodes[net.idx(holder)]
        .sessions
        .get(&hl)?
        .keyring
        .get(&oh)
        .map(|(_, k)| *k)
}

/// `key` (public) is on no client list (desired or published) and in no
/// key ring of any router.
fn nowhere(net: &SimNet, key: &[u8; 32], what: &str) {
    for n in &net.nodes {
        for (id, s) in &n.sessions {
            assert!(
                !s.published.contains(key) && !s.clients.contains(key),
                "{what}: the bootstrap key on a list of {} {id}",
                n.name
            );
            assert!(
                s.keyring.values().all(|(_, k)| k != key),
                "{what}: the bootstrap key in a key ring of {} {id}",
                n.name
            );
        }
    }
}

/// The rotation payloads `who` holds in `group` (received and own), in
/// order: (author, message).
fn rotate_msgs(net: &mut SimNet, who: &str, group: &[u8]) -> Vec<(inim_node::Npub, Rotate)> {
    rows(net, who, group)
        .into_iter()
        .filter_map(|r| {
            let app = MarmotAppEvent::decode(&r.payload).ok()?;
            (app.kind == INIM_APP_KIND && app.first_tag_value("d") == Some(D_TAG_ROTATE))
                .then(|| {
                    Rotate::from_content(&app.content)
                        .ok()
                        .map(|m| (r.author, m))
                })
                .flatten()
        })
        .collect()
}

/// `who` sends `content` as an `inim.transport.rotate.v1` payload in
/// `group`, `created_at` now + `k` seconds (distinct event ids).
fn send_rotate(net: &mut SimNet, who: &str, group: &[u8], content: String, k: u64) {
    let npub = net.npub(who);
    let ev = MarmotAppEvent::new(
        hex::encode(npub),
        net.now / 1000 + k,
        INIM_APP_KIND,
        vec![vec!["d".into(), D_TAG_ROTATE.into()]],
        content,
    );
    net.call(who, |n, now| n.send_app_event(group, &ev, now))
        .expect("send_app_event");
}

fn new_key(seq: u64, key: [u8; 32]) -> String {
    Rotate {
        seq,
        step: RotateStep::NewKey { key },
    }
    .to_content()
    .expect("content")
}

fn count(evs: &[NodeEvent], f: impl Fn(&NodeEvent) -> bool) -> usize {
    evs.iter().filter(|e| f(e)).count()
}

/// The A3s of `who`'s lane `id` with a version of at least `v`.
fn a3_from(net: &SimNet, who: &str, id: LocalId, v: u64) -> Vec<inim_node::sim::ActionRecord> {
    let i = net.idx(who);
    net.actions
        .iter()
        .filter(|a| a.node == i && a.id == id && a.kind == ActionKind::A3)
        .filter(|a| a.version.is_some_and(|x| x >= v))
        .cloned()
        .collect()
}

fn windows(hay: &[u8], needle: &[u8]) -> bool {
    needle
        .chunks(8)
        .filter(|c| c.len() == 8)
        .any(|c| hay.windows(8).any(|w| w == c))
}

/// The checks of a completed rotation of `holder`'s credential on
/// `owner`'s lane, whose bootstrap public key was `kab`; `exact`: the run
/// had no restart or E8 (exactly one A3 and one A5 for it). Runs past the
/// enrollment's own cleanup (120 s, rows EN1 and LK1) first. Returns the
/// window.
fn completed(
    net: &mut SimNet,
    holder: &str,
    owner: &str,
    kab: [u8; 32],
    exact: bool,
    what: &str,
) -> Window {
    net.run_for(130_000).expect("run");
    let (hn, on) = (net.npub(holder), net.npub(owner));
    let out = out_row(net, holder, owner).expect("holder's row");
    assert_eq!((out.seq, out.state.as_str()), (1, "done"), "{what}");
    assert!(out.key.is_none(), "{what}: no private key kept once done");
    let inn = in_row(net, owner, holder).expect("owner's row");
    assert_eq!((inn.seq, inn.state.as_str()), (1, "confirmed"), "{what}");
    let cred = credential(net, holder, owner);
    let new = x25519_public(&cred);
    assert_ne!(new, kab, "{what}: a new key");
    assert_eq!(
        client_key(net, owner, holder),
        new,
        "{what}: listed by the owner"
    );
    assert!(
        peer_lane(net, holder, owner).bootstrap_until.is_none(),
        "{what}"
    );
    assert!(
        peer_lane(net, owner, holder).bootstrap_until.is_none(),
        "{what}"
    );
    // In their 1:1 group: the holder's NewKey with the public half, the
    // owner's Applied; the private half in no datagram.
    let g = one_to_one(net, owner, holder);
    let msgs = rotate_msgs(net, owner, &g);
    let newkeys: Vec<_> = msgs
        .iter()
        .filter(|(a, m)| *a == hn && matches!(m.step, RotateStep::NewKey { .. }))
        .collect();
    assert!(!newkeys.is_empty(), "{what}: NewKey received");
    for (_, m) in &newkeys {
        assert_eq!(m.seq, 1);
        assert_eq!(
            m.step,
            RotateStep::NewKey { key: new },
            "{what}: the public half"
        );
    }
    assert!(
        msgs.iter()
            .any(|(a, m)| *a == on && m.seq == 1 && m.step == RotateStep::Applied),
        "{what}: Applied sent"
    );
    assert!(
        net.log.iter().all(|s| !windows(&s.bytes, &cred)),
        "{what}: the private key in a datagram"
    );
    // The owner's lane: never both keys published; the new key published.
    let ol = lane_of(net, owner, holder);
    let oi = net.idx(owner);
    let v = inn.wait_version.expect("a version");
    for p in net
        .publications
        .iter()
        .filter(|p| p.node == oi && p.id == ol)
    {
        assert!(
            !(p.keys.contains(&kab) && p.keys.contains(&new)),
            "{what}: both keys published (v{})",
            p.version
        );
    }
    assert!(session(net, owner, ol).published.contains(&new), "{what}");
    // The holder's router reads it with the new key.
    assert_eq!(
        ring_key(net, holder, owner),
        Some(new),
        "{what}: A5 applied"
    );
    if exact {
        let a3 = a3_from(net, owner, ol, v);
        assert_eq!(a3.len(), 1, "{what}: one A3 for the rotation: {a3:?}");
        assert_eq!(
            a3[0].size,
            session(net, owner, ol).published.len(),
            "{what}: replaced, not added"
        );
        let hi = net.idx(holder);
        let a5 = net
            .actions
            .iter()
            .filter(|a| a.node == hi && a.kind == ActionKind::A5 && a.cred == Some(new))
            .count();
        assert_eq!(a5, 1, "{what}: one A5 with the new key");
    }
    nowhere(net, &kab, what);
    rotation_window(net, holder, owner).expect("a window")
}

fn window_len(w: &Window) -> u64 {
    w.a5_at.expect("switched") - w.e3_at
}

// ------------------------------------------------------------------ RT1

/// RT1 (D04, AC-T-05 groundwork): the inviter replaces `kAB` right after a
/// one-time invitation and after a link; only the new key remains.
#[test]
fn rt1_rotation_after_enrollment() {
    // A one-time invitation.
    let mut net = SimNet::unpaired(&["alice", "bob"], 201).expect("net");
    let kab = enroll(&mut net, "alice", "bob");
    let kba = credential(&mut net, "bob", "alice");
    let al = lane_of(&mut net, "alice", "bob");
    let alice_list = session(&net, "alice", al).published;
    let t0 = net.now;
    assert!(
        run_until(&mut net, 60_000, |n| rotated(n, "alice", "bob")),
        "rotated"
    );
    let took = net.now - t0;
    let w1 = completed(&mut net, "alice", "bob", kab, true, "RT1 once");
    // The other way nothing changes: kBA's private half never left Bob.
    assert_eq!(credential(&mut net, "bob", "alice"), kba);
    assert!(out_row(&mut net, "bob", "alice").is_none());
    assert!(in_row(&mut net, "alice", "bob").is_none());
    assert_eq!(session(&net, "alice", al).published, alice_list);
    talk(&mut net, "alice", "bob", "RT1 once");
    // Past the bootstrap window (600 s + 3 600 s): nothing more happens.
    net.run_for(4_400_000).expect("run");
    let (ea, eb) = (net.events("alice"), net.events("bob"));
    let (alice, bob) = (net.npub("alice"), net.npub("bob"));
    assert_eq!(
        count(
            &ea,
            |e| matches!(e, NodeEvent::CredentialRotated { npub } if *npub == bob)
        ),
        1
    );
    assert_eq!(
        count(
            &eb,
            |e| matches!(e, NodeEvent::CredentialRotated { npub } if *npub == alice)
        ),
        1
    );
    assert_eq!(
        count(&ea, |e| matches!(e, NodeEvent::RotationOverdue { .. })),
        0
    );
    assert_eq!(
        count(&eb, |e| matches!(e, NodeEvent::BootstrapExpired { .. })),
        0
    );
    let again = completed(&mut net, "alice", "bob", kab, true, "RT1 once, later");
    assert_eq!(again.e3_at, w1.e3_at);
    talk(&mut net, "alice", "bob", "RT1 once, later");
    let (len1, n1) = off_list_only_in_windows(&net, &[w1], WINDOW_CLEAN_MS);
    contract_clean(&net, "RT1 once");

    // A link.
    let mut net = SimNet::unpaired(&["alice", "bob"], 202).expect("net");
    let kab = enroll_by_link(&mut net, "alice", "bob");
    assert!(
        run_until(&mut net, 60_000, |n| rotated(n, "alice", "bob")),
        "rotated"
    );
    let w2 = completed(&mut net, "alice", "bob", kab, true, "RT1 link");
    assert!(out_row(&mut net, "bob", "alice").is_none());
    talk(&mut net, "alice", "bob", "RT1 link");
    let (len2, n2) = off_list_only_in_windows(&net, &[w2], WINDOW_CLEAN_MS);
    contract_clean(&net, "RT1 link");
    report(&format!(
        "RT1 rotation after a one-time invitation (done {took} ms after established) and after a link: NewKey with the public half, one A3 replacing kAB (never both published), Applied after E3, one A5; kAB on no list and in no key ring; kBA unchanged; nothing more past the bootstrap window; windows {len1} ms ({n1} lookups off the list) and {len2} ms ({n2}), limit {WINDOW_CLEAN_MS} ms; E8 0, E2 0, E6 0"
    ));
    g0(&net, "rt1");
}

// ------------------------------------------------------------------ RT2

/// RT2 (ADR-025 "Capacity of a lane"): a full lane rotates its last
/// contact in one version; a message sent in the window arrives once.
#[test]
fn rt2_full_lane_and_window() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 203).expect("net");
    net.set_lane_keys("bob", 2).expect("a lane of two keys");
    net.max_clients = 2;
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let kcb = enroll(&mut net, "carol", "bob");
    assert!(
        run_until(&mut net, 60_000, |n| rotated(n, "carol", "bob")),
        "Carol's rotation"
    );
    let wc = completed(&mut net, "carol", "bob", kcb, true, "RT2 carol");
    let kab = enroll(&mut net, "alice", "bob");
    // The stand's publication delay from here (Bob's A3 of the new key on):
    // with it during an enrollment, lookups before the invitee's own list
    // is published are the enrollment's (B1), not a rotation's.
    net.publish_delay_ms = 6_500;
    let bl = lane_of(&mut net, "bob", "alice");
    assert_eq!(bl, lane_of(&mut net, "bob", "carol"), "one lane");
    assert_eq!(
        session(&net, "bob", bl).clients.len(),
        2,
        "the lane is full"
    );
    // Bob's datagrams to Alice held from his A3 of the new key until 2 s
    // after its E3: Applied waits, Alice sends in the window.
    assert!(run_until(&mut net, 60_000, |n| in_state_is(
        n, "bob", "alice", "waiting"
    )));
    net.drop_filter = Some(Box::new(move |s: &Sent| s.from == bi && s.to == Some(ai)));
    assert!(run_until(&mut net, 60_000, |n| in_state_is(
        n,
        "bob",
        "alice",
        "confirmed"
    )));
    let g = one_to_one(&mut net, "alice", "bob");
    let off0 = net.off_list.len();
    say_now(&mut net, "alice", &g, "RT2 in the window");
    net.run_for(2_000).expect("run");
    let in_window = net.off_list.len() - off0;
    assert!(
        in_window >= 1,
        "Alice's send looked up with kAB in the window"
    );
    assert!(!rotated(&mut net, "alice", "bob"), "still in the window");
    net.drop_filter = None;
    assert!(
        run_until(&mut net, 120_000, |n| rotated(n, "alice", "bob")),
        "Alice's rotation"
    );
    assert!(run_until(&mut net, 120_000, |n| texts(n, "bob", &g)
        .iter()
        .any(|(_, t)| t == "RT2 in the window")));
    let wa = completed(&mut net, "alice", "bob", kab, true, "RT2 alice");
    assert_eq!(
        texts(&mut net, "bob", &g)
            .iter()
            .filter(|(_, t)| t == "RT2 in the window")
            .count(),
        1,
        "the window's message delivered once"
    );
    for p in net
        .publications
        .iter()
        .filter(|p| p.node == bi && p.id == bl)
    {
        assert!(p.keys.len() <= 2, "at most two keys published");
    }
    let mut listed = session(&net, "bob", bl).published;
    listed.sort();
    let mut want = vec![
        client_key(&mut net, "bob", "carol"),
        client_key(&mut net, "bob", "alice"),
    ];
    want.sort();
    assert_eq!(listed, want, "the two rotated keys");
    assert!(window_len(&wc) <= WINDOW_CLEAN_MS);
    let (longest, lookups) = off_list_only_in_windows(&net, &[wc, wa], WINDOW_HELD_MS);
    talk(&mut net, "alice", "bob", "RT2");
    talk(&mut net, "carol", "bob", "RT2");
    contract_clean(&net, "RT2");
    report(&format!(
        "RT2 a lane of 2 keys (the router's bound 2) full with Carol's rotated key and Alice's kAB: Alice's rotation in one version of 2 keys, no E8; never 3 keys or both of Alice's published; with Bob's datagrams to Alice held, Alice's message sent in the window ({in_window} lookups off the list) delivered once after her A5; windows Carol {} ms, Alice {} ms (longest {longest} ms, {lookups} lookups off a list, all in the windows), limits {WINDOW_CLEAN_MS} and {WINDOW_HELD_MS} ms; E8 0, E2 0, E6 0",
        window_len(&wc),
        window_len(&wa)
    ));
}

// ------------------------------------------------------------------ RT3

/// RT3 (spec §6.5 step 8): a bootstrap key not rotated by the end of its
/// window leaves the owner's list; the holder is told once.
#[test]
fn rt3_unrotated_bootstrap_expires() {
    let mut net = SimNet::unpaired(&["alice", "bob"], 204).expect("net");
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let (alice, bob) = (net.npub("alice"), net.npub("bob"));
    let since = net.log.len();
    let (id, uri) = invite(&mut net, "alice");
    use_uri(&mut net, "bob", &uri);
    assert!(run_until(&mut net, 300_000, |n| in_state(
        n, "bob", &id, "alice"
    )
    .as_deref()
        == Some("established")));
    // Alice's datagrams to Bob dropped from here: her NewKey never arrives.
    net.drop_filter = Some(Box::new(move |s: &Sent| s.from == ai && s.to == Some(bi)));
    assert!(run_until(&mut net, 120_000, |n| established(
        n, "alice", "bob", &id
    ) && out_row(
        n, "alice", "bob"
    )
    .is_some()));
    let kab = kab_since(&net, "bob", since);
    let until = peer_lane(&mut net, "alice", "bob")
        .bootstrap_until
        .expect("a window");
    assert_eq!(
        peer_lane(&mut net, "bob", "alice").bootstrap_until,
        Some(until)
    );
    let bl = lane_of(&mut net, "bob", "alice");
    let a3_before = a3_from(&net, "bob", bl, 0).len();
    net.run_for((until + EXPIRY_SKEW_S + 2) * 1000 - net.now)
        .expect("run");
    let (ea, eb) = (net.events("alice"), net.events("bob"));
    assert_eq!(
        count(
            &eb,
            |e| matches!(e, NodeEvent::BootstrapExpired { npub } if *npub == alice)
        ),
        1
    );
    assert_eq!(
        count(
            &ea,
            |e| matches!(e, NodeEvent::RotationOverdue { npub } if *npub == bob)
        ),
        1
    );
    assert_eq!(
        count(&ea, |e| matches!(e, NodeEvent::CredentialRotated { .. })),
        0
    );
    let inn = in_row(&mut net, "bob", "alice").expect("row");
    assert_eq!((inn.seq, inn.state.as_str()), (0, "expired"));
    assert!(
        peer_lane(&mut net, "bob", "alice")
            .bootstrap_until
            .is_none()
    );
    let out = out_row(&mut net, "alice", "bob").expect("row");
    assert_eq!(
        (out.seq, out.state.as_str(), out.overdue),
        (1, "sent", true)
    );
    // Bob's A3 without kAB, at the end of the window.
    let a3 = a3_from(&net, "bob", bl, 0);
    assert_eq!(a3.len(), a3_before + 1, "one A3 at the end");
    let last = a3.last().expect("A3");
    assert!(last.at > until * 1000 && last.at <= (until + 2) * 1000);
    let removed = net
        .publications
        .iter()
        .rfind(|p| p.node == bi && p.id == bl)
        .expect("published")
        .clone();
    assert!(!removed.keys.contains(&kab));
    for n in &net.nodes {
        for s in n.sessions.values() {
            assert!(!s.published.contains(&kab) && !s.clients.contains(&kab));
        }
    }
    // The holder keeps its credential; both stay contacts; no revocation.
    assert_eq!(x25519_public(&credential(&mut net, "alice", "bob")), kab);
    assert_eq!(
        peer_lane(&mut net, "alice", "bob").bootstrap_until,
        Some(until)
    );
    assert!(
        session(&net, "bob", bl)
            .allowlist
            .contains(&lane(&net, "alice", 1).1.ls_public)
    );
    assert!(
        net.n("bob")
            .db()
            .peers()
            .expect("peers")
            .iter()
            .any(|(n, _)| *n == alice)
    );
    assert!(
        net.n("alice")
            .db()
            .peers()
            .expect("peers")
            .iter()
            .any(|(n, _)| *n == bob)
    );
    // Bob still reaches Alice (kBA); Alice no longer reaches Bob, also
    // without the drop.
    let g = one_to_one(&mut net, "alice", "bob");
    say_now(&mut net, "bob", &g, "RT3 Bob to Alice");
    assert!(run_until(&mut net, 300_000, |n| texts(n, "alice", &g)
        .iter()
        .any(|(_, t)| t == "RT3 Bob to Alice")));
    net.drop_filter = None;
    let off0 = net.off_list.len();
    say_now(&mut net, "alice", &g, "RT3 Alice to Bob");
    net.run_for(600_000).expect("run");
    assert!(
        !texts(&mut net, "bob", &g)
            .iter()
            .any(|(_, t)| t == "RT3 Alice to Bob"),
        "nothing reaches Bob with the expired key"
    );
    assert!(net.off_list.len() > off0);
    for l in &net.off_list {
        assert!(
            l.node == ai && l.to_node == bi && l.to_id == bl && l.at >= removed.at,
            "{l:?}"
        );
    }
    // Restarts: told once, the key stays off.
    net.restart(ai).expect("restart");
    net.restart(bi).expect("restart");
    net.run_for(120_000).expect("run");
    let (ea, eb) = (net.events("alice"), net.events("bob"));
    assert_eq!(
        count(&ea, |e| matches!(e, NodeEvent::RotationOverdue { .. })),
        0
    );
    assert_eq!(
        count(&eb, |e| matches!(e, NodeEvent::BootstrapExpired { .. })),
        0
    );
    assert!(!session(&net, "bob", bl).published.contains(&kab));
    contract_clean(&net, "RT3");
    report(&format!(
        "RT3 unrotated (Alice's datagrams to Bob dropped): at the end of the bootstrap window (the invitation's expiry + 3 600 s, at {} s) Bob's lane publishes a list without kAB (one A3, BootstrapExpired once, his row expired), Alice is told 60 s later (RotationOverdue once) and keeps her credential; both stay contacts; Bob still reaches Alice, Alice's message reaches nothing ({} lookups off the list, all hers for Bob's lane after the removal); after restarts nothing repeats; E8 0, E2 0, E6 0",
        until,
        net.off_list.len()
    ));
}

// ------------------------------------------------------------------ RT4

/// After an interrupted rotation of Alice's credential on Bob's lane: it
/// completes, only the new key remains, a message each way arrives once.
/// Returns the window.
fn finish(net: &mut SimNet, kab: [u8; 32], what: &str) -> u64 {
    finish_with(net, kab, None, what)
}

/// [`finish`] after a restart of `restarted` at the given time: a lookup of
/// its lane before its list is published again is the restart's.
fn finish_with(net: &mut SimNet, kab: [u8; 32], restarted: Option<(&str, u64)>, what: &str) -> u64 {
    assert!(
        run_until(net, 600_000, |n| n.is_up(n.idx("alice"))
            && n.is_up(n.idx("bob"))
            && rotated(n, "alice", "bob")
            && ring_key(n, "alice", "bob")
                == Some(client_key(n, "bob", "alice"))),
        "{what}: rotation not complete"
    );
    let w = completed(net, "alice", "bob", kab, false, what);
    talk(net, "alice", "bob", what);
    let gaps: Vec<Gap> = restarted
        .map(|(who, at)| {
            let peer = if who == "alice" { "bob" } else { "alice" };
            let id = lane_of(net, who, peer);
            restart_gap(net, who, id, at)
        })
        .into_iter()
        .collect();
    off_list_only_in_windows_or_gaps(net, &[w], &gaps, WINDOW_HELD_MS);
    assert_eq!(net.status5, 0, "{what}: E2");
    assert_eq!(net.mismatches, 0, "{what}: E6");
    window_len(&w)
}

/// A crash at `point` on `who` during the rotation, then a restart.
fn crash_run(point: CrashPoint, who: &str, seed: u64) -> (SimNet, [u8; 32]) {
    let mut net = SimNet::unpaired(&["alice", "bob"], seed).expect("net");
    let wi = net.idx(who);
    net.n(who).arm_crash(point);
    let since = net.log.len();
    let (_, uri) = invite(&mut net, "alice");
    use_uri(&mut net, "bob", &uri);
    assert!(
        run_until(&mut net, 300_000, |n| !n.is_up(wi)),
        "{point:?} not reached"
    );
    let kab = kab_since(&net, "bob", since);
    net.run_for(2_000).expect("run");
    net.start(wi).expect("restart");
    (net, kab)
}

/// RT4 (AC-T-05 groundwork): crashes, restarts and E8 during a rotation.
#[test]
fn rt4_interrupted_rotation() {
    let mut lens = Vec::new();
    // Alice crashes with her new key stored, NewKey not sent.
    let (mut net, kab) = crash_run(CrashPoint::RotateAfterPersisted, "alice", 211);
    let row = out_row(&mut net, "alice", "bob").expect("stored before the crash");
    assert_eq!(row.state, "sent");
    let k = row.key.clone().expect("the new private key stored");
    let dbg = format!("{row:?}");
    assert!(
        !dbg.contains(&hex::encode(*k)) && !dbg.contains(&format!("{:?}", *k)),
        "Debug prints the key: {dbg}"
    );
    assert_eq!(
        net.n("alice").stat("rotation_resent"),
        1,
        "NewKey sent after the start"
    );
    lens.push(("crash alice", finish(&mut net, kab, "RT4 crash alice")));
    assert!(net.refusals.is_empty());

    // Bob crashes with the new key stored, his A3 not sent.
    let (mut net, kab) = crash_run(CrashPoint::RotateAfterApplied, "bob", 212);
    assert!(
        net.n("bob").db().inbox().expect("inbox").is_empty(),
        "the payload handled at the start"
    );
    let bl = lane_of(&mut net, "bob", "alice");
    let new = client_key(&mut net, "bob", "alice");
    let bi = net.idx("bob");
    let restart_at = net.now;
    let first = net
        .publications
        .iter()
        .find(|p| p.node == bi && p.id == bl && p.at >= restart_at)
        .expect("published after the start");
    assert_eq!(first.keys, vec![new], "the start's A3 holds the new key");
    lens.push(("crash bob", finish(&mut net, kab, "RT4 crash bob")));
    assert!(net.refusals.is_empty());

    // A restart of Alice, then of Bob, while Bob waits for E3 (6.5 s).
    for (who, seed) in [("alice", 213), ("bob", 214)] {
        let mut net = SimNet::unpaired(&["alice", "bob"], seed).expect("net");
        let kab = enroll(&mut net, "alice", "bob");
        net.publish_delay_ms = 6_500;
        assert!(run_until(&mut net, 60_000, |n| in_state_is(
            n, "bob", "alice", "waiting"
        )));
        let wi = net.idx(who);
        net.crash(wi);
        net.run_for(2_000).expect("run");
        let at = net.now;
        net.start(wi).expect("restart");
        let what = format!("RT4 restart {who} before E3");
        let len = finish_with(&mut net, kab, Some((who, at)), &what);
        lens.push((
            if who == "alice" {
                "restart alice"
            } else {
                "restart bob"
            },
            len,
        ));
        assert!(net.refusals.is_empty());
    }

    // A restart of Alice after Bob's E3, his Applied held.
    let mut net = SimNet::unpaired(&["alice", "bob"], 215).expect("net");
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let kab = enroll(&mut net, "alice", "bob");
    net.publish_delay_ms = 6_500;
    assert!(run_until(&mut net, 60_000, |n| in_state_is(
        n, "bob", "alice", "waiting"
    )));
    net.drop_filter = Some(Box::new(move |s: &Sent| s.from == bi && s.to == Some(ai)));
    assert!(run_until(&mut net, 60_000, |n| in_state_is(
        n,
        "bob",
        "alice",
        "confirmed"
    )));
    net.crash(ai);
    net.drop_filter = None;
    net.run_for(2_000).expect("run");
    let at = net.now;
    net.start(ai).expect("restart");
    let len = finish_with(
        &mut net,
        kab,
        Some(("alice", at)),
        "RT4 restart alice after E3",
    );
    lens.push(("restart alice after E3", len));
    assert!(net.refusals.is_empty());

    // E8 for Bob's A3 of the new key: a newer version after the backoff.
    let mut net = SimNet::unpaired(&["alice", "bob"], 216).expect("net");
    let bi = net.idx("bob");
    let mut seen: Option<Vec<[u8; 32]>> = None;
    let mut refused = false;
    net.refuse_filter = Some(Box::new(move |i, a| {
        let Action::SetClients { keys, .. } = a else {
            return false;
        };
        if i != bi || refused || keys.is_empty() {
            return false;
        }
        match &seen {
            None => {
                seen = Some(keys.clone());
                false
            }
            Some(k) if k != keys => {
                refused = true;
                true
            }
            Some(_) => false,
        }
    }));
    let kab = enroll(&mut net, "alice", "bob");
    lens.push(("E8 for A3", finish(&mut net, kab, "RT4 E8 A3")));
    assert_eq!(net.refusals.len(), 1, "{:?}", net.refusals);
    let r = net.refusals[0].clone();
    assert_eq!((r.node, r.action), (bi, ActionKind::A3));
    assert_eq!(r.reason, Refusal::Control("injected".into()));
    let bl = lane_of(&mut net, "bob", "alice");
    let a3: Vec<_> = a3_from(&net, "bob", bl, 0)
        .into_iter()
        .filter(|a| a.at >= r.at)
        .collect();
    assert!(a3.len() >= 2, "{a3:?}");
    assert!(a3[1].at >= r.at + FIRST_RETRY_MS, "after the backoff");
    assert_eq!(
        a3[1].version,
        a3[0].version.map(|v| v + 1),
        "a newer version"
    );
    assert_eq!(net.n("bob").stat("rotation_retry"), 1);
    assert_eq!(net.n("bob").stat("rotation_a3_again"), 1);

    // E8 for Alice's A5 of the new key: the A5 again after the backoff.
    let mut net = SimNet::unpaired(&["alice", "bob"], 217).expect("net");
    let ai = net.idx("alice");
    let mut keys: BTreeSet<[u8; 32]> = BTreeSet::new();
    let mut refused = false;
    net.refuse_filter = Some(Box::new(move |i, a| {
        let Action::SetCredential { key, .. } = a else {
            return false;
        };
        if i != ai || refused {
            return false;
        }
        let k = x25519_public(key);
        if keys.is_empty() || keys.contains(&k) {
            keys.insert(k);
            return false;
        }
        refused = true;
        true
    }));
    let kab = enroll(&mut net, "alice", "bob");
    lens.push(("E8 for A5", finish(&mut net, kab, "RT4 E8 A5")));
    assert_eq!(net.refusals.len(), 1, "{:?}", net.refusals);
    let r = net.refusals[0].clone();
    assert_eq!((r.node, r.action), (ai, ActionKind::A5));
    let new = client_key(&mut net, "bob", "alice");
    let a5: Vec<_> = net
        .actions
        .iter()
        .filter(|a| a.node == ai && a.kind == ActionKind::A5 && a.cred == Some(new))
        .collect();
    assert_eq!(a5.len(), 2, "{a5:?}");
    assert_eq!(a5[0].at, r.at, "the refused one");
    assert!(a5[1].at >= r.at + FIRST_RETRY_MS, "again after the backoff");
    assert_eq!(net.n("alice").stat("rotation_retry"), 1);
    assert_eq!(net.n("alice").stat("rotation_a5_again"), 1);

    // An E8 for Alice's A5 of the new key 40 s after it, after the
    // transport's reconnection to the router (which lost the credential):
    // matched by its remote, the A5 again (owner decision 2026-12-20).
    let mut net = SimNet::unpaired(&["alice", "bob"], 218).expect("net");
    let ai = net.idx("alice");
    enroll(&mut net, "alice", "bob");
    assert!(run_until(&mut net, 120_000, |n| rotated(n, "alice", "bob")
        && ring_key(n, "alice", "bob")
            == Some(client_key(n, "bob", "alice"))));
    let al = lane_of(&mut net, "alice", "bob");
    let bob_lane = lane(&net, "bob", 1).1.hash;
    let new = client_key(&mut net, "bob", "alice");
    let last_a5 = net
        .actions
        .iter()
        .filter(|a| a.node == ai && a.kind == ActionKind::A5 && a.cred == Some(new))
        .map(|a| a.at)
        .max()
        .expect("the rotation's A5");
    net.run_for(40_000).expect("run");
    net.nodes[ai]
        .sessions
        .get_mut(&al)
        .expect("lane")
        .keyring
        .remove(&bob_lane);
    let a0 = net.actions.len();
    let t_e8 = net.now;
    net.call("alice", |n, now| {
        n.on_transport_event(
            inim_transport_api::Event::Refused {
                id: al,
                action: ActionKind::A5,
                version: None,
                reason: Refusal::Control("reconnected".into()),
                remote: Some(bob_lane),
            },
            now,
        )
    })
    .expect("event");
    assert!(t_e8 >= last_a5 + 40_000, "more than 30 s after the A5");
    assert!(run_until(&mut net, 60_000, |n| n.actions[a0..]
        .iter()
        .any(|a| a.node == ai && a.kind == ActionKind::A5)));
    let again: Vec<_> = net.actions[a0..]
        .iter()
        .filter(|a| a.node == ai && a.kind == ActionKind::A5)
        .cloned()
        .collect();
    assert_eq!(again.len(), 1, "{again:?}");
    assert_eq!(
        (again[0].remote, again[0].cred),
        (Some(bob_lane), Some(new)),
        "the same A5"
    );
    assert!(again[0].at >= t_e8 + FIRST_RETRY_MS, "after the backoff");
    assert_eq!(net.n("alice").stat("rotation_retry"), 1);
    assert_eq!(net.n("alice").stat("rotation_a5_again"), 1);
    assert!(net.nodes[ai].sessions[&al].keyring.contains_key(&bob_lane));
    talk(&mut net, "alice", "bob", "RT4 late E8 A5");
    contract_clean(&net, "RT4 late E8 A5");
    let late = again[0].at - t_e8;

    let line: Vec<String> = lens.iter().map(|(w, l)| format!("{w} {l} ms")).collect();
    report(&format!(
        "RT4 interrupted rotations each complete with only the new key (kAB on no list and in no key ring) and a message each way delivered once: crash at RotateAfterPersisted (Alice; NewKey sent after the start, the stored key not in Debug), at RotateAfterApplied (Bob; the start's A3 holds the new key), restart of Alice and of Bob before Bob's E3, of Alice after it with Applied held, E8 for Bob's A3 (a newer version {} ms later) and for Alice's A5 (sent again); windows: {}; limit {WINDOW_HELD_MS} ms; an E8 for Alice's A5 40 s after it, after a reconnection that lost the credential: matched by its remote, the A5 again {late} ms later, messages each way; E2 0, E6 0",
        FIRST_RETRY_MS,
        line.join(", ")
    ));
}

// ------------------------------------------------------------------ RT5

/// RT5 (ADR-005 step 10): what a rotation payload must be to count.
#[test]
fn rt5_rotation_rules() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 206).expect("net");
    for (inviter, invitee) in [("alice", "bob"), ("carol", "bob"), ("alice", "carol")] {
        enroll(&mut net, inviter, invitee);
        assert!(
            run_until(&mut net, 60_000, |n| rotated(n, inviter, invitee)),
            "{inviter} → {invitee} rotated"
        );
    }
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let g = one_to_one(&mut net, "alice", "bob");
    let g3 = found(&mut net, "alice", &["bob", "carol"], &[]);
    let a3 = |net: &SimNet, i: usize| {
        net.actions
            .iter()
            .filter(|a| a.node == i && a.kind == ActionKind::A3)
            .count()
    };
    let a5 = |net: &SimNet, i: usize| {
        net.actions
            .iter()
            .filter(|a| a.node == i && a.kind == ActionKind::A5)
            .count()
    };
    let (a3_0, a5_0) = (a3(&net, bi), a5(&net, ai));
    let kab = client_key(&mut net, "bob", "alice");
    let kcb = client_key(&mut net, "bob", "carol");
    let cred = credential(&mut net, "alice", "bob");
    let other = x25519_public(&[0x5a; 32]);
    let bl = lane_of(&mut net, "bob", "alice");
    let own = session(&net, "bob", bl).ls_public;
    let stat = |net: &mut SimNet, who: &str, s: &str| net.n(who).stat(s);
    // In the group of three: counted by nobody.
    send_rotate(&mut net, "alice", &g3, new_key(5, other), 0);
    assert!(net.settle(600_000).expect("settle"));
    assert_eq!(stat(&mut net, "bob", "rotate_not_one_to_one"), 1);
    assert_eq!(stat(&mut net, "carol", "rotate_not_one_to_one"), 1);
    // In the 1:1 group: Carol's key on Bob's lane; Bob's own LeaseSet key.
    send_rotate(&mut net, "alice", &g, new_key(5, kcb), 1);
    send_rotate(&mut net, "alice", &g, new_key(6, own), 2);
    // An older or equal seq with another key; the same NewKey again.
    send_rotate(&mut net, "alice", &g, new_key(1, other), 3);
    send_rotate(&mut net, "alice", &g, new_key(1, kab), 4);
    // Not a rotation payload.
    send_rotate(&mut net, "alice", &g, "not a rotation".into(), 5);
    // Applied for a rotation Alice never made.
    let applied = Rotate {
        seq: 9,
        step: RotateStep::Applied,
    }
    .to_content()
    .expect("content");
    send_rotate(&mut net, "bob", &g, applied, 6);
    assert!(net.settle(600_000).expect("settle"));
    assert_eq!(stat(&mut net, "bob", "rotate_key_in_use"), 1);
    assert_eq!(stat(&mut net, "bob", "rotate_bad_key"), 1);
    assert_eq!(stat(&mut net, "bob", "rotate_stale"), 1);
    assert_eq!(stat(&mut net, "bob", "rotate_duplicate"), 1);
    assert_eq!(stat(&mut net, "bob", "rotate_invalid"), 1);
    // The duplicate is answered with Applied again, which Alice ignores.
    assert_eq!(stat(&mut net, "alice", "rotate_duplicate"), 1);
    assert_eq!(stat(&mut net, "alice", "rotate_applied_unexpected"), 1);
    // Nothing changed.
    assert_eq!(a3(&net, bi), a3_0, "no A3 on Bob");
    assert_eq!(a5(&net, ai), a5_0, "no A5 on Alice");
    assert_eq!(client_key(&mut net, "bob", "alice"), kab);
    assert_eq!(client_key(&mut net, "bob", "carol"), kcb);
    assert_eq!(credential(&mut net, "alice", "bob"), cred);
    let inn = in_row(&mut net, "bob", "alice").expect("row");
    assert_eq!((inn.seq, inn.state.as_str()), (1, "confirmed"));
    talk(&mut net, "alice", "bob", "RT5");
    talk(&mut net, "carol", "bob", "RT5");
    talk(&mut net, "alice", "carol", "RT5");
    contract_clean(&net, "RT5");
    // Not a contact: a Phase 3 pair in their group of two.
    let mut p3 = SimNet::new(&["dave", "erin"], 207).expect("net");
    let g = found(&mut p3, "dave", &["erin"], &[]);
    let ei = p3.idx("erin");
    let e3_0 = p3
        .actions
        .iter()
        .filter(|a| a.node == ei && a.kind == ActionKind::A3)
        .count();
    send_rotate(&mut p3, "dave", &g, new_key(1, other), 0);
    assert!(p3.settle(600_000).expect("settle"));
    assert_eq!(p3.n("erin").stat("rotate_not_contact"), 1);
    assert_eq!(
        p3.actions
            .iter()
            .filter(|a| a.node == ei && a.kind == ActionKind::A3)
            .count(),
        e3_0
    );
    report(
        "RT5 rotation rules: a NewKey in a group of three counted by nobody (rotate_not_one_to_one at Bob and Carol); in the 1:1 group dropped and counted, with no A3, A5 or stored change: another contact's key (rotate_key_in_use), the owner's own LeaseSet key (rotate_bad_key), an older seq or the same seq with another key (rotate_stale), not a rotation payload (rotate_invalid), an Applied for no rotation (rotate_applied_unexpected); the same NewKey again answered with Applied, ignored by the holder (rotate_duplicate on both); a Phase 3 peer that is not a contact (rotate_not_contact); E8 0, E2 0, E6 0",
    );
}

/// RT6 (found by the first expert): the invitee stops with the new key taken
/// and its list not published, starts again, and both write at once, 10 texts
/// each or the invitee 100; the list is published `delay` after the start.
/// Until the inviter hears `Applied` it can answer nothing: so `Applied` goes
/// ahead of all that waits, and at once: a quarter of a minute after E3 the
/// contact is whole again, each text there once.
#[test]
fn rt6_restart_and_write_before_e3() {
    let mut line = Vec::new();
    for (k, (delay, n)) in [
        (5u64, 10),
        (20, 10),
        (45, 10),
        (60, 10),
        (90, 10),
        (120, 10),
        (5, 100),
        (60, 100),
    ]
    .into_iter()
    .enumerate()
    {
        let mut net = SimNet::unpaired(&["alice", "bob"], 260 + k as u64).expect("net");
        enroll(&mut net, "alice", "bob");
        net.publish_delay_ms = 60_000;
        assert!(run_until(&mut net, 60_000, |n| in_state_is(
            n, "bob", "alice", "waiting"
        )));
        let g = one_to_one(&mut net, "alice", "bob");
        let bi = net.idx("bob");
        net.crash(bi);
        net.run_for(1_000).expect("run");
        net.publish_delay_ms = delay * 1_000;
        net.start(bi).expect("restart");
        let at = net.now;
        for i in 0..n {
            if i < 10 {
                say_now(&mut net, "alice", &g, &format!("a{i}"));
            }
            say_now(&mut net, "bob", &g, &format!("b{i}"));
        }
        let all = |net: &mut SimNet| {
            let once = |net: &mut SimNet, who: &str, tag: &str, n: usize| {
                let have = texts(net, who, &g);
                (0..n).all(|i| {
                    have.iter()
                        .filter(|(_, t)| *t == format!("{tag}{i}"))
                        .count()
                        == 1
                })
            };
            once(net, "bob", "a", 10) && once(net, "alice", "b", n)
        };
        let mut ok = false;
        while !ok && net.now < at + (delay + 15) * 1_000 {
            net.run_for(500).expect("run");
            ok = all(&mut net);
        }
        assert!(
            ok,
            "E3 {delay} s after the start, {n} texts: not whole 15 s later"
        );
        let took = (net.now - at) / 1_000;
        assert!(run_until(&mut net, 60_000, |n| {
            out_row(n, "alice", "bob").is_some_and(|r| r.state == "done")
                && in_row(n, "bob", "alice").is_some_and(|r| r.state == "confirmed")
        }));
        line.push(format!("{delay} s, {n} texts: {took} s"));
    }
    report(&format!(
        "RT6 a restart with the key replaced and not published, both write at once; from the start to E3 and until all is there: {}",
        line.join("; ")
    ));
}

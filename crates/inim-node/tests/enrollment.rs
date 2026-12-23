//! Phase 4 WP4 patch B1: one-time invitations and enrollment on the
//! simulated network, through the actions and events of ADR-025 only. Rows
//! EN1 … EN9 of docs/plans/p4-test-matrix.md: AC-P4-D01, D02, AC-T-02,
//! AC-T-03 and the simulated part of AC-T-04 (owner decision D10), the
//! contract of ADR-025, placement in lanes (ADR-023), the text rule of
//! profiles (ADR-005 "Text fields").
mod support;

use std::collections::BTreeSet;

use inim_i2cp::keys::x25519_public;
use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_node::sim::{Partition, Sent, SimNet, key_of};
use inim_node::{CrashPoint, DatagramKind, InviteOptions, NodeError, NodeEvent, Npub};
use inim_transport_api::{
    Action, ActionKind, DestKeys, ENC_TYPE_X25519, EncKey, Kind, LocalId, Refusal, RemoteRef, Role,
    SecretEncKey,
};
use inim_wire::contact::{
    EnrollReq, EnrollResp, EnrollResult, Invitation, InviteMode, Policy, StaticKey,
};
use inim_wire::{Frame, FrameType};
use support::*;
use zeroize::Zeroizing;

// ------------------------------------------------------------- helpers

fn opts(auto: bool) -> InviteOptions {
    InviteOptions {
        lifetime_s: 600,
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

fn contacts(net: &mut SimNet, who: &str) -> BTreeSet<Npub> {
    net.n(who)
        .db()
        .peers()
        .expect("peers")
        .into_iter()
        .map(|(n, _)| n)
        .collect()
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

/// No refusal (E8), no E2, no E6 in the run.
fn contract_clean(net: &SimNet, what: &str) {
    assert!(net.refusals.is_empty(), "{what}: E8 {:?}", net.refusals);
    assert_eq!(net.status5, 0, "{what}: E2");
    assert_eq!(net.mismatches, 0, "{what}: E6");
}

/// Enrollment frames of type `t` sent by `from` since log index `since`.
fn sent_frames(net: &SimNet, from: &str, t: FrameType, since: usize) -> Vec<(Sent, Frame)> {
    let f = net.idx(from);
    net.log[since..]
        .iter()
        .filter(|s| s.from == f)
        .filter_map(|s| Frame::decode(&s.bytes).ok().map(|fr| (s.clone(), fr)))
        .filter(|(_, fr)| fr.t == t)
        .collect()
}

fn lane(net: &SimNet, who: &str, n: u8) -> (LocalId, inim_node::sim::SimSession) {
    let (id, s) = net
        .session_of(who, Role::Lane { n })
        .unwrap_or_else(|| panic!("{who} has no lane {n}"));
    (id, s.clone())
}

fn enrollment(net: &SimNet, who: &str) -> Option<LocalId> {
    net.session_of(who, Role::Enrollment).map(|(id, _)| id)
}

fn windows(hay: &[u8], needle: &[u8]) -> bool {
    needle
        .chunks(8)
        .filter(|c| c.len() == 8)
        .any(|c| hay.windows(8).any(|w| w == c))
}

fn signer(name: &str) -> [u8; 32] {
    *key_of(&format!("nostr/{name}")).expose()
}

// ------------------------------------------------------------------ EN1

/// EN1 (AC-P4-D01, D02): a one-time invitation from creation to an
/// established conversation, every step through ADR-025.
#[test]
fn en1_one_time_invitation() {
    let mut net = SimNet::unpaired(&["alice", "bob"], 101).expect("net");
    let (alice, bob) = (net.npub("alice"), net.npub("bob"));
    let o = InviteOptions {
        name: Some("Alice\u{200F}".into()),
        ..opts(true)
    };
    let t0 = net.now;
    let (id, uri) = invite(&mut net, "alice", &o);
    assert!(uri.starts_with("inim://i/") && uri.len() <= 1_366, "{uri}");
    // The invitation names the enrollment Destination and no lane.
    let inv = Invitation::from_uri(&uri).expect("uri");
    assert_eq!(inv.name.as_deref(), Some("Alice"), "cleaned before signing");
    let inv_bytes = inv.encode().expect("encode");
    let (_, al) = lane(&net, "alice", 1);
    let (eid, es) = net
        .session_of("alice", Role::Enrollment)
        .map(|(i, s)| (i, s.clone()))
        .expect("enrollment Destination opened");
    for secret_part in [&al.hash[..], &al.signing, &al.ls_public] {
        assert!(
            !windows(&inv_bytes, secret_part),
            "lane bytes in the invitation"
        );
    }
    let enroll_ref = RemoteRef {
        signing: inv.dest.signing,
        crypto: inv.dest.crypto,
        padding: inv.dest.padding,
        statics: inv
            .statics
            .iter()
            .map(|s| EncKey {
                enc_type: s.enc_type,
                key: s.key,
            })
            .collect(),
    };
    assert_eq!(enroll_ref.hash(), es.hash);
    assert_eq!(
        es.published,
        vec![x25519_public(&inv.key)],
        "ik on the list"
    );
    let now = net.now;
    let view = net.n("bob").preview_invitation(&uri, now).expect("preview");
    assert!(!view.link && view.auto_accept && view.npub == alice);
    let since = net.log.len();
    use_uri(&mut net, "bob", &uri);
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    )));
    let took = net.now - t0;
    // Amendment of 2026-12-19 (owner decision, patch C1): no lookup with a
    // key off a list is checked at the moment both are `established`; the
    // lists below are read at that moment too. Alice's rotation of `kAB`
    // follows; its window is bounded by C1's rows.
    assert_eq!(
        net.not_authorized, 0,
        "no lookup off a list until established"
    );
    // The request: from Bob's lane to the enrollment Destination, as
    // Datagram2, Bob's card naming that lane.
    let (_, bl) = lane(&net, "bob", 1);
    let reqs = sent_frames(&net, "bob", FrameType::EnrollReq, since);
    assert!(!reqs.is_empty());
    let req = EnrollReq::decode(&reqs[0].1.body).expect("request");
    req.verify().expect("request signature");
    for (s, _) in &reqs {
        assert_eq!(s.kind, DatagramKind::D2);
        assert_eq!(s.local_to, Some(eid));
    }
    assert_eq!(req.card.npub, bob);
    req.card.verify().expect("card signature");
    let bob_card_ref = RemoteRef {
        signing: req.card.dest.signing,
        crypto: req.card.dest.crypto,
        padding: req.card.dest.padding,
        statics: vec![],
    };
    assert_eq!(bob_card_ref.hash(), bl.hash, "Bob's card names his lane");
    assert_eq!(
        req.card.statics,
        vec![StaticKey {
            enc_type: ENC_TYPE_X25519,
            key: bl.ls_public
        }]
    );
    assert_eq!(req.dest_hash, es.hash);
    // The response: from the enrollment Destination, Alice's card naming
    // the lane Bob is placed in.
    let resps = sent_frames(&net, "alice", FrameType::EnrollResp, since);
    assert!(!resps.is_empty());
    for (s, _) in &resps {
        assert_eq!(s.kind, DatagramKind::D2);
        assert_eq!(s.local_from, eid);
    }
    let resp = EnrollResp::decode(&resps[0].1.body).expect("response");
    resp.verify().expect("response signature");
    let EnrollResult::Accepted(card) = &resp.result else {
        panic!("not accepted")
    };
    assert_eq!(card.npub, alice);
    let card_ref = RemoteRef {
        signing: card.dest.signing,
        crypto: card.dest.crypto,
        padding: card.dest.padding,
        statics: vec![],
    };
    assert_eq!(card_ref.hash(), al.hash, "Alice's card names her lane 1");
    // Every enrollment unit (requests, responses, their ACKs) was a
    // Datagram2.
    let pair_units = net.log[since..]
        .iter()
        .filter(|s| s.local_to == Some(eid) || s.local_from == eid)
        .count();
    assert!(
        net.log[since..]
            .iter()
            .filter(|s| s.local_to == Some(eid) || s.local_from == eid)
            .all(|s| s.kind == DatagramKind::D2)
    );
    // Contacts on both sides, in each other's lane 1.
    assert_eq!(contacts(&mut net, "alice"), [bob].into());
    assert_eq!(contacts(&mut net, "bob"), [alice].into());
    // Desired state: Alice's lane lists kBA, Bob's lists kAB; each allowlist
    // holds the other lane's static.
    let (_, al) = lane(&net, "alice", 1);
    let (_, bl) = lane(&net, "bob", 1);
    assert_eq!(al.published, vec![req.kba_pub]);
    assert_eq!(bl.published, vec![x25519_public(&req.kab_priv)]);
    assert_eq!(al.allowlist, vec![bl.ls_public]);
    assert_eq!(
        al.keyring.keys().copied().collect::<Vec<_>>(),
        vec![bl.hash]
    );
    talk(&mut net, "alice", "bob", "EN1");
    // SAS on both sides.
    let sa = net
        .n("alice")
        .enrollment_sas(&bob)
        .expect("sas")
        .expect("sas a");
    let sb = net
        .n("bob")
        .enrollment_sas(&alice)
        .expect("sas")
        .expect("sas b");
    assert_eq!(sa, sb);
    assert_eq!(sa.len(), 6);
    // Cleanup: the enrollment Destination leaves Bob's allowlist and key
    // ring; its list is empty; it closes 10 minutes later.
    net.run_for(120_000).expect("run");
    let (_, bl) = lane(&net, "bob", 1);
    assert_eq!(bl.allowlist, vec![al.ls_public]);
    assert_eq!(
        bl.keyring.keys().copied().collect::<Vec<_>>(),
        vec![al.hash]
    );
    if let Some((_, s)) = net.session_of("alice", Role::Enrollment) {
        assert!(s.published.is_empty(), "ik left the list");
        assert!(s.keyring.is_empty(), "no credential left on it");
    }
    net.run_for(700_000).expect("run");
    assert!(
        enrollment(&net, "alice").is_none(),
        "enrollment Destination closed"
    );
    assert!(
        net.actions
            .iter()
            .any(|a| a.kind == ActionKind::A2 && a.id == eid),
        "A2 for the enrollment Destination"
    );
    // After it, only the rotation's lookups (Alice's, for Bob's lane, between
    // Bob's E3 of the new key and Alice's A5).
    let w = rotation_window(&mut net, "alice", "bob").expect("kAB rotated");
    off_list_only_in_windows(&net, &[w], u64::MAX);
    contract_clean(&net, "EN1");
    report(&format!(
        "EN1 one-time invitation: URI {} chars (no lane byte in it); request {} B and response {} B as Datagram2 ({pair_units} enrollment units, all Datagram2); established in {took} ms of virtual time; cards name the lanes; lists, allowlists and key rings as ADR-005; SAS {sa} on both sides; enrollment Destination closed; E8 0, E2 0, E6 0",
        uri.len(),
        reqs[0].1.body.len(),
        resps[0].1.body.len()
    ));
    g0(&net, "en1");
}

// ------------------------------------------------------------------ EN2

/// EN2 (AC-P4-D02): `ask` — the request waits acknowledged; accept
/// completes it; reject deletes it and sends nothing; the requester times
/// out and is restored.
#[test]
fn en2_ask_accept_reject() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 102).expect("net");
    let (bob, carol) = (net.npub("bob"), net.npub("carol"));
    let (id, uri) = invite(&mut net, "alice", &opts(false));
    let since = net.log.len();
    net.call("bob", |n, now| {
        n.use_invitation(
            &uri,
            Some("Bob\u{200F}"),
            Some("we met at the\nconference"),
            now,
        )
    })
    .expect("use");
    assert!(run_until(&mut net, 60_000, |n| in_state(
        n, "bob", &id, "alice"
    )
    .as_deref()
        == Some("acknowledged")));
    assert!(net.events("alice").iter().any(
        |e| matches!(e, NodeEvent::EnrollRequest { id: i, npub } if *i == id && *npub == bob)
    ));
    let reqs = net.n("alice").enrollment_requests().expect("requests");
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        reqs[0].name.as_deref(),
        Some("Bob"),
        "RLM removed before signing"
    );
    assert_eq!(reqs[0].note.as_deref(), Some("we met at the\nconference"));
    // Nothing but the ACK went to Bob while the decision waits.
    net.run_for(120_000).expect("run");
    assert!(sent_frames(&net, "alice", FrameType::EnrollResp, since).is_empty());
    assert_eq!(
        claim_state(&mut net, "alice", &id, "bob").as_deref(),
        Some("pending")
    );
    net.call("alice", |n, now| n.accept_request(&id, &bob, now))
        .expect("accept");
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    )));
    talk(&mut net, "alice", "bob", "EN2");
    // Reject: Carol's request is deleted, nothing is sent to her.
    let (_, cl0) = lane(&net, "carol", 1);
    let (id2, uri2) = invite(&mut net, "alice", &opts(false));
    let since = net.log.len();
    net.call("carol", |n, now| {
        n.use_invitation(&uri2, Some("Carol"), Some("hello"), now)
    })
    .expect("use");
    assert!(run_until(&mut net, 60_000, |n| in_state(
        n, "carol", &id2, "alice"
    )
    .as_deref()
        == Some("acknowledged")));
    net.call("alice", |n, now| n.reject_request(&id2, &carol, now))
        .expect("reject");
    assert!(net.n("alice").enrollment_requests().expect("r").is_empty());
    assert_eq!(
        claim_state(&mut net, "alice", &id2, "carol"),
        None,
        "deleted"
    );
    assert_eq!(
        net.n("alice").invitation_state(&id2).expect("s").as_deref(),
        Some("outstanding")
    );
    // Carol waits until the bootstrap expiry (invitation + 1 h).
    net.run_for(600_000 + 3_600_000 + 60_000).expect("run");
    assert!(sent_frames(&net, "alice", FrameType::EnrollResp, since).is_empty());
    assert_eq!(
        in_state(&mut net, "carol", &id2, "alice").as_deref(),
        Some("rejected")
    );
    assert!(net.events("carol").iter().any(|e| matches!(
        e,
        NodeEvent::EnrollmentFailed {
            reason: "timeout",
            ..
        }
    )));
    let (_, cl) = lane(&net, "carol", 1);
    assert!(cl.published.is_empty() && cl.allowlist.is_empty() && cl.keyring.is_empty());
    assert_eq!(
        (cl0.published.len(), cl0.allowlist.len(), cl0.keyring.len()),
        (0, 0, 0)
    );
    assert_eq!(
        net.n("alice").invitation_state(&id2).expect("s").as_deref(),
        Some("expired")
    );
    assert!(!contacts(&mut net, "alice").contains(&carol));
    contract_clean(&net, "EN2");
    report(
        "EN2 ask: request acknowledged and held (name cleaned, note as sent), nothing else sent until accept; accepted → established; rejected → claim deleted, nothing sent, requester restored at its bootstrap expiry (rejected), invitation expired on time",
    );
}

// ------------------------------------------------------------------ EN3

/// EN3 (AC-P4-D02): expired, tampered and unusable invitations are refused
/// before anything is stored or sent; an invitation that expires on the
/// way is answered `expired` and the requester is restored.
#[test]
fn en3_expired_and_tampered() {
    let mut net = SimNet::unpaired(&["alice", "bob"], 103).expect("net");
    let alice = net.npub("alice");
    let short = InviteOptions {
        lifetime_s: 60,
        ..opts(true)
    };
    let (_, uri) = invite(&mut net, "alice", &short);
    net.run_for(121_000).expect("run");
    let log0 = net.log.len();
    let r = net.call("bob", |n, now| n.use_invitation(&uri, None, None, now));
    assert!(
        matches!(r, Err(NodeError::Refused("invitation_expired"))),
        "{r:?}"
    );
    let (_, uri) = invite(&mut net, "alice", &opts(true));
    let mut bad = uri.clone().into_bytes();
    let i = bad.len() / 2;
    bad[i] = if bad[i] == b'A' { b'B' } else { b'A' };
    let bad = String::from_utf8(bad).expect("utf8");
    let r = net.call("bob", |n, now| n.use_invitation(&bad, None, None, now));
    assert!(
        matches!(r, Err(NodeError::Refused("invitation_invalid"))),
        "{r:?}"
    );
    let r = net.call("alice", |n, now| n.use_invitation(&uri, None, None, now));
    assert!(
        matches!(r, Err(NodeError::Refused("own_invitation"))),
        "{r:?}"
    );
    // A public link is told apart (its use is LK1's: since patch B2 it is
    // no longer refused, as this row's own text foresaw).
    let mut link = Invitation::from_uri(&uri).expect("uri");
    link.mode = InviteMode::Link;
    link.expires_at = None;
    link.policy = Policy::Ask;
    link.sign(&signer("alice"), &[7; 32]).expect("sign");
    let link_uri = link.to_uri().expect("link uri");
    let now = net.now;
    assert!(
        net.n("bob")
            .preview_invitation(&link_uri, now)
            .expect("p")
            .link
    );
    assert_eq!(net.log.len(), log0, "nothing sent");
    assert!(
        net.n("bob").db().invite_ins().expect("rows").is_empty(),
        "nothing stored"
    );
    // A request pending (`ask`) when the invitation expires is answered
    // `expired`; the requester is restored.
    let (id, uri) = invite(
        &mut net,
        "alice",
        &InviteOptions {
            lifetime_s: 120,
            ..opts(false)
        },
    );
    use_uri(&mut net, "bob", &uri);
    assert!(run_until(&mut net, 60_000, |n| in_state(
        n, "bob", &id, "alice"
    )
    .as_deref()
        == Some("acknowledged")));
    assert!(run_until(&mut net, 300_000, |n| in_state(
        n, "bob", &id, "alice"
    )
    .as_deref()
        == Some("expired")));
    assert!(net.events("bob").iter().any(|e| matches!(
        e,
        NodeEvent::EnrollmentFailed { reason: "expired", npub, .. } if *npub == alice
    )));
    assert_eq!(
        net.n("alice").invitation_state(&id).expect("s").as_deref(),
        Some("expired")
    );
    net.run_for(120_000).expect("run");
    let (_, bl) = lane(&net, "bob", 1);
    assert!(bl.published.is_empty() && bl.allowlist.is_empty() && bl.keyring.is_empty());
    // A request that cannot reach the inviter before the expiry: after it
    // the invitation's key is off the list; the request ends `rejected` at
    // its bootstrap expiry, restored.
    let (id, uri) = invite(
        &mut net,
        "alice",
        &InviteOptions {
            lifetime_s: 120,
            ..opts(true)
        },
    );
    let ai = net.idx("alice");
    net.partitions.push(Partition {
        from_ms: net.now,
        until_ms: net.now + 125_000,
        side: [ai].into(),
    });
    use_uri(&mut net, "bob", &uri);
    net.run_for(120_000 + 3_600_000 + 60_000).expect("run");
    assert_eq!(
        in_state(&mut net, "bob", &id, "alice").as_deref(),
        Some("rejected")
    );
    assert_eq!(claim_state(&mut net, "alice", &id, "bob"), None);
    let (_, bl) = lane(&net, "bob", 1);
    assert!(bl.published.is_empty() && bl.allowlist.is_empty() && bl.keyring.is_empty());
    assert!(contacts(&mut net, "alice").is_empty() && contacts(&mut net, "bob").is_empty());
    contract_clean(&net, "EN3");
    report(
        "EN3 expired, tampered and own invitations refused before anything is stored or sent, a link invitation told apart; a request pending at the expiry answered expired, requester restored; one that reached nothing before the expiry ended rejected at its bootstrap expiry, restored",
    );
}

// ------------------------------------------------------------------ EN4

/// EN4 (AC-T-02): an invitation used again after its consumption is
/// rejected. Between the acceptance and the cleanup (ADR-005 step 8) a
/// request is answered `consumed`; after the cleanup the invitation's key is
/// off the enrollment Destination's list, the request reaches nothing and
/// ends `rejected` at its bootstrap expiry. Its first user's repeats and
/// replays change nothing.
#[test]
fn en4_reuse_after_consumption() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol", "dave"], 104).expect("net");
    let (alice, bob, carol, dave) = (
        net.npub("alice"),
        net.npub("bob"),
        net.npub("carol"),
        net.npub("dave"),
    );
    // The response waits for the lane's E3: Carol comes in that window.
    net.publish_delay_ms = 6_500;
    let (id, uri) = invite(&mut net, "alice", &opts(true));
    let since = net.log.len();
    use_uri(&mut net, "bob", &uri);
    assert!(run_until(&mut net, 60_000, |n| claim_state(
        n, "alice", &id, "bob"
    )
    .as_deref()
        == Some("accepted")));
    use_uri(&mut net, "carol", &uri);
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    ) && in_state(
        n, "carol", &id, "alice"
    )
    .as_deref()
        == Some("consumed")));
    assert!(net.events("carol").iter().any(|e| matches!(
        e,
        NodeEvent::EnrollmentFailed { reason: "consumed", npub, .. } if *npub == alice
    )));
    net.run_for(120_000).expect("run");
    let (_, cl) = lane(&net, "carol", 1);
    assert!(cl.published.is_empty() && cl.allowlist.is_empty() && cl.keyring.is_empty());
    let (_, al) = lane(&net, "alice", 1);
    let list = al.published.clone();
    assert_eq!(list.len(), 1, "only Bob's key");
    let eid = enrollment(&net, "alice").expect("enrollment Destination");
    let req = sent_frames(&net, "bob", FrameType::EnrollReq, since)[0].clone();
    // After the cleanup: Dave's request cannot reach the enrollment
    // Destination; it ends `rejected` at its bootstrap expiry.
    use_uri(&mut net, "dave", &uri);
    net.run_for(60_000).expect("run");
    assert!(
        net.not_authorized > 0,
        "the invitation's key is off the list"
    );
    assert_eq!(
        claim_state(&mut net, "alice", &id, "dave"),
        None,
        "nothing reached Alice"
    );
    // Bob uses it again: same id, no new request.
    let n_req = sent_frames(&net, "bob", FrameType::EnrollReq, 0).len();
    let again = net
        .call("bob", |n, now| n.use_invitation(&uri, None, None, now))
        .expect("again");
    assert_eq!(again, id);
    net.run_for(60_000).expect("run");
    assert_eq!(
        sent_frames(&net, "bob", FrameType::EnrollReq, 0).len(),
        n_req
    );
    // Bob's exact request replayed from his lane: no second contact, no
    // second group, no change of state.
    let ai = net.idx("alice");
    let src = lane(&net, "bob", 1).1.hash;
    let dup = net.n("alice").stat("enroll_duplicate");
    net.inject_at(ai, eid, src, &req.0.bytes).expect("replay");
    assert_eq!(net.n("alice").stat("enroll_duplicate"), dup + 1);
    net.run_for(600_000 + 3_600_000).expect("run");
    assert_eq!(
        in_state(&mut net, "dave", &id, "alice").as_deref(),
        Some("rejected")
    );
    let (_, dl) = lane(&net, "dave", 1);
    assert!(dl.published.is_empty() && dl.allowlist.is_empty() && dl.keyring.is_empty());
    assert_eq!(contacts(&mut net, "alice"), [bob].into());
    assert!(!contacts(&mut net, "alice").contains(&carol));
    assert!(!contacts(&mut net, "alice").contains(&dave));
    assert_eq!(
        lane(&net, "alice", 1).1.published,
        list,
        "Alice's lane unchanged"
    );
    assert_eq!(groups_with(&mut net, "alice", "bob").len(), 1);
    assert!(groups_with(&mut net, "alice", "carol").is_empty());
    assert!(groups_with(&mut net, "alice", "dave").is_empty());
    assert_eq!(
        claim_state(&mut net, "alice", &id, "bob").as_deref(),
        Some("established")
    );
    contract_clean(&net, "EN4");
    report(
        "EN4 reuse after consumption: a second user in the window before the cleanup answered consumed and restored; a third after the cleanup reached nothing (the invitation's key off the list) and ended rejected at its bootstrap expiry, restored; no contact, no group, the inviter's lane unchanged; the first user's repeat sent nothing, its replayed request changed nothing",
    );
}

// ------------------------------------------------------------------ EN5

/// EN5 (AC-T-03): concurrent claims — the first confirmed npub wins, the
/// others get `consumed`; replays from another Destination, tampered and
/// misbound requests are dropped.
#[test]
fn en5_replay_and_concurrent_claims() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol", "mallory"], 105).expect("net");
    let (bob, carol) = (net.npub("bob"), net.npub("carol"));
    // `ask`: Bob and Carol claim at the same instant; Alice confirms Carol.
    let (id, uri) = invite(&mut net, "alice", &opts(false));
    let since = net.log.len();
    use_uri(&mut net, "bob", &uri);
    use_uri(&mut net, "carol", &uri);
    assert!(run_until(&mut net, 60_000, |n| {
        n.n("alice").enrollment_requests().expect("r").len() == 2
    }));
    net.call("alice", |n, now| n.accept_request(&id, &carol, now))
        .expect("accept");
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "carol", &id
    ) && in_state(
        n, "bob", &id, "alice"
    )
    .as_deref()
        == Some("consumed")));
    assert_eq!(contacts(&mut net, "alice"), [carol].into());
    let r = net.call("alice", |n, now| n.accept_request(&id, &bob, now));
    assert!(r.is_err(), "a second confirmation is refused");
    let bob_req = sent_frames(&net, "bob", FrameType::EnrollReq, since)[0].clone();
    let carol_req = sent_frames(&net, "carol", FrameType::EnrollReq, since)[0].clone();
    // Auto-accept: Bob and Mallory at the same instant; exactly one wins.
    let (id2, uri2) = invite(&mut net, "alice", &opts(true));
    use_uri(&mut net, "bob", &uri2);
    use_uri(&mut net, "mallory", &uri2);
    assert!(run_until(&mut net, 300_000, |n| {
        let b = in_state(n, "bob", &id2, "alice");
        let m = in_state(n, "mallory", &id2, "alice");
        let done =
            |s: &Option<String>| matches!(s.as_deref(), Some("established") | Some("consumed"));
        done(&b) && done(&m)
    }));
    let states = [
        in_state(&mut net, "bob", &id2, "alice"),
        in_state(&mut net, "mallory", &id2, "alice"),
    ];
    let won = states
        .iter()
        .filter(|s| s.as_deref() == Some("established"))
        .count();
    assert_eq!(won, 1, "exactly one winner: {states:?}");
    assert!(states.iter().any(|s| s.as_deref() == Some("consumed")));
    // Replays and forgeries at the enrollment Destination.
    let ai = net.idx("alice");
    let eid = enrollment(&net, "alice").expect("enrollment Destination");
    let (_, ml) = lane(&net, "mallory", 1);
    let (_, cl) = lane(&net, "carol", 1);
    let stat = |net: &mut SimNet, s: &str| net.n("alice").stat(s);
    let claims0 = net.n("alice").db().claims().expect("c");
    let known: BTreeSet<[u8; 16]> = claims0.iter().filter_map(|c| c.resp_frame).collect();
    let claims0 = claims0.len();
    let log0 = net.log.len();
    // Bob's request replayed from Mallory's lane.
    let before = stat(&mut net, "enroll_sender_mismatch");
    net.inject_at(ai, eid, ml.hash, &bob_req.0.bytes)
        .expect("inject");
    assert_eq!(stat(&mut net, "enroll_sender_mismatch"), before + 1);
    // A field changed under the old signature.
    let mut tampered = EnrollReq::decode(&bob_req.1.body).expect("req");
    tampered.created_at += 1;
    let body = tampered.encode().expect("encode");
    let frame = Frame::new(FrameType::EnrollReq, [9; 16], body)
        .encode()
        .expect("frame");
    let before = stat(&mut net, "enroll_signature");
    let bh = lane(&net, "bob", 1).1.hash;
    net.inject_at(ai, eid, bh, &frame).expect("inject");
    assert_eq!(stat(&mut net, "enroll_signature"), before + 1);
    // Re-signed by Carol, but bound to another Destination, another
    // inviter, an unknown invitation.
    let forged = |f: &dyn Fn(&mut EnrollReq)| {
        let mut r = EnrollReq::decode(&carol_req.1.body).expect("req");
        f(&mut r);
        r.sign(&signer("carol"), &[3; 32]).expect("sign");
        Frame::new(FrameType::EnrollReq, [8; 16], r.encode().expect("encode"))
            .encode()
            .expect("frame")
    };
    for (f, counter) in [
        (
            forged(&|r: &mut EnrollReq| r.dest_hash = [1; 32]),
            "enroll_wrong_binding",
        ),
        (
            forged(&|r: &mut EnrollReq| r.inviter = [2; 32]),
            "enroll_wrong_inviter",
        ),
        (
            forged(&|r: &mut EnrollReq| r.id = [3; 16]),
            "enroll_unknown_id",
        ),
    ] {
        let before = stat(&mut net, counter);
        net.inject_at(ai, eid, cl.hash, &f).expect("inject");
        assert_eq!(stat(&mut net, counter), before + 1, "{counter}");
    }
    net.run_for(30_000).expect("run");
    assert_eq!(net.n("alice").db().claims().expect("c").len(), claims0);
    // Only retries of earlier answers may leave: nothing answers a dropped
    // request.
    assert!(
        sent_frames(&net, "alice", FrameType::EnrollResp, log0)
            .iter()
            .all(|(_, f)| known.contains(&f.id)),
        "no response to a dropped request"
    );
    // A network duplicate of a request: one claim.
    let (id3, uri3) = invite(&mut net, "alice", &opts(false));
    let s3 = net.log.len();
    let (_, bl) = lane(&net, "bob", 1);
    let bi = net.idx("bob");
    let _ = bi;
    if in_state(&mut net, "bob", &id2, "alice").as_deref() == Some("established") {
        // Bob is already a contact: Mallory claims instead.
        use_uri(&mut net, "mallory", &uri3);
        assert!(run_until(&mut net, 60_000, |n| {
            n.n("alice").enrollment_requests().expect("r").len() == 1
        }));
        let m_req = sent_frames(&net, "mallory", FrameType::EnrollReq, s3)[0].clone();
        let eid = enrollment(&net, "alice").expect("eid");
        let before = stat(&mut net, "enroll_duplicate");
        net.inject_at(ai, eid, ml.hash, &m_req.0.bytes)
            .expect("dup");
        assert_eq!(stat(&mut net, "enroll_duplicate"), before + 1);
    } else {
        use_uri(&mut net, "bob", &uri3);
        assert!(run_until(&mut net, 60_000, |n| {
            n.n("alice").enrollment_requests().expect("r").len() == 1
        }));
        let b_req = sent_frames(&net, "bob", FrameType::EnrollReq, s3)[0].clone();
        let eid = enrollment(&net, "alice").expect("eid");
        let before = stat(&mut net, "enroll_duplicate");
        net.inject_at(ai, eid, bl.hash, &b_req.0.bytes)
            .expect("dup");
        assert_eq!(stat(&mut net, "enroll_duplicate"), before + 1);
    }
    assert_eq!(net.n("alice").enrollment_requests().expect("r").len(), 1);
    // For an outstanding invitation: a request whose KeyPackage is another
    // account's, and one from an existing contact.
    let (id4, _) = invite(&mut net, "alice", &opts(false));
    let loser = if in_state(&mut net, "bob", &id2, "alice").as_deref() == Some("consumed") {
        "bob"
    } else {
        "mallory"
    };
    let loser_req = sent_frames(&net, loser, FrameType::EnrollReq, 0)
        .into_iter()
        .map(|(_, f)| EnrollReq::decode(&f.body).expect("req"))
        .find(|r| r.id == id2)
        .expect("the loser's request");
    let mut kp_forged = loser_req.clone();
    kp_forged.id = id4;
    // newer than the loser's request that waits (patch D4 note 4), which
    // stays all the same
    kp_forged.created_at = net.now / 1_000 + 1;
    kp_forged.key_package = EnrollReq::decode(&carol_req.1.body)
        .expect("req")
        .key_package;
    kp_forged.sign(&signer(loser), &[4; 32]).expect("sign");
    let f = Frame::new(
        FrameType::EnrollReq,
        [6; 16],
        kp_forged.encode().expect("e"),
    )
    .encode()
    .expect("frame");
    let before = stat(&mut net, "enroll_kp_invalid");
    let eid = enrollment(&net, "alice").expect("eid");
    let lh = lane(&net, loser, 1).1.hash;
    net.inject_at(ai, eid, lh, &f).expect("inject");
    assert_eq!(stat(&mut net, "enroll_kp_invalid"), before + 1);
    let mut from_contact = EnrollReq::decode(&carol_req.1.body).expect("req");
    from_contact.id = id4;
    from_contact.sign(&signer("carol"), &[5; 32]).expect("sign");
    let f = Frame::new(
        FrameType::EnrollReq,
        [7; 16],
        from_contact.encode().expect("e"),
    )
    .encode()
    .expect("frame");
    let before = stat(&mut net, "enroll_already_contact");
    net.inject_at(ai, eid, cl.hash, &f).expect("inject");
    assert_eq!(stat(&mut net, "enroll_already_contact"), before + 1);
    assert_eq!(net.n("alice").enrollment_requests().expect("r").len(), 1);
    // At the requester (the loser of the race, now waiting on the `ask`
    // invitation): a response signed by the inviter but bound to another
    // request is dropped.
    let alice = net.npub("alice");
    let mut wrong = EnrollResp {
        id: id3,
        inviter: alice,
        req_hash: [0x55; 32],
        result: EnrollResult::Consumed,
        own_request: None,
        sig: [0; 64],
    };
    wrong.sign(&signer("alice"), &[6; 32]).expect("sign");
    let f = Frame::new(
        FrameType::EnrollResp,
        [0x66; 16],
        wrong.encode().expect("e"),
    )
    .encode()
    .expect("frame");
    let li = net.idx(loser);
    let (ll, _) = lane(&net, loser, 1);
    let eh = net
        .session_of("alice", Role::Enrollment)
        .expect("eid")
        .1
        .hash;
    let before = net.n(loser).stat("enroll_resp_wrong_request");
    let state = in_state(&mut net, loser, &id3, "alice");
    assert!(matches!(
        state.as_deref(),
        Some("requested") | Some("acknowledged")
    ));
    net.inject_at(li, ll, eh, &f).expect("inject");
    assert_eq!(net.n(loser).stat("enroll_resp_wrong_request"), before + 1);
    assert_eq!(in_state(&mut net, loser, &id3, "alice"), state, "unchanged");
    contract_clean(&net, "EN5");
    report(
        "EN5 concurrent claims: ask — two pending, the confirmed one established, the other consumed; auto-accept — two at the same instant, exactly one winner; a request replayed from another Destination, tampered, bound to another Destination, another inviter or an unknown invitation dropped (counted, no answer); a network duplicate makes one claim; a KeyPackage of another account and a request from an existing contact dropped; a response bound to another request dropped at the requester",
    );
}

// ------------------------------------------------------------------ EN6

/// The enrollment of `bob` by `alice` with a crash at `point` on `who`;
/// the crashed node is restarted and the enrollment completes once.
fn crash_run(point: CrashPoint, who: &str, seed: u64) {
    let mut net = SimNet::unpaired(&["alice", "bob"], seed).expect("net");
    let (alice, bob) = (net.npub("alice"), net.npub("bob"));
    let wi = net.idx(who);
    net.n(who).arm_crash(point);
    let (id, uri) = invite(&mut net, "alice", &opts(true));
    let r = net.call("bob", |n, now| n.use_invitation(&uri, None, None, now));
    match r {
        Ok(_) => {}
        Err(NodeError::Crashed(p)) => assert_eq!(p, point),
        Err(e) => panic!("{e:?}"),
    }
    assert!(
        run_until(&mut net, 120_000, |n| !n.is_up(wi)),
        "{point:?} not reached"
    );
    net.run_for(5_000).expect("run");
    net.start(wi).expect("restart");
    if point == CrashPoint::EnrollAfterGroupCreated {
        // The group is found by its owed Welcome, not created again, and the
        // enrollment waits for that Welcome's delivery.
        assert_eq!(
            claim_state(&mut net, "alice", &id, "bob").as_deref(),
            Some("welcomed")
        );
    }
    assert!(
        run_until(&mut net, 900_000, |n| established(n, "alice", "bob", &id)),
        "{point:?}: not established after the restart"
    );
    assert_eq!(contacts(&mut net, "alice"), [bob].into(), "{point:?}");
    assert_eq!(contacts(&mut net, "bob"), [alice].into(), "{point:?}");
    assert_eq!(
        groups_with(&mut net, "alice", "bob").len(),
        1,
        "{point:?}: one group"
    );
    assert_eq!(
        groups_with(&mut net, "bob", "alice").len(),
        1,
        "{point:?}: one group"
    );
    talk(&mut net, "alice", "bob", &format!("{point:?}"));
    contract_clean(&net, &format!("{point:?}"));
}

/// A restart of `who` once `at` holds; the enrollment completes once.
fn restart_run(who: &str, seed: u64, ask: bool, at: &dyn Fn(&mut SimNet, &[u8; 16]) -> bool) {
    let mut net = SimNet::unpaired(&["alice", "bob"], seed).expect("net");
    let bob = net.npub("bob");
    let (id, uri) = invite(&mut net, "alice", &opts(!ask));
    use_uri(&mut net, "bob", &uri);
    assert!(
        run_until(&mut net, 300_000, |n| at(n, &id)),
        "{who}: state not reached"
    );
    let wi = net.idx(who);
    net.crash(wi);
    net.run_for(2_000).expect("run");
    net.start(wi).expect("restart");
    if ask {
        net.call("alice", |n, now| n.accept_request(&id, &bob, now))
            .expect("accept after the restart");
    }
    assert!(
        run_until(&mut net, 900_000, |n| established(n, "alice", "bob", &id)),
        "{who}: not established after the restart"
    );
    assert_eq!(groups_with(&mut net, "alice", "bob").len(), 1);
    talk(&mut net, "alice", "bob", &format!("restart {who}"));
    contract_clean(&net, &format!("restart {who}"));
}

/// EN6 (AC-T-04, simulated part): an enrollment interrupted at every step
/// resumes idempotently after the restart.
#[test]
fn en6_interrupted_enrollment() {
    let points = [
        (CrashPoint::EnrollAfterRequestPersisted, "bob"),
        (CrashPoint::EnrollAfterClaimPersisted, "alice"),
        (CrashPoint::EnrollAfterAcceptPersisted, "alice"),
        (CrashPoint::EnrollAfterResponseStored, "bob"),
        (CrashPoint::EnrollAfterResponseDelivered, "alice"),
        (CrashPoint::EnrollAfterGroupCreated, "alice"),
    ];
    for (i, (p, who)) in points.iter().enumerate() {
        crash_run(*p, who, 600 + i as u64);
    }
    // Restarts between the steps (persisted states), in-flight datagrams
    // to the restarted node lost.
    restart_run("bob", 611, false, &|n, id| {
        in_state(n, "bob", id, "alice").is_some()
    });
    restart_run("bob", 612, false, &|n, id| {
        in_state(n, "bob", id, "alice").as_deref() == Some("accepted")
    });
    restart_run("alice", 613, true, &|n, id| {
        claim_state(n, "alice", id, "bob").as_deref() == Some("pending")
    });
    restart_run("alice", 614, false, &|n, id| {
        claim_state(n, "alice", id, "bob").as_deref() == Some("welcomed")
    });
    // The inviter restarted while the response waits for its lane's E3.
    let mut net = SimNet::unpaired(&["alice", "bob"], 615).expect("net");
    net.publish_delay_ms = 6_500;
    let (id, uri) = invite(&mut net, "alice", &opts(true));
    use_uri(&mut net, "bob", &uri);
    assert!(run_until(&mut net, 120_000, |n| claim_state(
        n, "alice", &id, "bob"
    )
    .as_deref()
        == Some("accepted")));
    let ai = net.idx("alice");
    net.restart(ai).expect("restart");
    assert!(run_until(&mut net, 900_000, |n| established(
        n, "alice", "bob", &id
    )));
    assert_eq!(groups_with(&mut net, "alice", "bob").len(), 1);
    contract_clean(&net, "restart waiting for E3");
    report(&format!(
        "EN6 interrupted enrollment: {} crash points ({}) and 5 restarts between steps (invitee after the request and after acceptance; inviter with a pending request, with the group's Welcome in flight, and waiting for its lane's E3): each resumed to one contact per side, one 1:1 group, messages both ways; E8 0",
        points.len(),
        points
            .iter()
            .map(|(p, w)| format!("{p:?} on {w}"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
}

// ------------------------------------------------------------------ EN7

fn keys(b: u8) -> DestKeys {
    DestKeys {
        seed: Zeroizing::new([b; 32]),
        crypto: Zeroizing::new([b.wrapping_add(1); 32]),
        padding: [b.wrapping_add(2); 32],
        ls_keys: vec![SecretEncKey {
            enc_type: ENC_TYPE_X25519,
            key: Zeroizing::new([b.wrapping_add(3); 32]),
        }],
    }
}

/// EN7 (ADR-025 on the simulated network): refusals, E2, E6, client
/// authorisation, the receiving lane's F-4, versions, the wait for E3, the
/// desired state again after a start, what the enrollment Destination
/// takes.
#[test]
fn en7_transport_contract() {
    let mut net = SimNet::unpaired(&["alice", "bob"], 107).expect("net");
    let id = enroll(&mut net, "alice", "bob");
    let _ = id;
    let bob = net.npub("bob");
    // Amendment of 2026-12-19 (owner decision, patch C1): the checks begin
    // once Alice's rotation of `kAB` is complete (C1's rows cover an
    // interrupted one).
    assert!(
        run_until(&mut net, 60_000, |n| rotated(n, "alice", "bob")),
        "rotation complete"
    );
    let (la, al) = lane(&net, "alice", 1);
    let (lb, bl) = lane(&net, "bob", 1);
    let bob_ref = al.keyring[&bl.hash].0.clone();
    // Alice's credential for Bob's lane: the rotated key on Bob's list.
    let kab = *net
        .n("alice")
        .db()
        .peer_lanes()
        .expect("peer lanes")
        .into_iter()
        .find(|p| p.npub == bob)
        .expect("Bob's lane row")
        .credential;
    assert_eq!(bl.published, vec![x25519_public(&kab)]);
    let refusals = |net: &SimNet| net.refusals.len();
    // E8.
    let r0 = refusals(&net);
    net.submit(
        "alice",
        Action::Send {
            id: la,
            to: [7; 32],
            kind: Kind::D3,
            bytes: vec![1],
        },
    );
    net.submit(
        "alice",
        Action::Send {
            id: la,
            to: bl.hash,
            kind: Kind::D3,
            bytes: vec![0; 6_572],
        },
    );
    net.submit(
        "alice",
        Action::Send {
            id: 999,
            to: bl.hash,
            kind: Kind::D3,
            bytes: vec![1],
        },
    );
    net.submit(
        "alice",
        Action::SetClients {
            id: la,
            version: 10_000,
            keys: (0..79u8).map(|i| x25519_public(&[i + 1; 32])).collect(),
        },
    );
    let mut small = [0u8; 32];
    small[0] = 1; // u = 1: of small order
    net.submit(
        "alice",
        Action::SetClients {
            id: la,
            version: 10_001,
            keys: vec![small],
        },
    );
    net.submit(
        "alice",
        Action::SetClients {
            id: la,
            version: 10_002,
            keys: vec![al.ls_public],
        },
    );
    net.submit(
        "alice",
        Action::OpenDestination {
            id: la,
            role: Role::Lane { n: 1 },
            keys: keys(40),
        },
    );
    net.submit(
        "alice",
        Action::OpenDestination {
            id: 500,
            role: Role::Discovery { slot: 0 },
            keys: keys(41),
        },
    );
    let got: Vec<(ActionKind, Refusal)> = net.refusals[r0..]
        .iter()
        .map(|r| (r.action, r.reason.clone()))
        .collect();
    assert_eq!(
        got,
        vec![
            (ActionKind::A7, Refusal::UnknownRemote),
            (ActionKind::A7, Refusal::TooLarge),
            (ActionKind::A7, Refusal::UnknownId),
            (ActionKind::A3, Refusal::TooManyKeys),
            (ActionKind::A3, Refusal::BadKey),
            (ActionKind::A3, Refusal::BadKey),
            (ActionKind::A1, Refusal::OtherKeys),
            (ActionKind::A1, Refusal::RoleNotSupported),
        ]
    );
    assert_eq!(
        lane(&net, "alice", 1).1.published,
        al.published,
        "list unchanged"
    );
    // An older version is ignored.
    net.submit(
        "alice",
        Action::SetClients {
            id: la,
            version: 1,
            keys: vec![],
        },
    );
    assert_eq!(lane(&net, "alice", 1).1.published, al.published);
    // E6: the same b33 but another Destination (other padding); a LeaseSet
    // key outside the statics. Nothing is delivered.
    let delivered0 = net.log.len();
    let mut other = bob_ref.clone();
    other.padding[0] ^= 1;
    let other_hash = other.hash();
    net.submit(
        "alice",
        Action::SetCredential {
            id: la,
            remote: other,
            key: Zeroizing::new(kab),
        },
    );
    net.submit(
        "alice",
        Action::Send {
            id: la,
            to: other_hash,
            kind: Kind::D3,
            bytes: vec![1],
        },
    );
    assert_eq!(net.mismatches, 1);
    // A credential not on Bob's published list: the LeaseSet does not
    // decrypt; nothing sent, nothing reported.
    let na = net.not_authorized;
    net.submit(
        "alice",
        Action::SetCredential {
            id: la,
            remote: bob_ref.clone(),
            key: Zeroizing::new([0x42; 32]),
        },
    );
    net.submit(
        "alice",
        Action::Send {
            id: la,
            to: bl.hash,
            kind: Kind::D3,
            bytes: vec![1],
        },
    );
    assert_eq!(net.not_authorized, na + 1);
    let mut wrong_static = bob_ref.clone();
    wrong_static.statics = vec![EncKey {
        enc_type: ENC_TYPE_X25519,
        key: x25519_public(&[0x33; 32]),
    }];
    // Allowlist it so that E2 does not come first.
    net.submit(
        "alice",
        Action::SetAllowlist {
            id: la,
            version: 50_000,
            statics: vec![bl.ls_public, x25519_public(&[0x33; 32])],
        },
    );
    net.submit(
        "alice",
        Action::SetCredential {
            id: la,
            remote: wrong_static,
            key: Zeroizing::new(kab),
        },
    );
    net.submit(
        "alice",
        Action::Send {
            id: la,
            to: bl.hash,
            kind: Kind::D3,
            bytes: vec![1],
        },
    );
    assert_eq!(net.mismatches, 2, "E6 for the LeaseSet key");
    let e6: Vec<_> = net
        .events("alice")
        .into_iter()
        .filter(|e| matches!(e, NodeEvent::PeerKeyMismatch { local, .. } if *local == la))
        .collect();
    assert_eq!(e6.len(), 2, "both E6 reached the node: {e6:?}");
    // E2: the allowlist without Bob's static.
    let e2 = net.status5;
    net.submit(
        "alice",
        Action::SetAllowlist {
            id: la,
            version: 50_001,
            statics: vec![],
        },
    );
    net.submit(
        "alice",
        Action::SetCredential {
            id: la,
            remote: bob_ref.clone(),
            key: Zeroizing::new([0x44; 32]),
        },
    );
    net.submit(
        "alice",
        Action::Send {
            id: la,
            to: bl.hash,
            kind: Kind::D3,
            bytes: vec![1],
        },
    );
    assert_eq!(net.status5, e2 + 1);
    assert!(
        net.n("alice").stat("access_refused") >= 1,
        "E2 reached the node"
    );
    assert_eq!(net.log.len(), delivered0, "nothing went to the network");
    // The receiving lane's F-4: Bob's allowlist without Alice drops her.
    net.submit(
        "bob",
        Action::SetAllowlist {
            id: lb,
            version: 50_000,
            statics: vec![],
        },
    );
    // A start emits the complete desired state again (decision 3): A1, A3,
    // A4, A5 of every open local Destination, before any A7.
    let ai = net.idx("alice");
    let mark = net.actions.len();
    net.restart(ai).expect("restart");
    let since_start: Vec<_> = net.actions[mark..]
        .iter()
        .filter(|a| a.node == ai)
        .cloned()
        .collect();
    let first_send = since_start
        .iter()
        .position(|a| a.kind == ActionKind::A7)
        .unwrap_or(since_start.len());
    let head = &since_start[..first_send];
    for (id, _, _) in net.n("alice").local_destinations() {
        assert!(head.iter().any(|a| a.id == id && a.kind == ActionKind::A1));
        assert!(head.iter().any(|a| a.id == id && a.kind == ActionKind::A3));
    }
    assert!(head.iter().any(|a| a.kind == ActionKind::A4 && a.id == la));
    assert!(
        head.iter()
            .any(|a| a.kind == ActionKind::A5 && a.remote == Some(bl.hash))
    );
    let la_now = lane(&net, "alice", 1).1;
    assert_eq!(la_now.published, al.published, "the node's own list again");
    assert_eq!(la_now.allowlist, al.allowlist);
    // Alice's message to Bob is dropped at Bob's lane until Bob's own
    // desired state is back.
    let f4 = net.f4_dropped;
    let g = groups_with(&mut net, "alice", "bob")[0].clone();
    say_now(&mut net, "alice", &g, "through F-4?");
    net.run_for(5_000).expect("run");
    assert!(net.f4_dropped > f4, "dropped by Bob's allowlist");
    let bi = net.idx("bob");
    net.restart(bi).expect("restart");
    assert!(run_until(&mut net, 300_000, |n| texts(n, "bob", &g)
        .iter()
        .any(|(_, t)| t == "through F-4?")));
    // The enrollment Destination takes only ENROLL_REQ and the ACKs of its
    // own responses.
    let (_, uri) = invite(&mut net, "alice", &opts(false));
    let _ = uri;
    let eid = enrollment(&net, "alice").expect("eid");
    let d0 = net.n("alice").stat("enroll_dropped");
    for t in [
        FrameType::Ping,
        FrameType::Event,
        FrameType::Ack,
        FrameType::KpFetch,
    ] {
        let f = Frame::new(t, [5; 16], inim_wire::body::empty_body())
            .encode()
            .expect("frame");
        net.inject_at(ai, eid, bl.hash, &f).expect("inject");
        net.inject_at(ai, eid, [0x77; 32], &f).expect("inject");
    }
    assert_eq!(net.n("alice").stat("enroll_dropped"), d0 + 8);
    // The response waits for its lane's E3.
    let mut net = SimNet::unpaired(&["alice", "carol"], 117).expect("net");
    net.publish_delay_ms = 6_500;
    let (id, uri) = invite(&mut net, "alice", &opts(true));
    // Used once the enrollment Destination's list is published: the
    // request's first datagram is then late only if the requester waits.
    assert!(run_until(&mut net, 60_000, |n| n
        .session_of("alice", Role::Enrollment)
        .is_some_and(|(_, s)| !s.published.is_empty())));
    let since = net.log.len();
    use_uri(&mut net, "carol", &uri);
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "carol", &id
    )));
    let ai = net.idx("alice");
    let (la, _) = lane(&net, "alice", 1);
    let accept_a3 = net
        .actions
        .iter()
        .filter(|a| a.node == ai && a.kind == ActionKind::A3 && a.id == la && a.size == 1)
        .map(|a| a.at)
        .min()
        .expect("the A3 with Carol's key");
    let resp_at = sent_frames(&net, "alice", FrameType::EnrollResp, since)[0]
        .0
        .at;
    assert!(
        resp_at >= accept_a3 + 6_500,
        "response at {resp_at} before E3 ({accept_a3} + 6500)"
    );
    // ... and the request waits for its own lane's E3 (owner decision
    // 2026-12-20): no earlier than 6.5 s after Carol's A3 that holds kAB.
    let ci = net.idx("carol");
    let (lc, _) = lane(&net, "carol", 1);
    let kab_a3 = net
        .actions
        .iter()
        .filter(|a| a.node == ci && a.kind == ActionKind::A3 && a.id == lc && a.size > 0)
        .map(|a| a.at)
        .min()
        .expect("the A3 with kAB");
    let req_at = sent_frames(&net, "carol", FrameType::EnrollReq, since)[0]
        .0
        .at;
    assert!(
        req_at >= kab_a3 + 6_500,
        "request at {req_at} before E3 ({kab_a3} + 6500)"
    );
    let _ = bob;
    report(&format!(
        "EN7 ADR-025 on the simulated network: E8 for an unknown remote, > 6 571 B, an unknown id, 79 keys, a key of small order, the own LeaseSet key, other keys for an open id, a discovery role; older version ignored; E6 for another Destination under the same b33 and for a LeaseSet key outside the statics; a credential off the list decrypts nothing; E2 before sending; the receiving lane's F-4 drops; after a start the complete desired state again before any send; the enrollment Destination drops PING, EVENT, a foreign ACK, KP_FETCH; the response {} ms after the accepting A3 and the request {} ms after the requester's A3 with kAB (E3 after 6 500 ms)",
        resp_at - accept_a3,
        req_at - kab_a3
    ));
}

// ------------------------------------------------------------------ EN8

/// EN8 (ADR-023 items 1–3, ADR-025 "Capacity of a lane"): with a lane of
/// one key, the second contact opens lane 2; a card names its lane; a
/// pending request takes a slot; a frame on the wrong lane is dropped.
#[test]
fn en8_lane_placement() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 108).expect("net");
    net.set_lane_keys("alice", 1).expect("lane size");
    net.set_lane_keys("bob", 1).expect("lane size");
    enroll(&mut net, "alice", "bob");
    let since = net.log.len();
    enroll(&mut net, "alice", "carol");
    let ai = net.idx("alice");
    assert!(
        net.actions.iter().any(|a| a.node == ai
            && a.kind == ActionKind::A1
            && a.role == Some(Role::Lane { n: 2 }))
    );
    let (l2, s2) = lane(&net, "alice", 2);
    let resp = sent_frames(&net, "alice", FrameType::EnrollResp, since)[0]
        .1
        .clone();
    let EnrollResult::Accepted(card) = EnrollResp::decode(&resp.body).expect("r").result else {
        panic!("not accepted")
    };
    let r = RemoteRef {
        signing: card.dest.signing,
        crypto: card.dest.crypto,
        padding: card.dest.padding,
        statics: vec![],
    };
    assert_eq!(r.hash(), s2.hash, "Carol's card names lane 2");
    let carol = net.npub("carol");
    assert_eq!(net.n("alice").lane_of(&carol), Some(l2));
    talk(&mut net, "alice", "bob", "EN8 lane 1");
    talk(&mut net, "alice", "carol", "EN8 lane 2");
    // Bob's frame arriving on Alice's lane 2 is dropped.
    let bh = lane(&net, "bob", 1).1.hash;
    let before = net.n("alice").stat("dropped_wrong_lane");
    let ping = Frame::new(FrameType::Ping, [4; 16], inim_wire::body::empty_body())
        .encode()
        .expect("ping");
    net.inject_at(ai, l2, bh, &ping).expect("inject");
    assert_eq!(net.n("alice").stat("dropped_wrong_lane"), before + 1);
    // Bob's lane 1 is full (Alice): Carol's invitation places her in his
    // lane 2, which his request's card names.
    let (id, uri) = invite(&mut net, "carol", &opts(true));
    let since = net.log.len();
    use_uri(&mut net, "bob", &uri);
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "carol", "bob", &id
    )));
    let req = EnrollReq::decode(
        &sent_frames(&net, "bob", FrameType::EnrollReq, since)[0]
            .1
            .body,
    )
    .expect("req");
    let r = RemoteRef {
        signing: req.card.dest.signing,
        crypto: req.card.dest.crypto,
        padding: req.card.dest.padding,
        statics: vec![],
    };
    assert_eq!(r.hash(), lane(&net, "bob", 2).1.hash);
    talk(&mut net, "carol", "bob", "EN8 Bob's lane 2");
    contract_clean(&net, "EN8");
    report(
        "EN8 lanes of one key: the inviter's second contact opened lane 2 (A1 Lane 2), its card named lane 2, messages both ways in both lanes; a contact's frame on another lane dropped; the invitee's full lane 1 sent the next request from lane 2",
    );
}

// ------------------------------------------------------------------ EN9

/// EN9 (spec §5.4 with ADR-005 "Text fields", from patch B1): the own
/// profile is cleaned before signing; a received one with a refused code
/// point is ignored; a pasted one is cleaned and signed again; an empty
/// name is absent.
#[test]
fn en9_profile_text_rule() {
    use inim_node::profile::{self, ProfileFields, ProfileRefusal};
    use k256::schnorr::SigningKey;
    let mut net = SimNet::new(&["alice", "bob"], 109).expect("net");
    let alice = net.npub("alice");
    let group = found(&mut net, "alice", &["bob"], &[]);
    let fields = ProfileFields {
        name: Some("Al\u{200F}ice".into()),
        display_name: Some("A\u{FE0F}\u{FE0F}".into()),
        about: Some("hi\u{E0041}\u{E0042} there\nsecond line".into()),
        automated: None,
    };
    net.call("alice", |n, now| n.set_profile(&fields, now))
        .expect("set");
    assert!(net.settle(600_000).expect("settle"));
    let p = net.n("bob").profile(&alice).expect("db").expect("profile");
    assert_eq!(p.fields.name.as_deref(), Some("Alice"));
    assert_eq!(p.fields.display_name.as_deref(), Some("A\u{FE0F}"));
    assert_eq!(p.fields.about.as_deref(), Some("hi there\nsecond line"));
    // A received kind 0 with a refused code point is ignored.
    let key = SigningKey::from_slice(&signer("alice")).expect("key");
    let raw = |content: &str, t: u64| {
        use nostr::prelude::{Kind, PublicKey, Signature, Timestamp, UnsignedEvent};
        let pk = PublicKey::from_slice(&key.verifying_key().to_bytes()).expect("pk");
        let u = UnsignedEvent::new(pk, Timestamp::from_secs(t), Kind::Metadata, [], content);
        let id = u.compute_id();
        let sig = key.sign_raw(id.as_bytes(), &[9; 32]).expect("sig");
        u.add_signature(Signature::from_slice(&sig.to_bytes()).expect("s"))
            .expect("event")
            .as_json()
    };
    let t = p.created_at + 100;
    let bad = raw("{\"name\":\"Eve\u{202E}lyn\"}", t);
    assert_eq!(
        profile::verify(&bad, &alice),
        Err(ProfileRefusal::FieldText)
    );
    let ev = inim_mls::cgka_traits::app_event::MarmotAppEvent::new(
        hex::encode(alice),
        t,
        profile::INIM_APP_KIND,
        vec![vec!["d".into(), profile::PROFILE_D_TAG.into()]],
        bad.clone(),
    );
    net.call("alice", |n, now| n.send_app_event(&group, &ev, now))
        .expect("send");
    assert!(net.settle(600_000).expect("settle"));
    assert_eq!(net.n("bob").stat("profile_field_text"), 1);
    let kept = net.n("bob").profile(&alice).expect("db").expect("profile");
    assert_eq!(
        kept.fields.name.as_deref(),
        Some("Alice"),
        "older valid one kept"
    );
    // A pasted own kind 0 with a refused code point: cleaned and signed
    // again with a fresh created_at.
    let pasted = raw("{\"name\":\"Bob\u{200E}by\",\"about\":\"x\"}", t + 1);
    net.call("alice", |n, now| n.import_profile(&pasted, now))
        .expect("import");
    let mine = net
        .n("alice")
        .profile(&alice)
        .expect("db")
        .expect("profile");
    assert_ne!(mine.event_json, pasted);
    assert_eq!(mine.fields.name.as_deref(), Some("Bobby"));
    assert!(mine.created_at > t + 1);
    assert_eq!(net.n("alice").stat("profile_reissued"), 1);
    assert!(profile::verify(&mine.event_json, &alice).is_ok());
    // An empty name is absent.
    let empty = raw("{\"name\":\"\",\"about\":\"x\"}", t);
    let e = profile::verify(&empty, &alice).expect("valid");
    assert_eq!(e.fields.name, None);
    assert_eq!(e.fields.about.as_deref(), Some("x"));
    report(
        "EN9 profile text rule: own fields cleaned before signing (RLM, tag text, a second selector removed; line feed of about kept); a received kind 0 with RLO ignored (profile_field_text), the older valid one kept; a pasted own kind 0 with LRM cleaned and signed again with a fresh created_at; an empty name absent",
    );
}

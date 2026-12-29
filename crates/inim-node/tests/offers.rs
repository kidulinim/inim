//! Phase 4 WP4 patch C2: transport offers between members of a group who
//! cannot reach each other (spec §6.6 Tier A, ADR-005
//! `inim.transport.offer.v1`), with the offer policy and the relay of an
//! offer to its target, on the simulated network, through the actions and
//! events of ADR-025 only. Rows OF1 … OF7 of docs/plans/p4-test-matrix.md:
//! groundwork of D06 (it closes on the stand, owner decision D10).
//!
//! Alice enrolls Bob and Carol (contacts of hers only) and founds a group
//! with both: Bob and Carol cannot reach each other until their offers meet.
mod support;

use std::collections::BTreeSet;

use inim_i2cp::keys::x25519_public;
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_node::db::{OfferPolicy, PeerLaneRow};
use inim_node::profile::INIM_APP_KIND;
use inim_node::sim::{Sent, SimNet, card_hash};
use inim_node::{
    CrashPoint, InviteOptions, NodeError, NodeEvent, Npub, OFFER_LIFETIME_S, OFFER_RETRY_S,
};
use inim_transport_api::{ActionKind, LocalId, Role};
use inim_wire::contact::{ContactCard, D_TAG_OFFER, DestRef, Offer};
use support::*;
use zeroize::Zeroizing;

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
        run_until(net, 300_000, |n| established(n, inviter, invitee, &id)),
        "{inviter} → {invitee} not established"
    );
}

fn set_policy(net: &mut SimNet, who: &str, p: OfferPolicy) {
    net.call(who, |n, now| n.set_offer_policy(p, now))
        .expect("set_offer_policy");
}

fn peer(net: &mut SimNet, who: &str, other: &str) -> Option<PeerLaneRow> {
    if !net.is_up(net.idx(who)) {
        return None;
    }
    let o = net.npub(other);
    net.n(who)
        .db()
        .peer_lanes()
        .expect("peer lanes")
        .into_iter()
        .find(|p| p.npub == o)
}

/// Bob and Carol are peers of each other by offers.
fn met(net: &mut SimNet, a: &str, b: &str) -> bool {
    peer(net, a, b).is_some() && peer(net, b, a).is_some()
}

/// Alice enrolls `others` and founds a group with all of them; the
/// members' policies set first. Returns the group.
fn group_of(net: &mut SimNet, policy: OfferPolicy, others: &[&str]) -> Vec<u8> {
    let with: Vec<(&str, OfferPolicy)> = others.iter().map(|o| (*o, policy)).collect();
    group_with(net, &with)
}

/// [`group_of`] with a policy per member.
fn group_with(net: &mut SimNet, others: &[(&str, OfferPolicy)]) -> Vec<u8> {
    for (o, p) in others {
        set_policy(net, o, *p);
        enroll(net, "alice", o);
    }
    let names: Vec<&str> = others.iter().map(|(x, _)| *x).collect();
    new_group(net, &names)
}

/// Alice founds a group with `names`; returns it once created.
fn new_group(net: &mut SimNet, names: &[&str]) -> Vec<u8> {
    let m: Vec<Npub> = names.iter().map(|x| net.npub(x)).collect();
    let _ = net.events("alice");
    let op = net
        .call("alice", |n, now| n.create_group("c2", &m, &[], now))
        .expect("create_group");
    let mut g = None;
    assert!(
        run_until(net, 300_000, |n| {
            if g.is_none() {
                g = n.events("alice").into_iter().find_map(|e| match e {
                    NodeEvent::GroupCreated { op: o, group } if o == op => Some(group),
                    _ => None,
                });
            }
            g.is_some()
        }),
        "group created"
    );
    g.expect("group")
}

/// The held offers of `who`: members.
fn pending(net: &mut SimNet, who: &str) -> Vec<Npub> {
    if !net.is_up(net.idx(who)) {
        return Vec::new();
    }
    net.n(who)
        .pending_offers()
        .expect("pending")
        .into_iter()
        .map(|(n, _)| n)
        .collect()
}

/// `who` sends `content` as an offer payload in `group`.
fn send_offer(net: &mut SimNet, who: &str, group: &[u8], content: String, k: u64) {
    let npub = net.npub(who);
    let ev = MarmotAppEvent::new(
        hex::encode(npub),
        net.now / 1000 + k,
        INIM_APP_KIND,
        vec![vec!["d".into(), D_TAG_OFFER.into()]],
        content,
    );
    net.call(who, |n, now| n.send_app_event(group, &ev, now))
        .expect("send_app_event");
}

fn card_of(net: &mut SimNet, who: &str, other: &str) -> ContactCard {
    ContactCard::decode(&peer(net, who, other).expect("a peer").card).expect("card")
}

/// A card of `who`'s npub naming `like`'s Destination and statics.
fn signed_card(net: &SimNet, who: &str, like: &ContactCard, t: u64) -> ContactCard {
    let i = net.idx(who);
    let mut c = ContactCard {
        npub: net.npub(who),
        dest: DestRef {
            signing: like.dest.signing,
            crypto: like.dest.crypto,
            padding: like.dest.padding,
        },
        statics: like.statics.clone(),
        features: Vec::new(),
        created_at: t,
        sig: [0; 64],
    };
    c.sign(net.nodes[i].opts.nostr_secret.expose(), &[7; 32])
        .expect("sign");
    c
}

fn is_session(net: &SimNet, who: &str, id: LocalId) -> bool {
    net.nodes[net.idx(who)].sessions.contains_key(&id)
}

fn quiet(net: &SimNet, what: &str) {
    assert!(net.refusals.is_empty(), "{what}: E8 {:?}", net.refusals);
    assert_eq!(net.status5, 0, "{what}: E2");
    assert_eq!(net.mismatches, 0, "{what}: E6");
}

/// The offers `who` holds in `group` (received and own): (author, offer).
fn offers(net: &mut SimNet, who: &str, group: &[u8]) -> Vec<(Npub, Offer)> {
    rows(net, who, group)
        .into_iter()
        .filter_map(|r| {
            let app = MarmotAppEvent::decode(&r.payload).ok()?;
            (app.kind == INIM_APP_KIND && app.first_tag_value("d") == Some(D_TAG_OFFER))
                .then(|| {
                    Offer::from_content(&app.content)
                        .ok()
                        .map(|o| (r.author, o))
                })
                .flatten()
        })
        .collect()
}

fn count(evs: &[NodeEvent], f: impl Fn(&NodeEvent) -> bool) -> usize {
    evs.iter().filter(|e| f(e)).count()
}

fn lane_hash(net: &SimNet, who: &str, id: LocalId) -> [u8; 32] {
    net.nodes[net.idx(who)].sessions[&id].hash
}

/// One message from `a` and one from `b` in `group`, each delivered once
/// to every other member.
fn talk(net: &mut SimNet, group: &[u8], who: &[&str], tag: &str) {
    let mut sent = Vec::new();
    for w in who {
        let t = format!("{tag}: from {w}");
        say_now(net, w, group, &t);
        sent.push((*w, t));
    }
    assert!(
        run_until(net, 600_000, |n| {
            sent.iter().all(|(w, t)| {
                who.iter()
                    .filter(|o| *o != w)
                    .all(|o| texts(n, o, group).iter().any(|(_, x)| x == t))
            })
        }),
        "{tag}: not delivered"
    );
    for (w, t) in &sent {
        for o in who.iter().filter(|o| *o != w) {
            assert_eq!(
                texts(net, o, group).iter().filter(|(_, x)| x == t).count(),
                1,
                "{tag}: {t} at {o} once"
            );
        }
    }
}

// ------------------------------------------------------------------ OF1

/// OF1 (D06 groundwork): with policy `auto`, Bob and Carol (contacts of
/// Alice only) each send one offer to the other on joining; Alice relays
/// each to its target; their offers meet and they reach each other.
#[test]
fn of1_offers_meet_through_a_relay() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 301).expect("net");
    let g = group_of(&mut net, OfferPolicy::Auto, &["bob", "carol"]);
    let t0 = net.now;
    assert!(
        run_until(&mut net, 600_000, |n| met(n, "bob", "carol")),
        "Bob and Carol meet"
    );
    let took = net.now - t0;
    talk(&mut net, &g, &["alice", "bob", "carol"], "OF1");
    let (bi, ci) = (net.idx("bob"), net.idx("carol"));
    let bc = peer(&mut net, "bob", "carol").expect("row");
    let cb = peer(&mut net, "carol", "bob").expect("row");
    let (bn, cn) = (net.npub("bob"), net.npub("carol"));
    let bl = net.n("bob").lane_of(&cn).expect("lane");
    let cl = net.n("carol").lane_of(&bn).expect("lane");
    // Each holds the other's key on its list and its own credential for the
    // other's lane: the public halves crossed, never the private ones.
    assert_eq!(bc.client_key, x25519_public(&cb.credential));
    assert_eq!(cb.client_key, x25519_public(&bc.credential));
    assert!(bc.inviter.is_none() && bc.bootstrap_until.is_none());
    let bob_ring = &net.nodes[bi].sessions[&bl].keyring;
    assert_eq!(
        bob_ring.get(&lane_hash(&net, "carol", cl)).map(|(_, k)| *k),
        Some(x25519_public(&bc.credential))
    );
    let _ = ci;
    let relayed = net.n("alice").stat("offer_relayed");
    let (sb, sc) = (
        net.n("bob").stat("offer_sent"),
        net.n("carol").stat("offer_sent"),
    );
    report(&format!(
        "OF1 Bob and Carol met by offers in {took} ms (Alice relayed {relayed}, Bob sent {sb}, Carol sent {sc})"
    ));
}

// ------------------------------------------------------------------ OF2

/// OF2 (spec §6.6 policy): under `ask` an offer is held until the user
/// accepts or refuses it (one `OfferRequest` per member, the accepting side
/// completes at once); `never` sends none and takes none; a refused member
/// gets nothing from me any more and its offers are dropped; a member that
/// was `never` and turns `ask` offers then, and its resend brings the offer
/// it dropped back.
#[test]
fn of2_ask_never_refuse() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol", "dave"], 302).expect("net");
    let g = group_with(
        &mut net,
        &[
            ("bob", OfferPolicy::Ask),
            ("carol", OfferPolicy::Ask),
            ("dave", OfferPolicy::Never),
        ],
    );
    let (bn, cn, dn) = (net.npub("bob"), net.npub("carol"), net.npub("dave"));
    assert!(
        run_until(&mut net, 600_000, |n| pending(n, "bob") == vec![cn]
            && pending(n, "carol") == vec![bn]
            && n.n("dave").stat("offer_refused_policy") >= 2),
        "offers held"
    );
    assert_eq!(net.n("dave").stat("offer_sent"), 0, "never: no offer");
    assert!(peer(&mut net, "bob", "carol").is_none() && peer(&mut net, "carol", "bob").is_none());
    assert_eq!(
        net.n("bob").pending_offers().expect("pending"),
        vec![(cn, g.clone())]
    );
    let to_dave: BTreeSet<Npub> = offers(&mut net, "alice", &g)
        .into_iter()
        .filter(|(_, o)| o.to == dn)
        .map(|(a, _)| a)
        .collect();
    assert_eq!(to_dave, BTreeSet::from([bn, cn]), "both offered to Dave");
    let r = net.call("bob", |n, now| n.accept_offer(&dn, now));
    assert!(
        matches!(r, Err(NodeError::Refused("no_such_offer"))),
        "{r:?}"
    );
    net.call("bob", |n, now| n.accept_offer(&cn, now))
        .expect("accept");
    assert!(
        peer(&mut net, "bob", "carol").is_some(),
        "Bob's side at once"
    );
    assert!(
        peer(&mut net, "carol", "bob").is_none(),
        "Carol's waits for her"
    );
    net.call("carol", |n, now| n.accept_offer(&bn, now))
        .expect("accept");
    assert!(run_until(&mut net, 300_000, |n| met(n, "bob", "carol")));
    talk(&mut net, &g, &["alice", "bob", "carol"], "OF2 ask");
    for w in ["bob", "carol"] {
        let ev = net.events(w);
        assert_eq!(
            count(&ev, |e| matches!(e, NodeEvent::OfferRequest { .. })),
            1,
            "{w}"
        );
        assert_eq!(
            count(&ev, |e| matches!(e, NodeEvent::OfferCompleted { .. })),
            1,
            "{w}"
        );
    }
    // Dave turns `ask`: he offers to both now
    set_policy(&mut net, "dave", OfferPolicy::Ask);
    let t1 = net.now;
    assert!(
        run_until(&mut net, 600_000, |n| pending(n, "bob") == vec![dn]
            && pending(n, "carol") == vec![dn]),
        "Dave's offers held"
    );
    net.call("bob", |n, now| n.refuse_offer(&dn, now))
        .expect("refuse");
    let bob_to_dave = offers(&mut net, "alice", &g)
        .iter()
        .filter(|(a, o)| *a == bn && o.to == dn)
        .count();
    assert!(net.n("bob").db().offer_out(&dn).expect("row").is_none());
    assert!(pending(&mut net, "bob").is_empty());
    net.call("carol", |n, now| n.accept_offer(&dn, now))
        .expect("accept");
    // Dave dropped Carol's first offer under `never`; his resend brings
    // her answer back
    assert!(
        run_until(&mut net, 3_600_000, |n| pending(n, "dave") == vec![cn]),
        "Dave holds Carol's offer"
    );
    assert!(net.now - t1 >= OFFER_RETRY_S * 1000, "after the resend");
    assert!(net.n("dave").stat("offer_resent") >= 1);
    assert!(net.n("carol").stat("offer_repeat_answered") >= 1);
    net.call("dave", |n, now| n.accept_offer(&cn, now))
        .expect("accept");
    assert!(run_until(&mut net, 300_000, |n| met(n, "carol", "dave")));
    talk(
        &mut net,
        &g,
        &["alice", "carol", "dave"],
        "OF2 never then ask",
    );
    // Bob, who refused Dave: Dave's resends dropped, nothing from Bob
    assert!(run_until(&mut net, 7_200_000, |n| n
        .n("bob")
        .stat("offer_refused_before")
        >= 1));
    assert!(peer(&mut net, "bob", "dave").is_none() && peer(&mut net, "dave", "bob").is_none());
    assert_eq!(
        offers(&mut net, "alice", &g)
            .iter()
            .filter(|(a, o)| *a == bn && o.to == dn)
            .count(),
        bob_to_dave,
        "no offer from Bob after the refusal"
    );
    quiet(&net, "OF2");
    report(&format!(
        "OF2 ask: Bob and Carol held one offer each (one OfferRequest each), Bob's side completed on his acceptance, Carol's on hers, messages delivered; never: Dave sent none and dropped {} offers; Dave turned ask and offered; Bob refused (his offer to Dave deleted, Dave's resends dropped: offer_refused_before {}), Carol accepted, Dave's resend after {} s brought her offer back (offer_repeat_answered {}), Dave accepted, messages delivered; E8 0",
        net.n("dave").stat("offer_refused_policy"),
        net.n("bob").stat("offer_refused_before"),
        OFFER_RETRY_S,
        net.n("carol").stat("offer_repeat_answered"),
    ));
}

// ------------------------------------------------------------------ OF3

/// OF3: the relay of Bob's offer to Carol is lost (Alice's copies dropped
/// for as long as she tries: ten minutes and a half; nine until Phase 5
/// patch 3, when her attempts fell at other times). Bob meets Carol's offer
/// and completes; Carol's resend after 10 minutes reaches Bob, who answers
/// with his offer again, and they meet.
#[test]
fn of3_lost_relay_and_resend() {
    use std::cell::RefCell;
    use std::rc::Rc;
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 303).expect("net");
    for o in ["bob", "carol"] {
        set_policy(&mut net, o, OfferPolicy::Auto);
        enroll(&mut net, "alice", o);
    }
    let (ai, bi, ci) = (net.idx("alice"), net.idx("bob"), net.idx("carol"));
    let until = net.now + 630_000;
    let bobs: Rc<RefCell<BTreeSet<Vec<u8>>>> = Rc::default();
    let seen = bobs.clone();
    let dropped = Rc::new(RefCell::new(0u32));
    let d = dropped.clone();
    net.drop_filter = Some(Box::new(move |s: &Sent| {
        let Ok(f) = inim_wire::Frame::decode(&s.bytes) else {
            return false;
        };
        if f.t != inim_wire::FrameType::Event {
            return false;
        }
        if s.from == bi && s.to == Some(ai) {
            seen.borrow_mut().insert(f.body);
            return false;
        }
        if s.from == ai && s.to == Some(ci) && s.at < until && seen.borrow().contains(&f.body) {
            *d.borrow_mut() += 1;
            return true;
        }
        false
    }));
    let g = new_group(&mut net, &["bob", "carol"]);
    let t0 = net.now;
    assert!(
        run_until(&mut net, 3_600_000, |n| met(n, "bob", "carol")),
        "Bob and Carol meet"
    );
    let took = net.now - t0;
    let lost = *dropped.borrow();
    assert!(lost >= 1, "a relay dropped");
    assert!(took >= OFFER_RETRY_S * 1000, "after Carol's resend");
    let resent = net.n("carol").stat("offer_resent");
    let answered = net.n("bob").stat("offer_repeat_answered");
    assert!(resent >= 1 && answered >= 1);
    net.drop_filter = None;
    talk(&mut net, &g, &["alice", "bob", "carol"], "OF3");
    quiet(&net, "OF3");
    report(&format!(
        "OF3 the relay of Bob's offer to Carol lost ({lost} copies dropped for 10.5 min): Bob completed on Carol's offer; Carol resent after {OFFER_RETRY_S} s ({resent}), Bob answered with his offer again ({answered}); they met after {took} ms; messages delivered once; E8 0"
    ));
}

// ------------------------------------------------------------------ OF4

/// OF4: crashes inside an offer. Carol crashes with her offer stored and
/// not sent (`OfferAfterPersisted`): after her start it goes out once. Bob
/// crashes with Carol made his peer and nothing emitted
/// (`OfferAfterCompleted`): after his start the lane's lists and his
/// credential come up from the stored rows. They meet; restarts keep it.
#[test]
fn of4_crash_points() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 313).expect("net");
    for o in ["bob", "carol"] {
        set_policy(&mut net, o, OfferPolicy::Auto);
        enroll(&mut net, "alice", o);
    }
    let (bi, ci) = (net.idx("bob"), net.idx("carol"));
    net.n("carol").arm_crash(CrashPoint::OfferAfterPersisted);
    net.n("bob").arm_crash(CrashPoint::OfferAfterCompleted);
    let g = new_group(&mut net, &["bob", "carol"]);
    assert!(
        run_until(&mut net, 600_000, |n| !n.is_up(ci)),
        "Carol's crash"
    );
    net.run_for(2_000).expect("run");
    net.start(ci).expect("start");
    assert_eq!(
        net.n("carol").stat("offer_resent_after_start"),
        1,
        "the stored offer sent after the start"
    );
    assert!(
        run_until(&mut net, 3_600_000, |n| !n.is_up(bi)),
        "Bob's crash"
    );
    net.run_for(2_000).expect("run");
    let a0 = net.actions.len();
    net.start(bi).expect("start");
    let cn = net.npub("carol");
    let bl = net
        .n("bob")
        .lane_of(&cn)
        .expect("Carol placed after the start");
    let bacts: Vec<_> = net.actions[a0..]
        .iter()
        .filter(|a| a.node == bi && a.id == bl)
        .map(|a| a.kind)
        .collect();
    assert!(
        bacts.contains(&ActionKind::A3)
            && bacts.contains(&ActionKind::A4)
            && bacts.contains(&ActionKind::A5),
        "{bacts:?}"
    );
    assert!(
        run_until(&mut net, 3_600_000, |n| met(n, "bob", "carol")),
        "Bob and Carol meet"
    );
    talk(&mut net, &g, &["alice", "bob", "carol"], "OF4");
    let carols: Vec<_> = offers(&mut net, "alice", &g)
        .into_iter()
        .filter(|(a, o)| *a == cn && o.to == net.npub("bob"))
        .collect();
    assert!(!carols.is_empty());
    for i in [net.idx("alice"), bi, ci] {
        net.restart(i).expect("restart");
    }
    talk(&mut net, &g, &["alice", "bob", "carol"], "OF4 restarted");
    for w in ["bob", "carol"] {
        assert!(net.n(w).db().offers_out().expect("rows").is_empty(), "{w}");
        assert!(net.n(w).db().offers_in().expect("rows").is_empty(), "{w}");
    }
    quiet(&net, "OF4");
    report(&format!(
        "OF4 Carol crashed at OfferAfterPersisted: her offer sent once after the start; Bob crashed at OfferAfterCompleted: after his start A3, A4, A5 for the lane Carol is placed in; they met; messages delivered once, and after restarts of all three; no offer rows left; Carol's offers seen by Alice: {}; E8 0",
        carols.len()
    ));
}

// ------------------------------------------------------------------ OF5

/// OF5 (spec §6.6, ADR-005 `inim.transport.offer.v1`): offers that do not
/// make a peer, each counted: not a payload, another npub's card, a card
/// from the future, a key that is my own LeaseSet key, a key already on a
/// list of mine, a card naming my own Destination or another contact's,
/// from a contact (`offer_known`), from a blocked member. Then a valid one
/// is held (`ask`) and makes a peer once accepted.
#[test]
fn of5_offer_rules() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 304).expect("net");
    let g = group_with(
        &mut net,
        &[("bob", OfferPolicy::Never), ("carol", OfferPolicy::Ask)],
    );
    let (an, bn, cn) = (net.npub("alice"), net.npub("bob"), net.npub("carol"));
    assert!(
        run_until(&mut net, 600_000, |n| n
            .n("bob")
            .stat("offer_refused_policy")
            >= 1),
        "Carol's offer reached Bob"
    );
    let carol_seen = card_of(&mut net, "alice", "carol");
    let alice_seen = card_of(&mut net, "carol", "alice");
    let bob_seen = card_of(&mut net, "alice", "bob");
    let alice_key = peer(&mut net, "carol", "alice").expect("row").client_key;
    let ci = net.idx("carol");
    let carol_ls = net.nodes[ci].sessions[&net.nodes[ci].lane1.expect("lane 1")].ls_public;
    let t = net.now / 1000;
    let key = x25519_public(&[5; 32]);
    let offer = |card: ContactCard, key: [u8; 32]| {
        Offer { to: cn, key, card }.to_content().expect("content")
    };
    let mut future = signed_card(
        &net,
        "bob",
        &bob_seen,
        t + inim_wire::contact::FUTURE_SKEW_S + 600,
    );
    future
        .sign(
            net.nodes[net.idx("bob")].opts.nostr_secret.expose(),
            &[9; 32],
        )
        .expect("sign");
    // (sender, payload, the counter at Carol it must move)
    let cases: Vec<(&str, String, &str)> = vec![
        ("alice", "not a payload".into(), "offer_invalid"),
        (
            "alice",
            offer(signed_card(&net, "bob", &bob_seen, t), key),
            "offer_wrong_npub",
        ),
        ("bob", offer(future, key), "offer_invalid"),
        (
            "bob",
            offer(signed_card(&net, "bob", &bob_seen, t), carol_ls),
            "offer_bad_key",
        ),
        (
            "bob",
            offer(signed_card(&net, "bob", &bob_seen, t), alice_key),
            "offer_key_in_use",
        ),
        (
            "bob",
            offer(signed_card(&net, "bob", &carol_seen, t), key),
            "offer_own_dest",
        ),
        (
            "bob",
            offer(signed_card(&net, "bob", &alice_seen, t), key),
            "offer_dest_in_use",
        ),
        (
            "alice",
            offer(signed_card(&net, "alice", &alice_seen, t), key),
            "offer_known",
        ),
    ];
    for (k, (who, body, stat)) in cases.into_iter().enumerate() {
        let b0 = net.n("carol").stat(stat);
        send_offer(&mut net, who, &g, body, k as u64 + 1);
        assert!(
            run_until(&mut net, 300_000, |n| n.n("carol").stat(stat) > b0),
            "{stat} not counted"
        );
    }
    assert!(pending(&mut net, "carol").is_empty(), "nothing held");
    assert!(peer(&mut net, "carol", "bob").is_none());
    // blocked
    net.call("carol", |n, now| n.block(&bn, now))
        .expect("block");
    let b0 = net.n("carol").stat("offer_blocked");
    let body = offer(signed_card(&net, "bob", &bob_seen, t), key);
    send_offer(&mut net, "bob", &g, body, 20);
    assert!(run_until(&mut net, 300_000, |n| n
        .n("carol")
        .stat("offer_blocked")
        > b0));
    assert!(pending(&mut net, "carol").is_empty());
    net.call("carol", |n, now| n.unblock(&bn, now))
        .expect("unblock");
    // a valid one: held, then a peer
    let bob_sk = Zeroizing::new([6u8; 32]);
    let body = offer(
        signed_card(&net, "bob", &bob_seen, t + 1),
        x25519_public(&bob_sk),
    );
    send_offer(&mut net, "bob", &g, body, 21);
    assert!(run_until(&mut net, 300_000, |n| pending(n, "carol") == vec![bn]));
    net.call("carol", |n, now| n.accept_offer(&bn, now))
        .expect("accept");
    let row = peer(&mut net, "carol", "bob").expect("a peer of Carol");
    assert_eq!(row.client_key, x25519_public(&bob_sk));
    let _ = an;
    quiet(&net, "OF5");
    report(
        "OF5 offers to Carol refused, each counted, nothing held: not a payload, another npub's card, a card from the future, her own LeaseSet key, a key on her list, a card naming her own Destination, naming another contact's, from a contact with another key, from a blocked member; a valid offer held under ask and made a peer once accepted, with the offered key on her list; E8 0",
    );
}

// ------------------------------------------------------------------ OF6

/// OF6 (lanes, ADR-023): with lane 1 full (`lane_keys` 1) Bob places Carol
/// in lane 2 for his offer; the lane, with only the offer in it (Carol
/// `never`), stays open past `lane_idle_s`; they meet in it once she turns
/// `ask`. Carol migrates her lane: Bob, an
/// offer peer with no 1:1 group, gets her new card in an offer and follows.
/// Bob revokes Carol: lane 2 empties and closes.
#[test]
fn of6_offer_lanes() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 305).expect("net");
    net.set_lane_keys("bob", 1).expect("lane keys");
    net.set_lane_idle("bob", 60).expect("lane idle");
    let g = group_with(
        &mut net,
        &[("bob", OfferPolicy::Auto), ("carol", OfferPolicy::Never)],
    );
    let (bn, cn) = (net.npub("bob"), net.npub("carol"));
    let bi = net.idx("bob");
    assert!(run_until(&mut net, 600_000, |n| n
        .n("carol")
        .stat("offer_refused_policy")
        >= 1));
    let row = net
        .n("bob")
        .db()
        .offer_out(&cn)
        .expect("row")
        .expect("Bob's offer");
    let (l2, _) = net
        .session_of("bob", Role::Lane { n: 2 })
        .expect("lane 2 up");
    assert_eq!(row.local_id, l2, "placed in lane 2");
    let mine = offers(&mut net, "alice", &g)
        .into_iter()
        .find(|(a, o)| *a == bn && o.to == cn)
        .expect("Bob's offer")
        .1;
    assert_eq!(
        card_hash(&mine.card),
        lane_hash(&net, "bob", l2),
        "the card of lane 2"
    );
    net.run_for(300_000).expect("run");
    assert!(is_session(&net, "bob", l2), "an offer keeps lane 2 open");
    assert!(
        peer(&mut net, "bob", "carol").is_none(),
        "only the offer in it"
    );
    // Carol turns `ask`: Bob completes on her offer; her resend brings his
    // back, she accepts
    set_policy(&mut net, "carol", OfferPolicy::Ask);
    assert!(
        run_until(&mut net, 3_600_000, |n| pending(n, "carol") == vec![bn]),
        "Carol holds Bob's offer"
    );
    net.call("carol", |n, now| n.accept_offer(&bn, now))
        .expect("accept");
    assert!(run_until(&mut net, 600_000, |n| met(n, "bob", "carol")));
    assert_eq!(net.n("bob").lane_of(&cn), Some(l2));
    talk(&mut net, &g, &["alice", "bob", "carol"], "OF6");
    // Carol migrates her lane 1 (Alice's and Bob's)
    let mut new = None;
    for _ in 0..60 {
        match net.call("carol", |n, now| n.migrate_lane(1, now)) {
            Ok(id) => {
                new = Some(id);
                break;
            }
            Err(NodeError::Refused("lane_busy")) => net.run_for(10_000).expect("run"),
            Err(e) => panic!("{e:?}"),
        }
    }
    let new = new.expect("migrated");
    let h = lane_hash(&net, "carol", new);
    assert!(
        run_until(&mut net, 600_000, |n| peer(n, "bob", "carol").is_some_and(
            |p| card_hash(&ContactCard::decode(&p.card).expect("c")) == h
        ) && peer(n, "alice", "carol")
            .is_some_and(|p| card_hash(
                &ContactCard::decode(&p.card).expect("c")
            ) == h)),
        "Alice and Bob follow"
    );
    assert!(net.n("carol").stat("offer_sent") >= 1);
    talk(&mut net, &g, &["alice", "bob", "carol"], "OF6 migrated");
    // Bob revokes Carol: lane 2 empties and closes
    let a0 = net.actions.len();
    net.call("bob", |n, now| n.revoke_contact(&cn, now))
        .expect("revoke");
    assert!(
        run_until(&mut net, 600_000, |n| !is_session(n, "bob", l2)),
        "lane 2 closed"
    );
    assert!(
        net.actions[a0..]
            .iter()
            .any(|a| a.node == bi && a.id == l2 && a.kind == ActionKind::A2)
    );
    net.run_for(OFFER_RETRY_S * 3000).expect("run");
    assert!(
        net.n("bob").db().offer_out(&cn).expect("row").is_none(),
        "no new offer"
    );
    quiet(&net, "OF6");
    report(
        "OF6 lane 1 of Bob full (lane_keys 1): his offer to Carol placed in lane 2 with lane 2's card; lane 2 open past lane_idle_s with only the offer in it; they met in lane 2; Carol migrated her lane 1: Alice took a card update, Bob (an offer peer, no 1:1 group) an offer with her new card, both followed; Bob revoked Carol: lane 2 emptied and closed (A2), no new offer to her; E8 0",
    );
}

// ------------------------------------------------------------------ OF7

/// OF7 (patch C2b, the end of an unanswered offer): Bob (lane size one key,
/// `lane_idle_s` 60) and Carol, both `ask`, hold each other's offer and
/// answer none. Bob's offer, in lane 2, keeps the lane open until
/// `OFFER_LIFETIME_S` after it was made; then both offers expire, lane 2
/// closes, and neither sends a new offer (not after a day, not after Bob's
/// restart). Carol accepts Bob's held offer late: she offers afresh, Bob
/// offers afresh in a new lane 2, Carol replaces his stale key and card,
/// Bob accepts, they meet.
#[test]
fn of7_unanswered_offer_expires() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 307).expect("net");
    net.set_lane_keys("bob", 1).expect("lane keys");
    net.set_lane_idle("bob", 60).expect("lane idle");
    let g = group_with(
        &mut net,
        &[("bob", OfferPolicy::Ask), ("carol", OfferPolicy::Ask)],
    );
    let (bn, cn) = (net.npub("bob"), net.npub("carol"));
    let (ai, bi, ci) = (net.idx("alice"), net.idx("bob"), net.idx("carol"));
    assert!(
        run_until(&mut net, 600_000, |n| pending(n, "bob") == vec![cn]
            && pending(n, "carol") == vec![bn]),
        "both offers held"
    );
    let row = net
        .n("bob")
        .db()
        .offer_out(&cn)
        .expect("row")
        .expect("Bob's offer");
    let (l2, _) = net
        .session_of("bob", Role::Lane { n: 2 })
        .expect("lane 2 up");
    assert_eq!(row.local_id, l2);
    let old_key = x25519_public(&row.key);
    let end = (row.created_at + OFFER_LIFETIME_S) * 1000;
    // an hour before the end: still offered, lane 2 open, sent again
    net.run_until(end - 3_600_000).expect("run");
    assert!(net.n("bob").db().offer_out(&cn).expect("row").is_some());
    assert!(
        is_session(&net, "bob", l2),
        "lane 2 open while the offer lives"
    );
    let resent = net.n("bob").stat("offer_resent");
    assert!(resent >= 10, "resent {resent}");
    // the end: both offers expire, lane 2 closes
    let a0 = net.actions.len();
    net.run_until(end + 300_000).expect("run");
    for (w, other) in [("bob", cn), ("carol", bn)] {
        assert!(
            net.n(w).db().offer_out(&other).expect("row").is_none(),
            "{w}"
        );
        assert!(net.n(w).db().offer_expired(&other).expect("row"), "{w}");
        assert_eq!(net.n(w).stat("offer_expired"), 1, "{w}");
        let ev = net.events(w);
        assert_eq!(
            count(
                &ev,
                |e| matches!(e, NodeEvent::OfferExpired { npub } if *npub == other)
            ),
            1,
            "{w}"
        );
    }
    assert!(!is_session(&net, "bob", l2), "lane 2 closed");
    assert!(
        net.actions[a0..]
            .iter()
            .any(|a| a.node == bi && a.id == l2 && a.kind == ActionKind::A2)
    );
    // no new offer: a day later, and after Bob's restart (he looks through
    // every group at a start)
    let seen = offers(&mut net, "alice", &g).len();
    net.restart(bi).expect("restart");
    net.run_for(86_400_000).expect("run");
    assert_eq!(offers(&mut net, "alice", &g).len(), seen, "no new offer");
    assert!(net.n("bob").db().offer_out(&cn).expect("row").is_none());
    assert!(net.n("carol").db().offer_out(&bn).expect("row").is_none());
    // the held offers stay held
    assert_eq!(pending(&mut net, "bob"), vec![cn]);
    assert_eq!(pending(&mut net, "carol"), vec![bn]);
    // Carol accepts Bob's held, expired offer
    net.call("carol", |n, now| n.accept_offer(&bn, now))
        .expect("accept");
    let stale = peer(&mut net, "carol", "bob").expect("Carol's side complete");
    assert_eq!(stale.client_key, old_key, "the stale key at first");
    assert!(!net.n("carol").db().offer_expired(&bn).expect("row"));
    // Bob offers afresh in a new lane 2; Carol replaces his key and card
    assert!(
        run_until(&mut net, 600_000, |n| n
            .n("carol")
            .stat("offer_key_replaced")
            >= 1),
        "Carol replaced Bob's key"
    );
    let fresh = net
        .n("bob")
        .db()
        .offer_out(&cn)
        .expect("row")
        .expect("Bob's fresh offer");
    let (l2b, _) = net
        .session_of("bob", Role::Lane { n: 2 })
        .expect("a new lane 2");
    assert_ne!(l2b, l2, "a new lane 2");
    assert_eq!(fresh.local_id, l2b);
    assert!(!net.n("bob").db().offer_expired(&cn).expect("row"));
    let row = peer(&mut net, "carol", "bob").expect("row");
    assert_eq!(row.client_key, x25519_public(&fresh.key));
    assert_eq!(
        card_hash(&ContactCard::decode(&row.card).expect("card")),
        lane_hash(&net, "bob", l2b)
    );
    assert_eq!(pending(&mut net, "bob"), vec![cn]);
    net.call("bob", |n, now| n.accept_offer(&cn, now))
        .expect("accept");
    assert!(run_until(&mut net, 600_000, |n| met(n, "bob", "carol")));
    assert_eq!(net.n("bob").lane_of(&cn), Some(l2b));
    talk(&mut net, &g, &["alice", "bob", "carol"], "OF7");
    let _ = (ai, ci);
    quiet(&net, "OF7");
    report(&format!(
        "OF7 Bob's and Carol's offers held unanswered (ask); Bob's in lane 2 (lane size one key, idle 60 s): open and sent again {resent} times until {OFFER_LIFETIME_S} s after it was made; then both expired (OfferExpired once each), lane 2 closed (A2), no new offer for a day nor after Bob's restart, the held offers still held; Carol accepted Bob's expired offer: her side complete with the stale key, she offered afresh, Bob offered afresh in a new lane 2, Carol replaced his key and card (offer_key_replaced 1), Bob accepted, they met in the new lane 2; messages delivered once; E8 0"
    ));
}

// ------------------------------------------------------------------ OF8

/// OF8: an answer to a repeated offer is no reason for another answer. Bob
/// and Carol, both `ask`; their offers expire, Carol says yes, and Bob right
/// after his fresh offer has gone out again: Carol's answer to that one finds
/// him with her offer already, and each took the other's for a repeat, with
/// no end. Once as it is, once with nothing getting through between the two
/// for half an hour (their offers go through Alice), when neither hears the
/// other on its lane.
#[test]
fn of8_no_answer_to_an_answer() {
    const APART_MS: u64 = 1_800_000;
    let answers =
        |net: &mut SimNet| ["bob", "carol"].map(|w| net.n(w).stat("offer_repeat_answered"));
    let mut line = Vec::new();
    for (seed, apart) in [(308, false), (309, true)] {
        let mut net = SimNet::unpaired(&["alice", "bob", "carol"], seed).expect("net");
        let g = group_with(
            &mut net,
            &[("bob", OfferPolicy::Ask), ("carol", OfferPolicy::Ask)],
        );
        let (bn, cn) = (net.npub("bob"), net.npub("carol"));
        let (bi, ci) = (net.idx("bob"), net.idx("carol"));
        assert!(
            run_until(&mut net, 600_000, |n| pending(n, "bob") == vec![cn]
                && pending(n, "carol") == vec![bn]),
            "both offers held"
        );
        net.run_for(OFFER_LIFETIME_S * 1000 + 600_000).expect("run");
        for (w, other) in [("bob", cn), ("carol", bn)] {
            assert!(net.n(w).db().offer_expired(&other).expect("row"), "{w}");
        }
        if apart {
            net.drop_filter = Some(Box::new(move |s: &Sent| {
                [(bi, Some(ci)), (ci, Some(bi))].contains(&(s.from, s.to))
            }));
        }
        let sent = net.n("bob").stat("offer_resent");
        net.call("carol", |n, now| n.accept_offer(&bn, now))
            .expect("accept");
        assert!(
            run_until(&mut net, 900_000, |n| n.n("bob").stat("offer_resent")
                > sent),
            "Bob's fresh offer goes out again"
        );
        net.call("bob", |n, now| n.accept_offer(&cn, now))
            .expect("accept");
        assert!(met(&mut net, "bob", "carol"), "each has the other");
        assert_eq!(answers(&mut net), [0, 0]);
        net.run_for(APART_MS).expect("run");
        let made = answers(&mut net);
        assert!(made.iter().all(|n| *n <= 1), "apart {apart}: {made:?}");
        if apart {
            assert_eq!(made[1], 1, "Carol answers Bob's repeat");
        }
        net.drop_filter = None;
        let seen = offers(&mut net, "alice", &g).len();
        net.run_for(86_400_000).expect("run");
        assert_eq!(answers(&mut net), made, "apart {apart}: a day later");
        assert_eq!(offers(&mut net, "alice", &g).len(), seen);
        talk(&mut net, &g, &["alice", "bob", "carol"], "OF8");
        // Bob's offer once more, right after a message of his: Carol hears
        // him on her lane, so he has her offer
        let again = offers(&mut net, "alice", &g)
            .into_iter()
            .rfind(|(n, _)| *n == bn)
            .expect("Bob's offer")
            .1;
        let known = net.n("carol").stat("offer_repeat_known");
        let content = again.to_content().expect("content");
        send_offer(&mut net, "bob", &g, content, 1);
        assert!(
            run_until(&mut net, 60_000, |n| {
                n.n("carol").stat("offer_repeat_known") > known
            }),
            "apart {apart}: known"
        );
        assert_eq!(answers(&mut net), made, "apart {apart}: no answer to it");
        quiet(&net, "OF8");
        line.push(format!("{} and {}", made[0], made[1]));
    }
    report(&format!(
        "OF8 both say yes after their offers expired, Bob right after his fresh offer went out again: answers to a repeated offer, Bob's and Carol's, in the 30 min after that: {}; with nothing getting through between the two in that time: {}; none in the day after, and none to an offer of one just heard; messages delivered once; E8 0",
        line[0], line[1]
    ));
}

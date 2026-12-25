//! Phase 4 WP4 patch C2: lane migration and card updates (spec §6.5
//! "Destination migration", §7.6, ADR-005 `inim.card.update.v1`), on the
//! simulated network, through the actions and events of ADR-025 only. Rows
//! CU1 … CU5 of docs/plans/p4-test-matrix.md: the node's side of AC-T-10's
//! migration path (the row closes on the stand: the router's F-4 by static
//! key is shown there).
//!
//! Alice's lane 1 moves to a new Destination with the same LeaseSet key;
//! her contacts' routers still let it in (the simulated F-4 is keyed by that
//! key), their nodes take only an `EVENT` from it until a `card.update` from
//! Alice, in their 1:1 group, binds it.
mod support;

use inim_i2cp::keys::x25519_public;
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_node::db::PeerLaneRow;
use inim_node::profile::INIM_APP_KIND;
use inim_node::sim::{SimNet, card_hash};
use inim_node::{
    CrashPoint, InviteOptions, LinkOptions, NodeError, NodeEvent, Npub, UNKNOWN_EVENTS_PER_MIN,
};
use inim_transport_api::{ActionKind, LocalId, Role};
use inim_wire::contact::{CardUpdate, ContactCard, D_TAG_CARD_UPDATE, DestRef};
use inim_wire::{EventBody, EventKind, FrameType};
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

/// A link of `owner` used by `requester`, accepted, rotated.
fn enroll_by_link(net: &mut SimNet, owner: &str, requester: &str) {
    let o = LinkOptions {
        lifetime_s: None,
        name: None,
    };
    let (id, uri) = net
        .call(owner, |n, now| n.create_link(&o, now))
        .expect("create_link");
    net.call(requester, |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use_invitation");
    let b = net.npub(requester);
    assert!(run_until(net, 120_000, |n| n
        .n(owner)
        .db()
        .claim(&id, &b)
        .expect("claim")
        .is_some_and(|c| c.state == "pending")));
    net.call(owner, |n, now| n.accept_request(&id, &b, now))
        .expect("accept_request");
    assert!(
        run_until(net, 300_000, |n| established(n, owner, requester, &id)
            && rotated(n, owner, requester)),
        "{owner} → {requester} not established and rotated"
    );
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

fn card_of(net: &mut SimNet, who: &str, other: &str) -> ContactCard {
    ContactCard::decode(&peer(net, who, other).expect("a peer").card).expect("card")
}

fn hash_of_card(c: &ContactCard) -> [u8; 32] {
    card_hash(c)
}

fn one_to_one(net: &mut SimNet, a: &str, b: &str) -> Vec<u8> {
    let bn = net.npub(b);
    net.n(a)
        .group_of_two_for_test(&bn)
        .expect("groups")
        .expect("a 1:1 group")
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

fn count(evs: &[NodeEvent], f: impl Fn(&NodeEvent) -> bool) -> usize {
    evs.iter().filter(|e| f(e)).count()
}

/// The card updates `who` holds in `group` (own and received).
fn card_updates(net: &mut SimNet, who: &str, group: &[u8]) -> Vec<(Npub, ContactCard)> {
    rows(net, who, group)
        .into_iter()
        .filter_map(|r| {
            let app = MarmotAppEvent::decode(&r.payload).ok()?;
            (app.kind == INIM_APP_KIND && app.first_tag_value("d") == Some(D_TAG_CARD_UPDATE))
                .then(|| {
                    CardUpdate::from_content(&app.content)
                        .ok()
                        .map(|u| (r.author, u.card))
                })
                .flatten()
        })
        .collect()
}

/// `who` sends `content` as a `card.update` payload in `group`.
fn send_update(net: &mut SimNet, who: &str, group: &[u8], content: String, k: u64) {
    let npub = net.npub(who);
    let ev = MarmotAppEvent::new(
        hex::encode(npub),
        net.now / 1000 + k,
        INIM_APP_KIND,
        vec![vec!["d".into(), D_TAG_CARD_UPDATE.into()]],
        content,
    );
    net.call(who, |n, now| n.send_app_event(group, &ev, now))
        .expect("send_app_event");
}

/// A card of `who`'s npub naming `dest` with `statics`, signed by `who`.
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
    let sk = *net.nodes[i].opts.nostr_secret.expose();
    c.sign(&sk, &[7; 32]).expect("sign");
    c
}

fn lane1(net: &SimNet, who: &str) -> (LocalId, inim_node::sim::SimSession) {
    let (id, s) = net.session_of(who, Role::Lane { n: 1 }).expect("lane 1");
    (id, s.clone())
}

/// Every lookup off a list and every F-4 drop so far.
fn quiet(net: &SimNet, what: &str) {
    assert!(net.refusals.is_empty(), "{what}: E8 {:?}", net.refusals);
    assert_eq!(net.status5, 0, "{what}: E2");
    assert_eq!(net.mismatches, 0, "{what}: E6");
}

// ------------------------------------------------------------------ CU1

/// CU1 (AC-T-10 migration path, node side): Alice moves lane 1 to a new
/// Destination with the same LeaseSet key; her contacts (one-time and link)
/// take the card update from the unknown Destination and follow her.
#[test]
fn cu1_lane_migration() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 401).expect("net");
    enroll(&mut net, "alice", "bob");
    enroll_by_link(&mut net, "alice", "carol");
    talk(&mut net, "alice", "bob", "CU1 before");
    let ai = net.idx("alice");
    let (bi, ci) = (net.idx("bob"), net.idx("carol"));
    let (old, s_old) = lane1(&net, "alice");
    let (bn, cn) = (net.npub("bob"), net.npub("carol"));
    let card_b = card_of(&mut net, "bob", "alice");
    let cred_b = *peer(&mut net, "bob", "alice").expect("row").credential;
    let a0 = net.actions.len();
    let t0 = net.now;
    let new = net
        .call("alice", |n, now| n.migrate_lane(1, now))
        .expect("migrate_lane");
    assert_ne!(new, old, "a new id");
    let (id, s_new) = lane1(&net, "alice");
    assert_eq!(id, new);
    assert_ne!(s_new.hash, s_old.hash, "a new Destination");
    assert_eq!(s_new.ls_public, s_old.ls_public, "the same LeaseSet key");
    assert!(
        !net.nodes[ai].sessions.contains_key(&old),
        "the old one closed"
    );
    let acts: Vec<_> = net.actions[a0..]
        .iter()
        .filter(|a| a.node == ai)
        .cloned()
        .collect();
    let kinds: Vec<(ActionKind, LocalId)> = acts.iter().map(|a| (a.kind, a.id)).collect();
    assert_eq!(kinds[0], (ActionKind::A2, old), "{kinds:?}");
    assert_eq!(kinds[1], (ActionKind::A1, new), "{kinds:?}");
    assert_eq!(acts[1].role, Some(Role::Lane { n: 1 }));
    assert!(kinds.contains(&(ActionKind::A3, new)) && kinds.contains(&(ActionKind::A4, new)));
    assert_eq!(
        acts.iter()
            .filter(|a| a.kind == ActionKind::A5 && a.id == new)
            .count(),
        2,
        "A5 for Bob's and Carol's lanes"
    );
    let ev = net.events("alice");
    assert_eq!(
        count(
            &ev,
            |e| matches!(e, NodeEvent::LaneMigrated { n: 1, old: o, new: w } if *o == old && *w == new)
        ),
        1
    );
    assert!(
        run_until(&mut net, 300_000, |n| {
            peer(n, "bob", "alice").is_some_and(|p| {
                hash_of_card(&ContactCard::decode(&p.card).expect("c")) == s_new.hash
            }) && peer(n, "carol", "alice").is_some_and(|p| {
                hash_of_card(&ContactCard::decode(&p.card).expect("c")) == s_new.hash
            })
        }),
        "contacts follow"
    );
    let took = net.now - t0;
    // the lists the new Destination publishes are the old ones
    assert!(run_until(&mut net, 60_000, |n| lane1(n, "alice")
        .1
        .published_version
        > 0));
    let mut a = lane1(&net, "alice").1.published;
    let mut b = s_old.published.clone();
    a.sort();
    b.sort();
    assert_eq!(a, b, "the same client keys");
    let mut a = lane1(&net, "alice").1.allowlist;
    let mut b = s_old.allowlist.clone();
    a.sort();
    b.sort();
    assert_eq!(a, b, "the same allowlist");
    // Alice's card update in each 1:1 group: the new Destination
    for who in ["bob", "carol"] {
        let g = one_to_one(&mut net, "alice", who);
        let ups = card_updates(&mut net, who, &g);
        assert_eq!(ups.len(), 1, "one card update to {who}");
        assert_eq!(hash_of_card(&ups[0].1), s_new.hash);
        assert_eq!(ups[0].0, net.npub("alice"));
    }
    // Bob: A6 for the old remote, A5 for the new one with the same key, no A4
    let bacts: Vec<_> = net.actions[a0..]
        .iter()
        .filter(|a| a.node == bi)
        .cloned()
        .collect();
    assert!(
        bacts
            .iter()
            .any(|a| a.kind == ActionKind::A6 && a.remote == Some(hash_of_card(&card_b)))
    );
    assert!(bacts.iter().any(|a| a.kind == ActionKind::A5
        && a.remote == Some(s_new.hash)
        && a.cred == Some(x25519_public(&cred_b))));
    assert!(
        !bacts.iter().any(|a| a.kind == ActionKind::A4),
        "statics unchanged: no A4"
    );
    let mut unknown = Vec::new();
    for (i, who) in [(bi, "bob"), (ci, "carol")] {
        let st = net.n(who).stat("unknown_event");
        assert!(
            st >= 1,
            "{who} took the update from the unknown Destination"
        );
        unknown.push(st);
        assert_eq!(net.n(who).stat("card_updated"), 1);
        let ev = net.events(who);
        assert_eq!(
            count(&ev, |e| matches!(e, NodeEvent::CardUpdated { .. })),
            1
        );
        for s in net.nodes[i].sessions.values() {
            assert!(
                !s.keyring.contains_key(&s_old.hash),
                "{who}: the old remote in no key ring"
            );
        }
    }
    let _ = (bn, cn);
    talk(&mut net, "alice", "bob", "CU1 after");
    talk(&mut net, "alice", "carol", "CU1 after");
    // restarts keep it
    for i in [ai, bi, ci] {
        net.restart(i).expect("restart");
    }
    talk(&mut net, "alice", "bob", "CU1 restarted");
    talk(&mut net, "carol", "alice", "CU1 restarted");
    assert_eq!(lane1(&net, "alice").0, new);
    quiet(&net, "CU1");
    report(&format!(
        "CU1 lane 1 of Alice migrated (one-time and link contacts): A2 old, A1 new id, same LeaseSet key, same client keys and allowlist, A5 for both contacts; one card update in each 1:1 group; each contact took it from the unknown Destination ({} and {} unknown EVENTs), A6 old remote, A5 new remote with the same credential, no A4; contacts followed in {took} ms; messages both ways before, after and after restarts; E8 0, E2 0, E6 0",
        unknown[0], unknown[1]
    ));
}

// ------------------------------------------------------------------ CU2

/// CU2 (spec §6.5, §7.6): from a Destination no contact is bound to, a lane
/// takes only an unfragmented group `EVENT` whose frame id is its message's,
/// acknowledges none of them, and takes at most `UNKNOWN_EVENTS_PER_MIN` a
/// minute; everything else from it is dropped and counted.
#[test]
fn cu2_unknown_destination_intake() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 402).expect("net");
    enroll(&mut net, "alice", "bob");
    let since = net.log.len();
    talk(&mut net, "alice", "bob", "CU2");
    let fs = frames(&net, "alice", "bob", since);
    let ev = fs
        .iter()
        .find(|(_, f)| {
            f.t == FrameType::Event
                && f.frag.is_none()
                && EventBody::decode(&f.body)
                    .is_ok_and(|b| matches!(b.kind, EventKind::Group { .. }))
        })
        .map(|(_, f)| f.clone())
        .expect("a group EVENT from Alice");
    let ack = fs
        .iter()
        .find(|(_, f)| f.t == FrameType::Ack)
        .map(|(s, _)| s.bytes.clone())
        .expect("an ACK from Alice");
    let (bl, _) = lane1(&net, "bob");
    let stranger = [9u8; 32];
    let st = |net: &mut SimNet, k: &str| net.n("bob").stat(k);
    let base_drop = st(&mut net, "dropped_not_peer");
    // not an EVENT, or not one frame: dropped
    let mut frag = ev.clone();
    frag.frag = Some((0, 2));
    let frag = frag.encode().expect("encode");
    for bytes in [ack, b"not a frame".to_vec(), frag] {
        net.call("bob", |n, now| n.on_datagram(bl, stranger, &bytes, now))
            .expect("datagram");
    }
    assert_eq!(st(&mut net, "dropped_not_peer") - base_drop, 3);
    // an EVENT whose frame id is not its message's
    let mut bad = ev.clone();
    bad.id[0] ^= 1;
    let bad = bad.encode().expect("encode");
    net.call("bob", |n, now| n.on_datagram(bl, stranger, &bad, now))
        .expect("datagram");
    assert_eq!(st(&mut net, "id_mismatch"), 1);
    // the EVENT: taken (Bob holds it already), never acknowledged
    let good = ev.encode().expect("encode");
    let before = net.log.len();
    let (u0, h0) = (
        st(&mut net, "unknown_event"),
        st(&mut net, "unknown_event_held"),
    );
    for _ in 0..UNKNOWN_EVENTS_PER_MIN {
        net.call("bob", |n, now| n.on_datagram(bl, stranger, &good, now))
            .expect("datagram");
    }
    assert_eq!(
        st(&mut net, "unknown_event") - u0,
        u64::from(UNKNOWN_EVENTS_PER_MIN)
    );
    assert_eq!(
        st(&mut net, "unknown_event_held") - h0,
        u64::from(UNKNOWN_EVENTS_PER_MIN)
    );
    net.call("bob", |n, now| n.on_datagram(bl, stranger, &good, now))
        .expect("datagram");
    assert_eq!(
        st(&mut net, "unknown_rate_limited"),
        1,
        "the minute's limit"
    );
    net.run_for(1_000).expect("run");
    let answered = frames(&net, "bob", "alice", before)
        .iter()
        .filter(|(_, f)| f.t == FrameType::Ack)
        .count();
    assert_eq!(answered, 0, "nothing acknowledged");
    // the next minute it takes them again
    net.run_for(60_000).expect("run");
    net.call("bob", |n, now| n.on_datagram(bl, stranger, &good, now))
        .expect("datagram");
    assert_eq!(
        st(&mut net, "unknown_event") - u0,
        u64::from(UNKNOWN_EVENTS_PER_MIN) + 1
    );
    assert_eq!(st(&mut net, "unknown_rate_limited"), 1);
    assert_eq!(st(&mut net, "card_updated"), 0);
    // at a lane with no contact in it (Carol's): dropped before parsing
    let ci = net.idx("carol");
    net.inject(stranger, ci, &good).expect("inject");
    assert_eq!(net.n("carol").stat("dropped_not_peer"), 1);
    assert_eq!(net.n("carol").stat("unknown_event"), 0);
    assert_eq!(net.n("carol").stat("wire_cbor"), 0, "not parsed");
    talk(&mut net, "alice", "bob", "CU2 after");
    quiet(&net, "CU2");
    report(&format!(
        "CU2 from an unknown Destination: an ACK, a non-frame and a fragment dropped (dropped_not_peer +3), an EVENT with a wrong frame id dropped (id_mismatch 1), {UNKNOWN_EVENTS_PER_MIN} EVENTs taken and none acknowledged, the next one that minute dropped (unknown_rate_limited 1), taken again the next minute; at a lane with no contact in it the same EVENT dropped before parsing (Phase 3 row B3's rule); messages still flow; E8 0"
    ));
}

// ------------------------------------------------------------------ CU3

/// CU3 (ADR-005 `inim.card.update.v1`): a card update takes effect only from
/// a contact, in our 1:1 group, signed for its own npub, newer than the card
/// held, and naming a Destination that is neither mine nor another
/// contact's.
#[test]
fn cu3_card_update_rules() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol", "dave"], 403).expect("net");
    for w in ["bob", "carol"] {
        net.call(w, |n, now| {
            n.set_offer_policy(inim_node::db::OfferPolicy::Never, now)
        })
        .expect("policy");
    }
    enroll(&mut net, "alice", "bob");
    enroll(&mut net, "alice", "carol");
    enroll(&mut net, "bob", "dave");
    let m = [net.npub("bob"), net.npub("carol")];
    let _ = net.events("alice");
    let op = net
        .call("alice", |n, now| n.create_group("cu3", &m, &[], now))
        .expect("create_group");
    let mut g3 = None;
    assert!(run_until(&mut net, 300_000, |n| {
        if g3.is_none() {
            g3 = n.events("alice").into_iter().find_map(|e| match e {
                NodeEvent::GroupCreated { op: o, group } if o == op => Some(group),
                _ => None,
            });
        }
        g3.as_ref().is_some_and(|g| {
            let g = g.clone();
            n.n("bob").group_status(&g).is_ok() && n.n("carol").group_status(&g).is_ok()
        })
    }));
    let g3 = g3.expect("group");
    let g11 = one_to_one(&mut net, "alice", "bob");
    let held = card_of(&mut net, "bob", "alice");
    let t = net.now / 1000;
    let content = |c: ContactCard| CardUpdate { card: c }.to_content().expect("content");
    let bobs = card_of(&mut net, "alice", "bob");
    let daves = card_of(&mut net, "bob", "dave");
    let sk = *net.nodes[net.idx("alice")].opts.nostr_secret.expose();
    let mut late = signed_card(&net, "alice", &held, t + 7);
    late.created_at = t + inim_wire::contact::FUTURE_SKEW_S + 600;
    late.sign(&sk, &[8; 32]).expect("sign");
    // (sender, group, payload, the counter it must move)
    let cases: Vec<(&str, Vec<u8>, String, &str)> = vec![
        (
            "alice",
            g11.clone(),
            "not a payload".into(),
            "card_update_invalid",
        ),
        (
            "alice",
            g11.clone(),
            content(signed_card(&net, "carol", &held, t + 1)),
            "card_update_wrong_npub",
        ),
        (
            "alice",
            g11.clone(),
            content(held.clone()),
            "card_update_not_newer",
        ),
        (
            "alice",
            g3.clone(),
            content(signed_card(&net, "alice", &held, t + 2)),
            "card_update_not_one_to_one",
        ),
        (
            "alice",
            g11.clone(),
            content(signed_card(&net, "alice", &bobs, t + 4)),
            "card_update_own_dest",
        ),
        (
            "alice",
            g11.clone(),
            content(signed_card(&net, "alice", &daves, t + 5)),
            "card_update_dest_in_use",
        ),
        (
            "alice",
            g11.clone(),
            content(signed_card(&net, "alice", &held, t + 6)),
            "card_update_unchanged",
        ),
        ("alice", g11.clone(), content(late), "card_update_invalid"),
    ];
    for (k, (who, group, body, stat)) in cases.into_iter().enumerate() {
        let b0 = net.n("bob").stat(stat);
        send_update(&mut net, who, &group, body, k as u64 + 1);
        assert!(
            run_until(&mut net, 300_000, |n| n.n("bob").stat(stat) > b0),
            "{stat} not counted"
        );
    }
    // nothing changed
    assert_eq!(net.n("bob").stat("card_updated"), 0);
    assert_eq!(card_of(&mut net, "bob", "alice"), held);
    assert_eq!(
        count(&net.events("bob"), |e| matches!(
            e,
            NodeEvent::CardUpdated { .. }
        )),
        0
    );
    talk(&mut net, "alice", "bob", "CU3");
    talk(&mut net, "bob", "dave", "CU3");
    quiet(&net, "CU3");
    // not a contact: a Phase 3 pair in their group of two (as RT5)
    let mut p3 = SimNet::new(&["erin", "frank"], 413).expect("net");
    let g = found(&mut p3, "erin", &["frank"], &[]);
    let like = held.clone();
    let body = content(signed_card(&p3, "erin", &like, p3.now / 1000));
    send_update(&mut p3, "erin", &g, body, 1);
    assert!(p3.settle(600_000).expect("settle"));
    assert_eq!(p3.n("frank").stat("card_update_not_contact"), 1);
    assert_eq!(p3.n("frank").stat("card_updated"), 0);
    report(
        "CU3 card updates refused, each counted, the held card unchanged: not a payload, another npub's card, not newer, outside the 1:1 group, naming my own Destination, naming another contact's, unchanged, too far in the future; from a Phase 3 peer that is not a contact, in their group of two (card_update_not_contact); messages still flow; E8 0",
    );
}

// ------------------------------------------------------------------ CU4

/// CU4: a migration interrupted. Alice crashes with the new lane stored
/// (`LaneAfterMigrated`: nothing emitted, no card sent) while Bob is down;
/// after her start the new lane comes up and the card goes out, Bob takes it
/// when he is back, and his binding survives his restart.
#[test]
fn cu4_migration_interrupted() {
    let mut net = SimNet::unpaired(&["alice", "bob"], 404).expect("net");
    enroll(&mut net, "alice", "bob");
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let (old, s_old) = lane1(&net, "alice");
    net.crash(bi);
    net.n("alice").arm_crash(CrashPoint::LaneAfterMigrated);
    let r = net.call("alice", |n, now| n.migrate_lane(1, now));
    assert!(
        matches!(r, Err(NodeError::Crashed(CrashPoint::LaneAfterMigrated))),
        "{r:?}"
    );
    assert!(!net.is_up(ai));
    net.run_for(2_000).expect("run");
    let a0 = net.actions.len();
    net.start(ai).expect("start");
    let (new, s_new) = lane1(&net, "alice");
    assert_ne!(new, old, "the new id after the start");
    assert_ne!(s_new.hash, s_old.hash);
    assert_eq!(s_new.ls_public, s_old.ls_public);
    assert!(
        !net.actions[a0..]
            .iter()
            .any(|a| a.node == ai && a.id == old),
        "the old id never used again"
    );
    assert_eq!(
        net.n("alice").stat("card_update_sent"),
        1,
        "the owed card after the start"
    );
    net.run_for(120_000).expect("run");
    net.start(bi).expect("start");
    assert!(
        run_until(&mut net, 600_000, |n| peer(n, "bob", "alice").is_some_and(
            |p| hash_of_card(&ContactCard::decode(&p.card).expect("c")) == s_new.hash
        )),
        "Bob follows"
    );
    talk(&mut net, "alice", "bob", "CU4");
    net.restart(bi).expect("restart");
    talk(&mut net, "bob", "alice", "CU4 restarted");
    assert_eq!(
        net.n("bob").stat("unknown_event"),
        0,
        "bound after the restart"
    );
    quiet(&net, "CU4");
    report(
        "CU4 migration interrupted: Alice crashed at LaneAfterMigrated with Bob down; after her start the new id came up (the old one never used again, the same LeaseSet key), the owed card went out once; Bob took it when back; messages both ways, and after Bob's restart (bound, no unknown EVENTs); E8 0",
    );
}

// ------------------------------------------------------------------ CU5

/// CU5: a lane with an enrollment in flight is not migrated (`lane_busy`);
/// once it settles it is, and a second migration right after the first
/// still ends at the newest Destination.
#[test]
fn cu5_busy_lane_and_two_migrations() {
    let mut net = SimNet::unpaired(&["alice", "bob"], 405).expect("net");
    let (id, uri) = net
        .call("alice", |n, now| n.create_invitation(&opts(), now))
        .expect("create_invitation");
    net.call("bob", |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use_invitation");
    let a0 = net.actions.len();
    let bi = net.idx("bob");
    let r = net.call("bob", |n, now| n.migrate_lane(1, now));
    assert!(matches!(r, Err(NodeError::Refused("lane_busy"))), "{r:?}");
    assert_eq!(net.n("bob").stat("migrate_lane_busy"), 1);
    assert!(!net.actions[a0..].iter().any(|a| a.node == bi), "no action");
    let r = net.call("bob", |n, now| n.migrate_lane(5, now));
    assert!(
        matches!(r, Err(NodeError::Refused("no_such_lane"))),
        "{r:?}"
    );
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    ) && rotated(
        n, "alice", "bob"
    )));
    let first = net
        .call("bob", |n, now| n.migrate_lane(1, now))
        .expect("first migration");
    let second = net
        .call("bob", |n, now| n.migrate_lane(1, now))
        .expect("second migration");
    assert_ne!(first, second);
    let (_, s) = lane1(&net, "bob");
    assert!(
        run_until(&mut net, 600_000, |n| peer(n, "alice", "bob").is_some_and(
            |p| hash_of_card(&ContactCard::decode(&p.card).expect("c")) == s.hash
        )),
        "Alice follows to the newest"
    );
    let g = one_to_one(&mut net, "alice", "bob");
    assert_eq!(card_updates(&mut net, "alice", &g).len(), 2);
    talk(&mut net, "alice", "bob", "CU5");
    quiet(&net, "CU5");
    report(&format!(
        "CU5 migration refused while Bob's enrollment was in flight (lane_busy, no action) and for a lane that does not exist; after it settled two migrations in a row: Alice took both card updates and follows the newest Destination ({} card updates applied); messages both ways; E8 0",
        net.n("alice").stat("card_updated")
    ));
}

/// CU6 (Phase 5 patch 3): Alice wrote `n` texts to Bob, who is away, before
/// she moved the lane. Her card goes ahead of them: he takes nothing else
/// from an address he does not know, and what he sends goes to the old one.
/// The first time she asks after his return (once a minute in the hour since
/// he went) it is with the card, and then the texts of both are there, each
/// once.
#[test]
fn cu6_a_new_address_behind_a_queue() {
    let mut line = Vec::new();
    for (k, n) in [10usize, 100].into_iter().enumerate() {
        let mut net = SimNet::unpaired(&["alice", "bob"], 460 + k as u64).expect("net");
        enroll(&mut net, "alice", "bob");
        let g = one_to_one(&mut net, "alice", "bob");
        let bi = net.idx("bob");
        net.crash(bi);
        for i in 0..n {
            say_now(&mut net, "alice", &g, &format!("a{i}"));
        }
        net.run_for(120_000).expect("run");
        net.call("alice", |n, now| n.migrate_lane(1, now))
            .expect("migrate_lane");
        net.run_for(600_000).expect("run");
        net.start(bi).expect("start");
        let at = net.now;
        for i in 0..10 {
            say_now(&mut net, "bob", &g, &format!("b{i}"));
        }
        let once = |net: &mut SimNet, who: &str, tag: &str, n: usize| {
            let have = texts(net, who, &g);
            (0..n).all(|i| {
                have.iter()
                    .filter(|(_, t)| *t == format!("{tag}{i}"))
                    .count()
                    == 1
            })
        };
        assert!(
            run_until(&mut net, 24 * 3_600_000, |net| once(net, "bob", "a", n)
                && once(net, "alice", "b", 10)),
            "{n} texts: not all there"
        );
        let took = (net.now - at) / 1_000;
        println!("CU6 {n} texts: {took} s");
        assert!(took <= 90, "{n} texts: {took} s after his return");
        let (_, s) = lane1(&net, "alice");
        assert_eq!(hash_of_card(&card_of(&mut net, "bob", "alice")), s.hash);
        line.push(format!("{n} texts: {took} s"));
        quiet(&net, "CU6");
    }
    report(&format!(
        "CU6 the lane moved while texts waited for a contact that was away; from its return until all is there: {}",
        line.join("; ")
    ));
}

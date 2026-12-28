//! Phase 4 WP4 patch B2: public contact links, their queue and limits, the
//! blocklist and the revocation of a contact's access (spec §7.9 B) on the
//! simulated network, through the actions and events of ADR-025 only. Rows
//! LK1 … LK6 of docs/plans/p4-test-matrix.md: groundwork of AC-P4-D08 and
//! AC-T-30 (they close on the stand, owner decision D10) and of the
//! revocation rows; no register row closes here.
mod support;

use std::collections::BTreeSet;

use inim_i2cp::keys::x25519_public;
use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_node::sim::{SimNet, SimSession, key_of};
use inim_node::{
    CrashPoint, LINK_RATE_PER_HOUR, LINK_REQUEST_S, LinkOptions, MAX_LINK_LIFETIME_S,
    MAX_LINK_QUEUE, MAX_LINKS, NodeError, NodeEvent, Npub, RevocationState,
};
use inim_transport_api::{
    Action, ActionKind, DestKeys, ENC_TYPE_X25519, EncKey, Event, LocalId, Refusal, RemoteRef,
    Role, SecretEncKey,
};
use inim_wire::contact::{ContactCard, DestRef, EnrollReq, Invitation, StaticKey};
use inim_wire::{Frame, FrameType};
use k256::schnorr::SigningKey;
use support::*;
use zeroize::Zeroizing;

// ------------------------------------------------------------- helpers

fn new_link(net: &mut SimNet, who: &str, lifetime_s: Option<u64>) -> ([u8; 16], String) {
    let o = LinkOptions {
        lifetime_s,
        name: None,
    };
    net.call(who, |n, now| n.create_link(&o, now))
        .expect("create_link")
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

fn claim_state(net: &mut SimNet, owner: &str, id: &[u8; 16], requester: &str) -> Option<String> {
    let b = net.npub(requester);
    if !net.is_up(net.idx(owner)) {
        return None;
    }
    net.n(owner)
        .db()
        .claim(id, &b)
        .expect("claim")
        .map(|c| c.state)
}

fn established(net: &mut SimNet, owner: &str, requester: &str, id: &[u8; 16]) -> bool {
    in_state(net, requester, id, owner).as_deref() == Some("established")
        && claim_state(net, owner, id, requester).as_deref() == Some("established")
}

fn accept(net: &mut SimNet, owner: &str, id: &[u8; 16], requester: &str) {
    let b = net.npub(requester);
    net.call(owner, |n, now| n.accept_request(id, &b, now))
        .expect("accept_request");
}

/// `requester` asks through `uri` and `owner` accepts once it is queued.
fn enroll_by_link(net: &mut SimNet, owner: &str, requester: &str, id: &[u8; 16], uri: &str) {
    use_uri(net, requester, uri);
    assert!(
        run_until(net, 120_000, |n| claim_state(n, owner, id, requester)
            .as_deref()
            == Some("pending")),
        "{requester}: not queued"
    );
    accept(net, owner, id, requester);
    assert!(
        run_until(net, 300_000, |n| established(n, owner, requester, id)),
        "{owner} → {requester} not established"
    );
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

fn lane(net: &SimNet, who: &str, n: u8) -> (LocalId, SimSession) {
    let (id, s) = net
        .session_of(who, Role::Lane { n })
        .unwrap_or_else(|| panic!("{who} has no lane {n}"));
    (id, s.clone())
}

fn link_session(net: &SimNet, who: &str, link_id: &[u8; 16]) -> Option<(LocalId, SimSession)> {
    net.session_of(who, Role::Link { link_id: *link_id })
        .map(|(id, s)| (id, s.clone()))
}

/// The local id of a link Destination whose keys the node keeps.
fn link_local(net: &mut SimNet, who: &str, link_id: &[u8; 16]) -> Option<LocalId> {
    net.n(who)
        .local_destinations()
        .into_iter()
        .find(|(_, r, _)| *r == Role::Link { link_id: *link_id })
        .map(|(id, _, _)| id)
}

fn waiting(net: &mut SimNet, who: &str, link_id: &[u8; 16]) -> usize {
    net.n(who)
        .links()
        .expect("links")
        .into_iter()
        .find(|l| l.id == *link_id)
        .map_or(0, |l| l.waiting)
}

fn link_state(net: &mut SimNet, who: &str, link_id: &[u8; 16]) -> String {
    net.n(who)
        .links()
        .expect("links")
        .into_iter()
        .find(|l| l.id == *link_id)
        .map(|l| l.state)
        .unwrap_or_default()
}

/// The frames of type `t` sent by `from` since log index `since`.
fn sent_frames(net: &SimNet, from: &str, t: FrameType, since: usize) -> Vec<Frame> {
    let f = net.idx(from);
    net.log[since..]
        .iter()
        .filter(|s| s.from == f)
        .filter_map(|s| Frame::decode(&s.bytes).ok())
        .filter(|fr| fr.t == t)
        .collect()
}

/// The state actions (A1 … A6) `who` handed out for `id` since `since`.
fn state_actions(net: &SimNet, who: &str, id: LocalId, since: usize) -> Vec<ActionKind> {
    let i = net.idx(who);
    net.actions[since..]
        .iter()
        .filter(|a| a.node == i && a.id == id && a.kind != ActionKind::A7)
        .map(|a| a.kind)
        .collect()
}

fn windows(hay: &[u8], needle: &[u8]) -> bool {
    needle
        .chunks(8)
        .filter(|c| c.len() == 8)
        .any(|c| hay.windows(8).any(|w| w == c))
}

fn inv_remote(inv: &Invitation) -> RemoteRef {
    RemoteRef {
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
    }
}

/// The frame of `who`'s stored request for the invitation `id`.
fn stored_request(net: &mut SimNet, who: &str, id: &[u8; 16], owner: &str) -> Vec<u8> {
    let o = net.npub(owner);
    let r = net
        .n(who)
        .db()
        .invite_in(id, &o)
        .expect("row")
        .expect("request");
    Frame::new(FrameType::EnrollReq, r.req_frame, r.request.clone())
        .encode()
        .expect("frame")
}

// A requester made up by the test: an npub with its secret and a lane
// Destination no router knows. Its requests pass every check on arrival
// at a link (the KeyPackage is validated only on acceptance).
struct Forged {
    secret: [u8; 32],
    npub: Npub,
    keys: DestKeys,
}

impl Forged {
    fn new(n: u32) -> Forged {
        let k = |p: &str| *key_of(&format!("forged/{p}/{n}")).expose();
        let secret = k("nostr");
        let npub: Npub = SigningKey::from_slice(&secret)
            .expect("key")
            .verifying_key()
            .to_bytes()
            .into();
        Forged {
            secret,
            npub,
            keys: DestKeys {
                seed: Zeroizing::new(k("seed")),
                crypto: Zeroizing::new(k("crypto")),
                padding: k("pad"),
                ls_keys: vec![SecretEncKey {
                    enc_type: ENC_TYPE_X25519,
                    key: Zeroizing::new(k("ls")),
                }],
            },
        }
    }

    fn hash(&self) -> [u8; 32] {
        RemoteRef::of(&self.keys).hash()
    }

    /// A signed request for `inv` created at `created_at`.
    fn request(&self, inv: &Invitation, created_at: u64, tweak: u8) -> EnrollReq {
        let r = RemoteRef::of(&self.keys);
        let mut card = ContactCard {
            npub: self.npub,
            dest: DestRef {
                signing: r.signing,
                crypto: r.crypto,
                padding: r.padding,
            },
            statics: r
                .statics
                .iter()
                .map(|s| StaticKey {
                    enc_type: s.enc_type,
                    key: s.key,
                })
                .collect(),
            features: Vec::new(),
            created_at,
            sig: [0; 64],
        };
        card.sign(&self.secret, &[1; 32]).expect("card");
        let mut req = EnrollReq {
            id: inv.id,
            inviter: inv.npub,
            dest_hash: inv_remote(inv).hash(),
            card,
            kba_pub: x25519_public(&[tweak.wrapping_add(9); 32]),
            kab_priv: [tweak.wrapping_add(11); 32],
            key_package: vec![tweak; 200],
            nonce: [tweak; 16],
            created_at,
            name: None,
            note: None,
            sig: [0; 64],
        };
        req.sign(&self.secret, &[2; 32]).expect("request");
        req
    }
}

fn frame_of(req: &EnrollReq, id: u8) -> Vec<u8> {
    Frame::new(
        FrameType::EnrollReq,
        [id; 16],
        req.encode().expect("encode"),
    )
    .encode()
    .expect("frame")
}

// ------------------------------------------------------------------ LK1

/// LK1 (AC-P4-D08, AC-T-30 groundwork): a public link from creation to two
/// established contacts; the link stays.
#[test]
fn lk1_public_link() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 201).expect("net");
    let (alice, bob, carol) = (net.npub("alice"), net.npub("bob"), net.npub("carol"));
    let o = LinkOptions {
        lifetime_s: None,
        name: Some("Alice\u{200F}".into()),
    };
    let since_a = net.actions.len();
    let (id, uri) = net
        .call("alice", |n, now| n.create_link(&o, now))
        .expect("link");
    assert!(uri.starts_with("inim://i/") && uri.len() <= 1_366, "{uri}");
    let inv = Invitation::from_uri(&uri).expect("uri");
    assert_eq!(inv.name.as_deref(), Some("Alice"), "cleaned before signing");
    assert_eq!(inv.expires_at, None);
    let (lid, ls) = link_session(&net, "alice", &id).expect("link Destination opened");
    assert_eq!(
        state_actions(&net, "alice", lid, since_a)[0],
        ActionKind::A1
    );
    assert_eq!(
        inv_remote(&inv).hash(),
        ls.hash,
        "names the link Destination"
    );
    assert_eq!(
        ls.published,
        vec![x25519_public(&inv.key)],
        "lk on its list"
    );
    let (_, al) = lane(&net, "alice", 1);
    let inv_bytes = inv.encode().expect("encode");
    for part in [&al.hash[..], &al.signing, &al.ls_public] {
        assert!(!windows(&inv_bytes, part), "lane bytes in the link");
    }
    let now = net.now;
    let view = net.n("bob").preview_invitation(&uri, now).expect("preview");
    assert!(view.link && !view.auto_accept && view.npub == alice && view.expires_at.is_none());
    // Two users ask: both acknowledged, both queued, nothing more for now.
    let since = net.log.len();
    let t_req = net.now / 1000;
    use_uri(&mut net, "bob", &uri);
    use_uri(&mut net, "carol", &uri);
    assert!(run_until(&mut net, 120_000, |n| {
        in_state(n, "bob", &id, "alice").as_deref() == Some("acknowledged")
            && in_state(n, "carol", &id, "alice").as_deref() == Some("acknowledged")
    }));
    assert_eq!(waiting(&mut net, "alice", &id), 2);
    let listed = net.n("alice").enrollment_requests().expect("requests");
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|r| r.link && r.id == id));
    let ev = net.events("alice");
    assert!(ev.iter().any(|e| matches!(
        e,
        NodeEvent::LinkRequests { link_id, waiting: 2 } if *link_id == id
    )));
    assert!(
        !ev.iter()
            .any(|e| matches!(e, NodeEvent::EnrollRequest { .. })),
        "no notification per request"
    );
    let bob_row = net
        .n("bob")
        .db()
        .invite_in(&id, &alice)
        .expect("row")
        .expect("bob's request");
    assert!(
        bob_row.until >= t_req + LINK_REQUEST_S && bob_row.until <= t_req + LINK_REQUEST_S + 1,
        "the bootstrap key lives 14 days"
    );
    let (_, bl) = lane(&net, "bob", 1);
    assert_eq!(bl.published, vec![bob_row.kab_pub], "kAB on Bob's lane");
    net.run_for(120_000).expect("run");
    assert!(
        sent_frames(&net, "alice", FrameType::EnrollResp, since).is_empty(),
        "no answer before the decision"
    );
    // No address of Alice's lanes before acceptance.
    let ai = net.idx("alice");
    assert!(
        !net.log[since..]
            .iter()
            .any(|s| s.from == ai && s.local_from != lid),
        "nothing from Alice's lanes"
    );
    let (_, bl) = lane(&net, "bob", 1);
    assert_eq!(
        bl.keyring.keys().copied().collect::<Vec<_>>(),
        vec![ls.hash],
        "Bob knows only the link Destination"
    );
    assert!(contacts(&mut net, "alice").is_empty());
    // Accepting one by one; the link stays and serves both.
    accept(&mut net, "alice", &id, "bob");
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    )));
    assert_eq!(waiting(&mut net, "alice", &id), 1);
    assert_eq!(
        claim_state(&mut net, "alice", &id, "carol").as_deref(),
        Some("pending")
    );
    accept(&mut net, "alice", &id, "carol");
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "carol", &id
    )));
    assert_eq!(contacts(&mut net, "alice"), [bob, carol].into());
    assert_eq!(contacts(&mut net, "bob"), [alice].into());
    // The responses left the link Destination, as Datagram2.
    let resps: Vec<_> = net.log[since..]
        .iter()
        .filter(|s| s.from == ai && s.local_from == lid)
        .collect();
    assert!(!resps.is_empty());
    assert!(resps.iter().all(|s| s.kind == inim_node::DatagramKind::D2));
    assert_eq!(link_state(&mut net, "alice", &id), "active");
    let (_, ls) = link_session(&net, "alice", &id).expect("still open");
    assert_eq!(ls.published, vec![x25519_public(&inv.key)]);
    talk(&mut net, "alice", "bob", "LK1");
    talk(&mut net, "alice", "carol", "LK1");
    let sa = net
        .n("alice")
        .enrollment_sas(&bob)
        .expect("sas")
        .expect("a");
    let sb = net
        .n("bob")
        .enrollment_sas(&alice)
        .expect("sas")
        .expect("b");
    assert_eq!(sa, sb);
    // 120 s later each requester's allowlist and key ring hold only
    // Alice's lane; the link Destination's key ring is empty.
    net.run_for(120_000).expect("run");
    let (_, al) = lane(&net, "alice", 1);
    for who in ["bob", "carol"] {
        let (_, l) = lane(&net, who, 1);
        assert_eq!(l.allowlist, vec![al.ls_public], "{who}");
        assert_eq!(
            l.keyring.keys().copied().collect::<Vec<_>>(),
            vec![al.hash],
            "{who}"
        );
    }
    let (_, ls) = link_session(&net, "alice", &id).expect("open");
    assert!(ls.keyring.is_empty(), "the requesters' credentials cleared");
    // A contact's request at another link of the owner (its own node
    // refuses to send one; here re-signed by its key) is dropped: one not
    // later than the contact. (A later one asks to be added again, patch
    // D10, row BX14.)
    let (id2, uri2) = new_link(&mut net, "alice", None);
    let r = net.call("bob", |n, now| n.use_invitation(&uri2, None, None, now));
    assert!(
        matches!(r, Err(NodeError::Refused("already_contact"))),
        "{r:?}"
    );
    let inv2 = Invitation::from_uri(&uri2).expect("uri");
    let (lid2, _) = link_session(&net, "alice", &id2).expect("link 2");
    let mut again = EnrollReq::decode(&bob_row.request).expect("request");
    again.id = id2;
    again.dest_hash = inv_remote(&inv2).hash();
    again
        .sign(key_of("nostr/bob").expose(), &[4; 32])
        .expect("sign");
    let c0 = net.n("alice").stat("enroll_already_contact");
    let bh = lane(&net, "bob", 1).1.hash;
    net.inject_at(ai, lid2, bh, &frame_of(&again, 12))
        .expect("inject");
    assert_eq!(net.n("alice").stat("enroll_already_contact"), c0 + 1);
    assert_eq!(waiting(&mut net, "alice", &id2), 0);
    contract_clean(&net, "LK1");
    report(
        "LK1 public link: created (lk on its list, no lane bytes, name cleaned), multi-use: two requests acknowledged and queued without notification per request, no answer and no lane address before the decision, the requesters' bootstrap keys for 14 days; both accepted and established, messages both ways, SAS equal; the link active, its list unchanged; a contact's request at another link dropped",
    );
}

// ------------------------------------------------------------------ LK2

/// LK2 (AC-P4-D08 groundwork): the queue's limits with requests the test
/// makes up: 20 per hour, 100 pending (the oldest expires), one per npub
/// (a newer one replaces it), 14 days; the cheap checks on arrival; full
/// validation on acceptance.
#[test]
fn lk2_queue_limits() {
    let mut net = SimNet::unpaired(&["alice"], 202).expect("net");
    let ai = net.idx("alice");
    let (id, uri) = new_link(&mut net, "alice", None);
    let inv = Invitation::from_uri(&uri).expect("uri");
    let (lid, _) = link_session(&net, "alice", &id).expect("link");
    let stat = |net: &mut SimNet, s: &str| net.n("alice").stat(s);
    let pending = |net: &mut SimNet| waiting(net, "alice", &id);
    let mut n = 0u32;
    let inject = |net: &mut SimNet, f: &Forged, req: &EnrollReq, tag: u8| {
        net.inject_at(ai, lid, f.hash(), &frame_of(req, tag))
            .expect("inject");
    };
    // 20 per hour, for five hours: 100 queued; the 21st of each hour
    // dropped and not counted.
    for hour in 0..5u32 {
        let now_s = net.now / 1000;
        for _ in 0..LINK_RATE_PER_HOUR {
            let f = Forged::new(n);
            let r = f.request(&inv, now_s, n as u8);
            inject(&mut net, &f, &r, 1);
            n += 1;
        }
        let rate = stat(&mut net, "link_rate");
        let extra = Forged::new(10_000 + hour);
        let r = extra.request(&inv, now_s, 7);
        inject(&mut net, &extra, &r, 2);
        assert_eq!(stat(&mut net, "link_rate"), rate + 1, "hour {hour}");
        assert!(
            net.n("alice")
                .db()
                .claim(&id, &extra.npub)
                .expect("claim")
                .is_none()
        );
        assert_eq!(pending(&mut net), ((hour + 1) * 20) as usize);
        net.run_for(3_600_000).expect("run");
    }
    assert_eq!(pending(&mut net), MAX_LINK_QUEUE);
    assert_eq!(stat(&mut net, "link_request_queued"), 100);
    // The 101st: the oldest (first hour, lowest npub) expires.
    let first_hour: Vec<Forged> = (0..20).map(Forged::new).collect();
    let oldest = first_hour
        .iter()
        .min_by_key(|f| f.npub)
        .expect("oldest")
        .npub;
    let oldest_hash = first_hour
        .iter()
        .find(|f| f.npub == oldest)
        .expect("f")
        .hash();
    let since = net.actions.len();
    let f = Forged::new(n);
    let now_s = net.now / 1000;
    let r = f.request(&inv, now_s, 3);
    inject(&mut net, &f, &r, 3);
    assert_eq!(pending(&mut net), MAX_LINK_QUEUE);
    assert_eq!(stat(&mut net, "link_queue_evicted"), 1);
    assert!(
        net.n("alice")
            .db()
            .claim(&id, &oldest)
            .expect("claim")
            .is_none()
    );
    assert!(
        net.actions[since..]
            .iter()
            .any(|a| a.id == lid && a.kind == ActionKind::A6 && a.remote == Some(oldest_hash))
    );
    // One per npub: a newer request replaces the pending one; an older
    // one is dropped; an exact duplicate is acknowledged again.
    let f50 = Forged::new(50);
    let newer = f50.request(&inv, now_s, 50);
    inject(&mut net, &f50, &newer, 4);
    assert_eq!(stat(&mut net, "link_request_replaced"), 1);
    let stored = net
        .n("alice")
        .db()
        .claim(&id, &f50.npub)
        .expect("claim")
        .expect("f50");
    assert_eq!(stored.request, newer.encode().expect("encode"));
    assert_eq!(pending(&mut net), MAX_LINK_QUEUE);
    let older = f50.request(&inv, now_s - 2 * 3_600, 51);
    inject(&mut net, &f50, &older, 5);
    assert_eq!(stat(&mut net, "link_stale_request"), 1);
    let acks = |net: &SimNet| {
        net.actions
            .iter()
            .filter(|a| a.id == lid && a.kind == ActionKind::A7 && a.remote == Some(f50.hash()))
            .count()
    };
    let before = acks(&net);
    let dup = stat(&mut net, "enroll_duplicate");
    inject(&mut net, &f50, &newer, 4);
    assert_eq!(stat(&mut net, "enroll_duplicate"), dup + 1);
    assert_eq!(acks(&net), before + 1, "acknowledged again");
    assert_eq!(
        net.n("alice")
            .db()
            .claim(&id, &f50.npub)
            .expect("claim")
            .expect("f50")
            .request,
        newer.encode().expect("encode")
    );
    // The cheap checks: nothing stored, nothing counted against the rate.
    let g = Forged::new(20_000);
    let queued = stat(&mut net, "link_request_queued");
    let checks: Vec<(&str, Vec<u8>, [u8; 32])> = {
        let mut v = Vec::new();
        let mut other_id = g.request(&inv, now_s, 1);
        other_id.id = [0x55; 16];
        other_id.sign(&g.secret, &[3; 32]).expect("sign");
        v.push(("enroll_unknown_id", frame_of(&other_id, 6), g.hash()));
        let mut bound = g.request(&inv, now_s, 1);
        bound.dest_hash = lane(&net, "alice", 1).1.hash;
        bound.sign(&g.secret, &[3; 32]).expect("sign");
        v.push(("enroll_wrong_binding", frame_of(&bound, 7), g.hash()));
        let ok = g.request(&inv, now_s, 1);
        v.push(("enroll_sender_mismatch", frame_of(&ok, 8), [0x66; 32]));
        let mut tampered = g.request(&inv, now_s, 1);
        tampered.nonce = [0x77; 16];
        v.push(("enroll_signature", frame_of(&tampered, 9), g.hash()));
        let stale = g.request(&inv, now_s - LINK_REQUEST_S - 1, 1);
        v.push(("link_stale", frame_of(&stale, 10), g.hash()));
        let mut big = Frame::new(FrameType::EnrollReq, [11; 16], vec![0; 100]);
        big.frag = Some((0, 5));
        v.push((
            "enroll_too_many_fragments",
            big.encode().expect("frame"),
            g.hash(),
        ));
        v
    };
    for (counter, bytes, from) in checks {
        let c = stat(&mut net, counter);
        net.inject_at(ai, lid, from, &bytes).expect("inject");
        assert_eq!(stat(&mut net, counter), c + 1, "{counter}");
        assert!(
            net.n("alice")
                .db()
                .claim(&id, &g.npub)
                .expect("claim")
                .is_none(),
            "{counter}"
        );
    }
    assert_eq!(stat(&mut net, "link_request_queued"), queued);
    // Acceptance validates in full: a made-up KeyPackage is refused, the
    // request deleted, no contact.
    let f60 = Forged::new(60);
    let r = net.call("alice", |nd, now| nd.accept_request(&id, &f60.npub, now));
    assert!(matches!(r, Err(NodeError::Refused(_))), "{r:?}");
    assert_eq!(stat(&mut net, "link_kp_invalid"), 1);
    assert!(
        net.n("alice")
            .db()
            .claim(&id, &f60.npub)
            .expect("claim")
            .is_none()
    );
    assert!(contacts(&mut net, "alice").is_empty());
    assert!(lane(&net, "alice", 1).1.published.is_empty());
    assert_eq!(pending(&mut net), MAX_LINK_QUEUE - 1);
    // 14 days: every pending request expires; the link stays.
    net.run_for(LINK_REQUEST_S * 1000 + 2_000).expect("run");
    assert_eq!(pending(&mut net), 0);
    assert_eq!(
        stat(&mut net, "link_request_expired"),
        (MAX_LINK_QUEUE - 1) as u64
    );
    let (_, ls) = link_session(&net, "alice", &id).expect("link open");
    assert!(ls.keyring.is_empty(), "every credential cleared");
    assert_eq!(ls.published, vec![x25519_public(&inv.key)]);
    assert_eq!(link_state(&mut net, "alice", &id), "active");
    let ev = net.events("alice");
    assert!(ev.iter().rev().any(|e| matches!(
        e,
        NodeEvent::LinkRequests { link_id, waiting: 0 } if *link_id == id
    )));
    contract_clean(&net, "LK2");
    report(&format!(
        "LK2 queue limits: {LINK_RATE_PER_HOUR} per hour (5 hours, the 21st dropped each hour), {MAX_LINK_QUEUE} pending (the 101st expired the oldest, its credential cleared), one per npub (newer replaced, older dropped, duplicate acknowledged again); unknown id, other binding, other sender, tampered, older than 14 days, 5 fragments dropped before storage; a made-up KeyPackage refused on acceptance; all pending expired after 14 days, the link active"
    ));
}

// ------------------------------------------------------------------ LK3

/// LK3 (AC-P4-D08 groundwork, §7.9 B): reject, block of a requester and of
/// a contact (the revocation in its order, with its typed result), the link
/// working for the others, unblock, block from the requester's side.
#[test]
fn lk3_reject_block_revoke() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol", "dave", "erin"], 203).expect("net");
    let (alice, bob, carol, dave) = (
        net.npub("alice"),
        net.npub("bob"),
        net.npub("carol"),
        net.npub("dave"),
    );
    let (id, uri) = new_link(&mut net, "alice", None);
    let (lid, _) = link_session(&net, "alice", &id).expect("link");
    let since = net.log.len();
    for who in ["bob", "carol", "dave"] {
        use_uri(&mut net, who, &uri);
    }
    assert!(run_until(&mut net, 120_000, |n| waiting(n, "alice", &id) == 3));
    // Reject: deleted, nothing sent, the requester keeps waiting.
    net.call("alice", |n, now| n.reject_request(&id, &bob, now))
        .expect("reject");
    assert_eq!(claim_state(&mut net, "alice", &id, "bob"), None);
    net.run_for(120_000).expect("run");
    assert!(sent_frames(&net, "alice", FrameType::EnrollResp, since).is_empty());
    assert_eq!(
        in_state(&mut net, "bob", &id, "alice").as_deref(),
        Some("acknowledged")
    );
    assert_eq!(link_state(&mut net, "alice", &id), "active");
    // Block a requester: its request and credential go; its requests are
    // dropped from now on.
    let carol_lane = lane(&net, "carol", 1).1.hash;
    let carol_req = stored_request(&mut net, "carol", &id, "alice");
    let since_a = net.actions.len();
    net.call("alice", |n, now| n.block(&carol, now))
        .expect("block");
    assert_eq!(net.n("alice").blocklist().expect("list"), vec![carol]);
    assert_eq!(claim_state(&mut net, "alice", &id, "carol"), None);
    assert!(
        net.actions[since_a..]
            .iter()
            .any(|a| a.id == lid && a.kind == ActionKind::A6 && a.remote == Some(carol_lane))
    );
    let ai = net.idx("alice");
    let b0 = net.n("alice").stat("enroll_blocked");
    net.inject_at(ai, lid, carol_lane, &carol_req)
        .expect("inject");
    assert_eq!(net.n("alice").stat("enroll_blocked"), b0 + 1);
    assert_eq!(claim_state(&mut net, "alice", &id, "carol"), None);
    // Dave becomes a contact, then is blocked: §7.9 B.
    net.publish_delay_ms = 6_500;
    accept(&mut net, "alice", &id, "dave");
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "dave", &id
    )));
    talk(&mut net, "alice", "dave", "LK3");
    let (la, al) = lane(&net, "alice", 1);
    let (_, dl) = lane(&net, "dave", 1);
    assert!(al.allowlist.contains(&dl.ls_public));
    let since_a = net.actions.len();
    net.events("alice");
    net.call("alice", |n, now| n.block(&dave, now))
        .expect("block");
    let order = state_actions(&net, "alice", la, since_a);
    assert_eq!(
        order,
        vec![ActionKind::A4, ActionKind::A6, ActionKind::A3],
        "§7.9 B order"
    );
    let st = net
        .n("alice")
        .revocation_status(&dave)
        .expect("status")
        .expect("revocation");
    assert_eq!(st.state, RevocationState::Applied, "{st:?}");
    assert!(st.applied && st.pending && !st.router_confirmed, "{st:?}");
    assert_eq!(st.sessions_closed, 1, "{st:?}");
    assert!(run_until(&mut net, 10_000, |n| {
        n.n("alice")
            .revocation_status(&dave)
            .expect("s")
            .is_some_and(|s| s.router_confirmed)
    }));
    let st = net
        .n("alice")
        .revocation_status(&dave)
        .expect("status")
        .expect("revocation");
    assert_eq!(st.state, RevocationState::RouterConfirmed);
    assert!(!st.pending && st.sessions_closed == 1);
    let states: Vec<RevocationState> = net
        .events("alice")
        .into_iter()
        .filter_map(|e| match e {
            NodeEvent::RevocationChanged { npub, status } if npub == dave => Some(status.state),
            _ => None,
        })
        .collect();
    assert_eq!(
        states,
        vec![
            RevocationState::Pending,
            RevocationState::Applied,
            RevocationState::RouterConfirmed
        ]
    );
    let (_, al) = lane(&net, "alice", 1);
    assert!(!al.allowlist.contains(&dl.ls_public));
    assert!(!al.keyring.contains_key(&dl.hash));
    assert!(!contacts(&mut net, "alice").contains(&dave));
    // Dave's message no longer reaches Alice; Alice sends nothing to Dave.
    let g = groups_with(&mut net, "dave", "alice")[0].clone();
    let blocked_text = "LK3: after the revocation";
    let na = net.not_authorized;
    let to_dave = |net: &SimNet| {
        net.actions
            .iter()
            .filter(|a| a.node == ai && a.kind == ActionKind::A7 && a.remote == Some(dl.hash))
            .count()
    };
    let sent_before = to_dave(&net);
    say_now(&mut net, "dave", &g, blocked_text);
    let t = net.now / 1000;
    let r = net.call("alice", |n, now| {
        n.send_text(&g, "LK3: Alice after the revocation", t, now)
    });
    assert!(matches!(r, Err(NodeError::AccessRevoked)), "{r:?}");
    net.run_for(120_000).expect("run");
    assert!(
        !texts(&mut net, "alice", &g)
            .iter()
            .any(|(_, t)| t == blocked_text)
    );
    assert!(net.not_authorized > na, "Dave's credential is off the list");
    assert_eq!(to_dave(&net), sent_before, "nothing to Dave");
    // The link keeps working for the others.
    enroll_by_link(&mut net, "alice", "erin", &id, &uri);
    talk(&mut net, "alice", "erin", "LK3");
    // Unblock: the entry goes; Carol's request is taken again; Dave stays
    // revoked.
    net.call("alice", |n, now| n.unblock(&carol, now))
        .expect("unblock");
    net.call("alice", |n, now| n.unblock(&dave, now))
        .expect("unblock");
    assert!(net.n("alice").blocklist().expect("list").is_empty());
    net.inject_at(ai, lid, carol_lane, &carol_req)
        .expect("inject");
    assert_eq!(
        claim_state(&mut net, "alice", &id, "carol").as_deref(),
        Some("pending")
    );
    assert!(!contacts(&mut net, "alice").contains(&dave));
    // Block from the requester's side: Bob's waiting request ends, his
    // lane restored; another link of Alice is refused to him.
    net.call("bob", |n, now| n.block(&alice, now))
        .expect("block");
    assert_eq!(
        in_state(&mut net, "bob", &id, "alice").as_deref(),
        Some("rejected")
    );
    assert!(net.events("bob").iter().any(|e| matches!(
        e,
        NodeEvent::EnrollmentFailed { reason: "blocked", npub, .. } if *npub == alice
    )));
    net.run_for(10_000).expect("run");
    let (_, bl) = lane(&net, "bob", 1);
    assert!(bl.published.is_empty() && bl.allowlist.is_empty() && bl.keyring.is_empty());
    let (_, uri2) = new_link(&mut net, "alice", None);
    let r = net.call("bob", |n, now| n.use_invitation(&uri2, None, None, now));
    assert!(matches!(r, Err(NodeError::Refused("blocked"))), "{r:?}");
    // After a restart: still revoked, the lane's state without Dave.
    let ai = net.idx("alice");
    net.restart(ai).expect("restart");
    net.run_for(10_000).expect("run");
    let st = net
        .n("alice")
        .revocation_status(&dave)
        .expect("status")
        .expect("revocation");
    assert_eq!(st.state, RevocationState::RouterConfirmed);
    let (_, al) = lane(&net, "alice", 1);
    let (_, el) = lane(&net, "erin", 1);
    assert_eq!(al.allowlist, vec![el.ls_public]);
    assert!(!al.keyring.contains_key(&dl.hash));
    // Dave drops Alice too; then a new enrollment through Dave's link: each
    // allows the other again (Dave's node still remembers it refused
    // Alice), a message each way in the new group.
    net.call("dave", |n, now| n.block(&alice, now))
        .expect("block");
    net.call("dave", |n, now| n.unblock(&alice, now))
        .expect("unblock");
    let (id_d, uri_d) = new_link(&mut net, "dave", None);
    enroll_by_link(&mut net, "dave", "alice", &id_d, &uri_d);
    let g2 = groups_with(&mut net, "dave", "alice")
        .into_iter()
        .find(|x| *x != g)
        .expect("the new group");
    let (t1, t2) = ("LK3: Dave again", "LK3: Alice again");
    say_now(&mut net, "dave", &g2, t1);
    say_now(&mut net, "alice", &g2, t2);
    assert!(run_until(&mut net, 300_000, |n| {
        texts(n, "alice", &g2).iter().any(|(_, t)| t == t1)
            && texts(n, "dave", &g2).iter().any(|(_, t)| t == t2)
    }));
    let _ = bob;
    contract_clean(&net, "LK3");
    report(
        "LK3 reject and block: a rejected request deleted, nothing sent; a blocked requester's request and credential gone, its request dropped (enroll_blocked); a blocked contact revoked in the order A4, A6, A3: applied at once (sessions_closed 1), router_confirmed after the republish, persisted over a restart; its messages no longer reach the owner, the owner sends it nothing; the link served another user; unblock removes the entry (the request taken again), the revocation stays; a requester blocking the owner ends its request, restored, and is refused the owner's other link; enrolled again, the revoked peer is allowed again (messages both ways)",
    );
}

// ------------------------------------------------------------------ LK4

/// LK4 (AC-P4-D08 groundwork): a revoked link stops publishing, keeps its
/// queue and opens again only to answer an accepted request; its keys go
/// with the last queued request; an expiring link; at most four links.
#[test]
fn lk4_revoke_and_expire_link() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol", "dave", "erin"], 204).expect("net");
    let (id, uri) = new_link(&mut net, "alice", None);
    let (lid, ls) = link_session(&net, "alice", &id).expect("link");
    let lk_list = ls.published.clone();
    for who in ["bob", "carol"] {
        use_uri(&mut net, who, &uri);
    }
    assert!(run_until(&mut net, 120_000, |n| waiting(n, "alice", &id) == 2));
    let since_a = net.actions.len();
    net.call("alice", |n, now| n.revoke_link(&id, now))
        .expect("revoke");
    assert_eq!(
        state_actions(&net, "alice", lid, since_a),
        vec![ActionKind::A2]
    );
    assert!(link_session(&net, "alice", &id).is_none(), "closed");
    assert_eq!(link_state(&mut net, "alice", &id), "revoked");
    assert_eq!(waiting(&mut net, "alice", &id), 2, "the queue stays");
    assert_eq!(link_local(&mut net, "alice", &id), Some(lid), "keys kept");
    let r = net.call("alice", |n, now| n.revoke_link(&id, now));
    assert!(matches!(r, Err(NodeError::Refused("link_ended"))), "{r:?}");
    // A request after the revocation reaches nothing.
    let t_dave = net.now / 1000;
    let unresolved = net.unresolved;
    use_uri(&mut net, "dave", &uri);
    net.run_for(60_000).expect("run");
    assert!(net.unresolved > unresolved, "the link Destination is gone");
    assert_eq!(claim_state(&mut net, "alice", &id, "dave"), None);
    // Accepting a queued request opens it again, to answer only.
    let since_a = net.actions.len();
    accept(&mut net, "alice", &id, "bob");
    let opened = state_actions(&net, "alice", lid, since_a);
    assert_eq!(opened.first(), Some(&ActionKind::A1), "{opened:?}");
    let (_, ls) = link_session(&net, "alice", &id).expect("open again");
    assert_eq!(ls.published, lk_list);
    let dave_req = stored_request(&mut net, "dave", &id, "alice");
    let dave_lane = lane(&net, "dave", 1).1.hash;
    let ai = net.idx("alice");
    let c0 = net.n("alice").stat("link_revoked");
    net.inject_at(ai, lid, dave_lane, &dave_req)
        .expect("inject");
    assert_eq!(net.n("alice").stat("link_revoked"), c0 + 1);
    assert_eq!(claim_state(&mut net, "alice", &id, "dave"), None);
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    )));
    talk(&mut net, "alice", "bob", "LK4");
    assert!(
        link_session(&net, "alice", &id).is_none(),
        "closed again after the answer"
    );
    assert_eq!(link_local(&mut net, "alice", &id), Some(lid), "Carol waits");
    // The last queued request decided: the keys go.
    let carol = net.npub("carol");
    net.call("alice", |n, now| n.reject_request(&id, &carol, now))
        .expect("reject");
    assert_eq!(link_local(&mut net, "alice", &id), None, "keys deleted");
    assert_eq!(waiting(&mut net, "alice", &id), 0);
    // An expiring link: it ends by itself; its queue is still answered.
    // (a term there can be: ten years at most)
    for t in [0, MAX_LINK_LIFETIME_S + 1, u64::MAX] {
        let o = LinkOptions {
            lifetime_s: Some(t),
            name: None,
        };
        let made = net.call("alice", |n, now| n.create_link(&o, now));
        assert!(matches!(made, Err(NodeError::Refused("link_lifetime"))));
    }
    let (id2, uri2) = new_link(&mut net, "alice", Some(600));
    let (lid2, _) = link_session(&net, "alice", &id2).expect("link 2");
    // (Carol's rejected request still waits on her side: one request per
    // owner at a time, so Erin uses it.)
    use_uri(&mut net, "erin", &uri2);
    assert!(run_until(&mut net, 120_000, |n| waiting(n, "alice", &id2) == 1));
    net.events("alice");
    net.run_for(602_000).expect("run");
    assert_eq!(link_state(&mut net, "alice", &id2), "expired");
    assert!(link_session(&net, "alice", &id2).is_none());
    assert!(net.events("alice").iter().any(|e| matches!(
        e,
        NodeEvent::LinkExpired { link_id } if *link_id == id2
    )));
    net.run_for(60_000).expect("run");
    let r = net.call("bob", |n, now| n.use_invitation(&uri2, None, None, now));
    assert!(
        matches!(r, Err(NodeError::Refused("invitation_expired"))),
        "{r:?}"
    );
    accept(&mut net, "alice", &id2, "erin");
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "erin", &id2
    )));
    talk(&mut net, "alice", "erin", "LK4");
    assert!(net.run_for(10_000).is_ok());
    assert_eq!(link_local(&mut net, "alice", &id2), None);
    let _ = lid2;
    // At most four active links.
    let mut ids = Vec::new();
    for _ in 0..MAX_LINKS {
        ids.push(new_link(&mut net, "alice", None).0);
    }
    let o = LinkOptions::default();
    let r = net.call("alice", |n, now| n.create_link(&o, now));
    assert!(matches!(r, Err(NodeError::Refused("links_full"))), "{r:?}");
    net.call("alice", |n, now| n.revoke_link(&ids[0], now))
        .expect("revoke");
    assert_eq!(link_local(&mut net, "alice", &ids[0]), None, "empty queue");
    new_link(&mut net, "alice", None);
    // Dave's request ends `rejected` at its 14 days, his lane restored.
    let until = (t_dave + LINK_REQUEST_S + 2) * 1000;
    let now = net.now;
    net.run_for(until.saturating_sub(now)).expect("run");
    assert_eq!(
        in_state(&mut net, "dave", &id, "alice").as_deref(),
        Some("rejected")
    );
    let (_, dl) = lane(&net, "dave", 1);
    assert!(dl.published.is_empty() && dl.allowlist.is_empty() && dl.keyring.is_empty());
    contract_clean(&net, "LK4");
    report(
        "LK4 revoked and expired links: revocation closed the link Destination (A2), the queue kept with its keys; a request after it reached nothing; accepting a queued request opened it again (A1) to answer, a new request meanwhile dropped (link_revoked), closed after the answer; the keys deleted with the last queued request; an expiring link ended by itself (LinkExpired, A2), refused to new users, its queued request still answered; at most 4 active links; the unanswered requester rejected at 14 days, restored",
    );
}

// ------------------------------------------------------------------ LK5

fn crash_link_run(point: CrashPoint, seed: u64) {
    let mut net = SimNet::unpaired(&["alice", "bob"], seed).expect("net");
    let (alice, bob) = (net.npub("alice"), net.npub("bob"));
    let ai = net.idx("alice");
    let (id, uri) = new_link(&mut net, "alice", None);
    if point == CrashPoint::LinkAfterRequestPersisted {
        net.n("alice").arm_crash(point);
    }
    use_uri(&mut net, "bob", &uri);
    if point == CrashPoint::LinkAfterRequestPersisted {
        assert!(run_until(&mut net, 60_000, |n| !n.is_up(ai)), "{point:?}");
        net.run_for(5_000).expect("run");
        net.start(ai).expect("restart");
    }
    assert!(
        run_until(&mut net, 300_000, |n| in_state(n, "bob", &id, "alice")
            .as_deref()
            == Some("acknowledged")
            && claim_state(n, "alice", &id, "bob").as_deref()
                == Some("pending")),
        "{point:?}: not queued"
    );
    if point != CrashPoint::LinkAfterRequestPersisted {
        net.n("alice").arm_crash(point);
    }
    let r = net.call("alice", |n, now| n.accept_request(&id, &bob, now));
    match r {
        Ok(()) => {}
        Err(NodeError::Crashed(p)) => assert_eq!(p, point),
        Err(e) => panic!("{e:?}"),
    }
    if point != CrashPoint::LinkAfterRequestPersisted {
        assert!(run_until(&mut net, 120_000, |n| !n.is_up(ai)), "{point:?}");
        net.run_for(5_000).expect("run");
        net.start(ai).expect("restart");
    }
    assert!(
        run_until(&mut net, 900_000, |n| established(n, "alice", "bob", &id)),
        "{point:?}: not established"
    );
    assert_eq!(contacts(&mut net, "alice"), [bob].into());
    assert_eq!(contacts(&mut net, "bob"), [alice].into());
    assert_eq!(groups_with(&mut net, "alice", "bob").len(), 1);
    talk(&mut net, "alice", "bob", &format!("{point:?}"));
    contract_clean(&net, &format!("{point:?}"));
}

/// LK5: a link enrollment and a revocation interrupted, resumed after the
/// restart.
#[test]
fn lk5_interrupted_link() {
    let points = [
        CrashPoint::LinkAfterRequestPersisted,
        CrashPoint::EnrollAfterAcceptPersisted,
        CrashPoint::EnrollAfterResponseDelivered,
    ];
    for (i, p) in points.iter().enumerate() {
        crash_link_run(*p, 500 + i as u64);
    }
    // A revoked link with a queued request: not opened at the start; the
    // acceptance after the restart opens it.
    let mut net = SimNet::unpaired(&["alice", "bob"], 510).expect("net");
    let ai = net.idx("alice");
    let (id, uri) = new_link(&mut net, "alice", None);
    let (lid, _) = link_session(&net, "alice", &id).expect("link");
    use_uri(&mut net, "bob", &uri);
    assert!(run_until(&mut net, 120_000, |n| waiting(n, "alice", &id) == 1));
    net.call("alice", |n, now| n.revoke_link(&id, now))
        .expect("revoke");
    let since_a = net.actions.len();
    net.restart(ai).expect("restart");
    assert!(
        state_actions(&net, "alice", lid, since_a).is_empty(),
        "not opened at the start"
    );
    assert_eq!(link_local(&mut net, "alice", &id), Some(lid));
    accept(&mut net, "alice", &id, "bob");
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    )));
    net.run_for(10_000).expect("run");
    assert_eq!(link_local(&mut net, "alice", &id), None);
    contract_clean(&net, "revoked link restart");
    // Restart while an accepted request of a revoked link waits for its
    // lane's E3: the link Destination opens at the start.
    let mut net = SimNet::unpaired(&["alice", "bob"], 511).expect("net");
    let ai = net.idx("alice");
    net.publish_delay_ms = 6_500;
    let (id, uri) = new_link(&mut net, "alice", None);
    let (lid, _) = link_session(&net, "alice", &id).expect("link");
    use_uri(&mut net, "bob", &uri);
    assert!(run_until(&mut net, 120_000, |n| waiting(n, "alice", &id) == 1));
    net.call("alice", |n, now| n.revoke_link(&id, now))
        .expect("revoke");
    accept(&mut net, "alice", &id, "bob");
    let since_a = net.actions.len();
    net.restart(ai).expect("restart");
    assert_eq!(
        state_actions(&net, "alice", lid, since_a).first(),
        Some(&ActionKind::A1)
    );
    assert!(run_until(&mut net, 300_000, |n| established(
        n, "alice", "bob", &id
    )));
    contract_clean(&net, "accepted on a revoked link, restart");
    // A crash right after a revocation was persisted: after the restart
    // the lane's state leaves the contact out and A6 goes out again.
    let mut net = SimNet::unpaired(&["alice", "bob"], 512).expect("net");
    let ai = net.idx("alice");
    let bob = net.npub("bob");
    let (id, uri) = new_link(&mut net, "alice", None);
    enroll_by_link(&mut net, "alice", "bob", &id, &uri);
    let (la, _) = lane(&net, "alice", 1);
    let (_, bl) = lane(&net, "bob", 1);
    net.n("alice").arm_crash(CrashPoint::RevokeAfterPersisted);
    let r = net.call("alice", |n, now| n.block(&bob, now));
    assert!(
        matches!(r, Err(NodeError::Crashed(CrashPoint::RevokeAfterPersisted))),
        "{r:?}"
    );
    let since_a = net.actions.len();
    net.start(ai).expect("restart");
    net.run_for(10_000).expect("run");
    assert!(
        net.actions[since_a..]
            .iter()
            .any(|a| a.id == la && a.kind == ActionKind::A6 && a.remote == Some(bl.hash)),
        "A6 again"
    );
    let st = net
        .n("alice")
        .revocation_status(&bob)
        .expect("status")
        .expect("revocation");
    assert_eq!(st.state, RevocationState::RouterConfirmed, "{st:?}");
    assert_eq!(net.n("alice").blocklist().expect("list"), vec![bob]);
    assert!(contacts(&mut net, "alice").is_empty());
    let (_, al) = lane(&net, "alice", 1);
    assert!(al.allowlist.is_empty() && al.published.is_empty() && al.keyring.is_empty());
    contract_clean(&net, "revocation crash");
    report(&format!(
        "LK5 interrupted link: {} crash points ({}) each resumed to one contact per side, one 1:1 group, messages both ways; a revoked link with a queued request not opened at the start, opened by the acceptance after it; a restart with an accepted request of a revoked link waiting for E3 opened it at the start; a crash after a persisted revocation: the contact left out of the lane's state, A6 again, router_confirmed; E8 0",
        points.len(),
        points
            .iter()
            .map(|p| format!("{p:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
}

// ------------------------------------------------------------------ LK6

/// LK6 (ADR-025 additions): A5's refusals, E2 before any lookup, the
/// sessions A4 and A6 close, the revocation's actions and its failure.
#[test]
fn lk6_contract_additions() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol", "dave"], 206).expect("net");
    let (bob, carol) = (net.npub("bob"), net.npub("carol"));
    let ai = net.idx("alice");
    let (id, uri) = new_link(&mut net, "alice", None);
    enroll_by_link(&mut net, "alice", "bob", &id, &uri);
    talk(&mut net, "alice", "bob", "LK6");
    let (la, al) = lane(&net, "alice", 1);
    let (_, bl) = lane(&net, "bob", 1);
    // A5: no type-4 key; 17 keys; 16 keys taken.
    let key = |b: u8| EncKey {
        enc_type: ENC_TYPE_X25519,
        key: x25519_public(&[b; 32]),
    };
    let other = |b: u8| EncKey {
        enc_type: 6,
        key: [b; 32],
    };
    let base = RemoteRef::of(&DestKeys {
        seed: Zeroizing::new([90; 32]),
        crypto: Zeroizing::new([91; 32]),
        padding: [92; 32],
        ls_keys: vec![SecretEncKey {
            enc_type: ENC_TYPE_X25519,
            key: Zeroizing::new([93; 32]),
        }],
    });
    let cases: Vec<(Vec<EncKey>, Option<Refusal>)> = vec![
        (vec![other(1)], Some(Refusal::NoX25519Key)),
        (
            std::iter::once(key(2)).chain((0..16).map(other)).collect(),
            Some(Refusal::TooManyKeys),
        ),
        (
            std::iter::once(key(2)).chain((0..15).map(other)).collect(),
            None,
        ),
    ];
    for (statics, want) in cases {
        let r0 = net.refusals.len();
        let remote = RemoteRef {
            statics,
            ..base.clone()
        };
        let h = remote.hash();
        net.submit(
            "alice",
            Action::SetCredential {
                id: la,
                remote,
                key: Zeroizing::new([94; 32]),
            },
        );
        match want {
            Some(reason) => {
                assert_eq!(net.refusals.len(), r0 + 1);
                let rf = &net.refusals[r0];
                assert_eq!((rf.action, &rf.reason), (ActionKind::A5, &reason));
                assert!(!net.sessions("alice")[&la].keyring.contains_key(&h));
            }
            None => {
                assert_eq!(net.refusals.len(), r0);
                assert!(net.sessions("alice")[&la].keyring.contains_key(&h));
            }
        }
    }
    net.refusals.clear();
    // E2 before any lookup: a remote no router knows, off the allowlist.
    let stranger = RemoteRef {
        statics: vec![key(5)],
        ..base.clone()
    };
    let sh = stranger.hash();
    net.submit(
        "alice",
        Action::SetCredential {
            id: la,
            remote: stranger,
            key: Zeroizing::new([95; 32]),
        },
    );
    let (s5, unres) = (net.status5, net.unresolved);
    net.submit(
        "alice",
        Action::Send {
            id: la,
            to: sh,
            kind: inim_transport_api::Kind::D2,
            bytes: vec![1; 10],
        },
    );
    assert_eq!(net.status5, s5 + 1, "E2");
    assert_eq!(net.unresolved, unres, "no lookup");
    net.status5 = 0;
    // A4 closes the session with a removed key; A6 after it finds none.
    let c0 = net.closed.len();
    let v = al.allowlist_version + 100;
    net.submit(
        "alice",
        Action::SetAllowlist {
            id: la,
            version: v,
            statics: vec![],
        },
    );
    net.submit(
        "alice",
        Action::ClearCredential {
            id: la,
            remote_hash: bl.hash,
        },
    );
    assert_eq!(
        net.closed[c0..].to_vec(),
        vec![(ai, la, ActionKind::A4, 1), (ai, la, ActionKind::A6, 0)]
    );
    // The node's own state back (its start); A6 first this time.
    net.restart(ai).expect("restart");
    talk(&mut net, "alice", "bob", "LK6 again");
    let c0 = net.closed.len();
    net.submit(
        "alice",
        Action::ClearCredential {
            id: la,
            remote_hash: bl.hash,
        },
    );
    assert_eq!(net.closed[c0..].to_vec(), vec![(ai, la, ActionKind::A6, 1)]);
    // A send alone, nothing heard back, opens the session too.
    net.restart(ai).expect("restart");
    net.submit(
        "alice",
        Action::Send {
            id: la,
            to: bl.hash,
            kind: inim_transport_api::Kind::D2,
            bytes: vec![0; 10],
        },
    );
    let c0 = net.closed.len();
    net.submit(
        "alice",
        Action::ClearCredential {
            id: la,
            remote_hash: bl.hash,
        },
    );
    assert_eq!(net.closed[c0..].to_vec(), vec![(ai, la, ActionKind::A6, 1)]);
    net.restart(ai).expect("restart");
    talk(&mut net, "alice", "bob", "LK6 third");
    // The node's revocation: A4, A6, A3 with the versions it stored.
    let since_a = net.actions.len();
    let c0 = net.closed.len();
    net.call("alice", |n, now| n.revoke_contact(&bob, now))
        .expect("revoke");
    let acts: Vec<_> = net.actions[since_a..]
        .iter()
        .filter(|a| a.node == ai && a.id == la && a.kind != ActionKind::A7)
        .cloned()
        .collect();
    assert_eq!(
        acts.iter().map(|a| a.kind).collect::<Vec<_>>(),
        vec![ActionKind::A4, ActionKind::A6, ActionKind::A3]
    );
    let row = net
        .n("alice")
        .db()
        .revocations()
        .expect("rows")
        .pop()
        .expect("row");
    assert_eq!(acts[0].version, Some(row.allowlist_version));
    assert_eq!(acts[1].remote, Some(bl.hash));
    assert_eq!(acts[2].version, Some(row.clients_version));
    assert_eq!(
        net.closed[c0..].to_vec(),
        vec![(ai, la, ActionKind::A4, 1), (ai, la, ActionKind::A6, 0)]
    );
    let st = net
        .n("alice")
        .revocation_status(&bob)
        .expect("s")
        .expect("r");
    assert_eq!(st.state, RevocationState::RouterConfirmed);
    assert_eq!(st.sessions_closed, 1);
    // Again: nothing changes, nothing is handed out; a stranger refused.
    let since_a = net.actions.len();
    let rows = net.n("alice").db().revocations().expect("rows").len();
    net.call("alice", |n, now| n.revoke_contact(&bob, now))
        .expect("again");
    assert!(
        net.actions[since_a..]
            .iter()
            .all(|a| a.node != ai || a.kind == ActionKind::A7),
        "nothing handed out"
    );
    assert_eq!(net.n("alice").db().revocations().expect("rows").len(), rows);
    let stranger_npub = [0x42; 32];
    let r = net.call("alice", |n, now| n.revoke_contact(&stranger_npub, now));
    assert!(
        matches!(r, Err(NodeError::Refused("not_a_contact"))),
        "{r:?}"
    );
    // Pending until both E4 and E9 are in: E9 withheld, E3 alone confirms
    // nothing; E9 then completes it.
    let dave = net.npub("dave");
    enroll_by_link(&mut net, "alice", "dave", &id, &uri);
    let held = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let h2 = held.clone();
    net.answer_filter = Some(Box::new(move |i, ev| {
        let hold = i == ai && matches!(ev, Event::CredentialCleared { .. });
        if hold {
            h2.borrow_mut().push(ev.clone());
        }
        hold
    }));
    net.call("alice", |n, now| n.revoke_contact(&dave, now))
        .expect("revoke");
    net.answer_filter = None;
    net.run_for(10_000).expect("run");
    let st = net
        .n("alice")
        .revocation_status(&dave)
        .expect("s")
        .expect("r");
    assert_eq!(st.state, RevocationState::Pending, "{st:?}");
    assert!(st.pending && !st.applied && !st.router_confirmed, "{st:?}");
    let e9 = held.borrow_mut().pop().expect("E9 withheld");
    net.call("alice", |n, now| n.on_transport_event(e9, now))
        .expect("E9");
    let st = net
        .n("alice")
        .revocation_status(&dave)
        .expect("s")
        .expect("r");
    assert_eq!(st.state, RevocationState::RouterConfirmed, "{st:?}");
    // An E8 for one of its actions makes a revocation `failed`, for good.
    net.publish_delay_ms = 6_500;
    enroll_by_link(&mut net, "alice", "carol", &id, &uri);
    net.call("alice", |n, now| n.revoke_contact(&carol, now))
        .expect("revoke");
    let row = net
        .n("alice")
        .db()
        .revocations()
        .expect("rows")
        .pop()
        .expect("row");
    let lane_c = row.local_id;
    let ev = Event::Refused {
        id: lane_c,
        action: ActionKind::A3,
        version: Some(row.clients_version),
        reason: Refusal::LeaseSetRefused,
        remote: None,
    };
    net.call("alice", |n, now| n.on_transport_event(ev, now))
        .expect("E8");
    let st = net
        .n("alice")
        .revocation_status(&carol)
        .expect("s")
        .expect("r");
    assert_eq!(st.state, RevocationState::Failed);
    assert!(!st.pending && !st.router_confirmed);
    net.run_for(10_000).expect("run");
    let st = net
        .n("alice")
        .revocation_status(&carol)
        .expect("s")
        .expect("r");
    assert_eq!(
        st.state,
        RevocationState::Failed,
        "E3 after it changes nothing"
    );
    assert_eq!(net.mismatches, 0);
    assert_eq!(net.status5, 0);
    assert!(net.refusals.is_empty(), "{:?}", net.refusals);
    report(
        "LK6 contract additions: A5 refused without a type-4 key (NoX25519Key) and with 17 keys (TooManyKeys), 16 taken; E2 before any lookup for a remote no router knows; A4 closed the session with the removed key (1), A6 after it 0, A6 alone 1, after a send alone 1; the node's revocation handed out A4, A6, A3 with its stored versions, sessions_closed 1, router_confirmed; called again it changed nothing, a stranger refused (not_a_contact); with E9 withheld it stayed pending past E3, E9 completed it; an E8 for its A3 made another failed, E3 after it changed nothing",
    );
}

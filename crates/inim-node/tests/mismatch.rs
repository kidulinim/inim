//! Phase 5 patch P5.5: a contact that speaks another version of the protocol
//! (AC-T-28). Rows PM1 … PM4 of docs/plans/p5-test-matrix.md.
mod support;

use inim_cbor::{Key, Map, Value};
use inim_core::keystore::{DB_LABEL_CORE, derive_db_key};
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_node::profile::INIM_APP_KIND;
use inim_node::sim::SimNet;
use inim_node::{
    HELLO_AGAIN_MS, InviteOptions, LinkOptions, NodeError, NodeEvent, Npub, ProtocolMismatch,
};
use inim_transport_api::{LocalId, Role};
use inim_wire::contact::{
    D_TAG_CARD_UPDATE, D_TAG_OFFER, D_TAG_ROTATE, INVITE_URI_PREFIX, b64url_decode, b64url_encode,
};
use inim_wire::{FRAME_SIZE, Frame, FrameType, HelloBody, split};
use support::*;

const SEC: u64 = 1_000;
const MIN: u64 = 60 * SEC;
const HOUR: u64 = 60 * MIN;

/// `bytes`, a CBOR map, as a later version of it: `v`, and a key nobody knows.
fn later(bytes: &[u8], v: u64) -> Vec<u8> {
    let Ok(Value::Map(mut m)) = inim_cbor::decode(bytes) else {
        panic!("not a map");
    };
    m.insert(Key::from("v"), Value::Uint(v));
    m.insert(Key::from("zz"), Value::Text("something new".into()));
    inim_cbor::encode(&Value::Map(m)).expect("cbor")
}

fn later_uri(uri: &str) -> String {
    let bytes = b64url_decode(uri.strip_prefix(INVITE_URI_PREFIX).expect("uri")).expect("b64");
    format!("{INVITE_URI_PREFIX}{}", b64url_encode(&later(&bytes, 2)))
}

fn lane(net: &SimNet, who: &str) -> (LocalId, [u8; 32]) {
    let (id, s) = net.session_of(who, Role::Lane { n: 1 }).expect("lane");
    (id, s.hash)
}

/// A datagram from Bob's lane at Alice's.
fn from_bob(net: &mut SimNet, bytes: &[u8]) {
    let ((al, _), (_, bh)) = (lane(net, "alice"), lane(net, "bob"));
    let a = net.idx("alice");
    net.inject_at(a, al, bh, bytes).expect("inject");
}

fn hello(versions: &[u64], features: &[&str]) -> Vec<u8> {
    let body = HelloBody {
        versions: versions.to_vec(),
        features: features.iter().map(|f| (*f).to_owned()).collect(),
        max_frame: FRAME_SIZE as u64,
    };
    static NO: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);
    let no = NO.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Frame::new(FrameType::Hello, [no; 16], body.encode().expect("body"))
        .encode()
        .expect("frame")
}

fn ping(id: u8) -> Vec<u8> {
    Frame::new(FrameType::Ping, [id; 16], Vec::new())
        .encode()
        .expect("ping")
}

/// What Alice was told of Bob's version since the last call.
fn told(net: &mut SimNet) -> Vec<Option<ProtocolMismatch>> {
    let bob = net.npub("bob");
    net.events("alice")
        .into_iter()
        .filter_map(|e| match e {
            NodeEvent::ContactProtocol { npub, mismatch } if npub == bob => Some(mismatch),
            _ => None,
        })
        .collect()
}

fn speaks(theirs: &[u64], needs: &[&str]) -> ProtocolMismatch {
    ProtocolMismatch {
        theirs: theirs.to_vec(),
        needs: needs.iter().map(|n| (*n).to_owned()).collect(),
    }
}

/// Alice and Bob, contacts; their conversation.
fn contacts(seed: u64) -> (SimNet, Vec<u8>, Npub) {
    let mut net = SimNet::unpaired(&["alice", "bob"], seed).expect("net");
    let o = InviteOptions {
        auto_accept: true,
        ..InviteOptions::default()
    };
    let (_, uri) = net
        .call("alice", |n, now| n.create_invitation(&o, now))
        .expect("invitation");
    net.call("bob", |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use");
    assert!(run_until(&mut net, 10 * MIN, |n| one_contact(
        n, "alice", "bob"
    ) && rotated(
        n, "alice", "bob"
    )));
    net.run_for(MIN).expect("run");
    let g = groups_with(&mut net, "alice", "bob").remove(0);
    let bob = net.npub("bob");
    net.events("alice");
    (net, g, bob)
}

/// PM1 (AC-T-28): frames of another version.
#[test]
fn pm1_another_version() {
    let (mut net, g, bob) = contacts(5_601);
    let before = net.log.len();
    // for an hour, one a minute, of a later version and of an older one: a
    // text of his as it would come
    let text = Frame::new(FrameType::Event, [9; 16], vec![1; 300])
        .encode()
        .expect("frame");
    // (his real node speaks version 1: nothing of it arrives meanwhile)
    let b = net.idx("bob");
    net.drop_filter = Some(Box::new(move |s| s.from == b));
    for k in 0..59u64 {
        let v = if k % 2 == 0 { 2 } else { 0 };
        from_bob(&mut net, &later(&text, v));
        net.run_for(MIN).expect("run");
    }
    assert_eq!(told(&mut net), [Some(speaks(&[2], &[]))], "told once");
    let p = net.n("alice").protocol_of(&bob).cloned();
    assert!(p.is_some_and(|p| [vec![0], vec![2]].contains(&p.theirs)));
    assert_eq!(net.n("alice").stat("protocol_mismatch"), 59);
    let sent = frames(&net, "alice", "bob", before);
    let hellos = |s: &[(inim_node::sim::Sent, Frame)]| {
        s.iter().filter(|(_, f)| f.t == FrameType::Hello).count()
    };
    assert_eq!(hellos(&sent), 1, "she says once what she speaks");
    assert_eq!(sent.len(), 1, "nothing else is said of it: {sent:?}");
    // what she sends goes on, of her version
    net.drop_filter = None;
    say_now(&mut net, "alice", &g, "are you there");
    net.run_for(5 * SEC).expect("run");
    assert_eq!(texts(&mut net, "bob", &g).len(), 1);
    // (his `ACK` was of version 1: understood again)
    assert_eq!(told(&mut net), [None]);
    assert!(net.n("alice").protocol_of(&bob).is_none());
    // and once more: told again; the hour is not over for the `HELLO`
    net.drop_filter = Some(Box::new(move |s| s.from == b));
    from_bob(&mut net, &later(&text, 7));
    from_bob(&mut net, &later(&text, 7));
    net.run_for(SEC).expect("run");
    assert_eq!(told(&mut net), [Some(speaks(&[7], &[]))]);
    net.run_for(HELLO_AGAIN_MS).expect("run");
    from_bob(&mut net, &later(&text, 7));
    net.run_for(SEC).expect("run");
    let sent = frames(&net, "alice", "bob", before);
    assert!((2..=3).contains(&hellos(&sent)), "{}", hellos(&sent));
    assert!(told(&mut net).is_empty());
    from_bob(&mut net, &ping(3));
    assert_eq!(told(&mut net), [None]);
    // a stranger at her lane: not a word
    let since = net.log.len();
    let (al, _) = lane(&net, "alice");
    let a = net.idx("alice");
    net.inject_at(a, al, [7; 32], &later(&text, 2))
        .expect("inject");
    net.run_for(MIN).expect("run");
    assert_eq!(net.log.len(), since);
    assert!(net.refusals.is_empty());
    report(
        "PM1 an hour of frames of versions 2 and 0 from a contact: none looked at, told once with the version, one HELLO back in the hour, texts to it go on in version 1; its first frame of version 1 ends it, and the next other one is told again; a stranger gets no word",
    );
}

/// PM2 (AC-T-28): what a `HELLO` says.
#[test]
fn pm2_what_a_hello_says() {
    let (mut net, _, bob) = contacts(5_602);
    let cases: [(&[u64], &[&str], Option<ProtocolMismatch>); 6] = [
        (&[2, 3], &[], Some(speaks(&[2, 3], &[]))),
        (&[1, 2], &[], None),
        (&[1], &["pictures", "calls.v2"], None),
        (
            &[1],
            &["pictures", "padding!"],
            Some(speaks(&[1], &["padding!"])),
        ),
        (&[4], &["padding!"], Some(speaks(&[4], &["padding!"]))),
        (&[1], &[], None),
    ];
    let mut last = None;
    for (versions, features, want) in cases {
        from_bob(&mut net, &hello(versions, features));
        let mut said = Vec::new();
        if want.is_some() != last.is_some() {
            said.push(want.clone());
        }
        assert_eq!(told(&mut net), said, "{versions:?} {features:?}");
        assert_eq!(net.n("alice").protocol_of(&bob).cloned(), want);
        last = want;
        net.run_for(MIN).expect("run");
    }
    // a later node may say more in it
    let Ok(Value::Map(mut f)) = inim_cbor::decode(&hello(&[1, 2], &[])) else {
        panic!("frame")
    };
    let mut body: Map = match f
        .get(&Key::from("b"))
        .map(|b| inim_cbor::decode(b.as_bytes().expect("bytes")).expect("cbor"))
    {
        Some(Value::Map(m)) => m,
        _ => panic!("body"),
    };
    body.insert(Key::from("new"), Value::Uint(5));
    let body = inim_cbor::encode(&Value::Map(body)).expect("cbor");
    f.insert(Key::from("b"), Value::Bytes(body));
    let had = net.n("alice").stat("hello");
    from_bob(&mut net, &inim_cbor::encode(&Value::Map(f)).expect("cbor"));
    assert_eq!(net.n("alice").stat("hello"), had + 1);
    assert!(told(&mut net).is_empty());
    report(
        "PM2 a HELLO with other versions alone, or with a feature that has to be known: told, with its versions and the name; with ours among them, with features that need not be known, with keys nobody knows: not",
    );
}

/// PM3: an invitation, a link, an answer, a request of a later version.
#[test]
fn pm3_a_later_invitation() {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 5_603).expect("net");
    let (once_id, once) = net
        .call("alice", |n, now| {
            n.create_invitation(&InviteOptions::default(), now)
        })
        .expect("invitation");
    let (_, link) = net
        .call("alice", |n, now| {
            n.create_link(&LinkOptions::default(), now)
        })
        .expect("link");
    net.run_for(MIN).expect("run");
    let since = net.log.len();
    for uri in [&once, &link] {
        let uri = later_uri(uri);
        let now = net.now;
        let r = net.n("bob").preview_invitation(&uri, now);
        assert!(
            matches!(r, Err(NodeError::Refused("protocol_mismatch"))),
            "{r:?}"
        );
        for r in [
            net.call("bob", |n, now| n.use_invitation(&uri, None, None, now)),
            net.call("bob", |n, now| {
                n.use_invitation_again(&uri, None, None, now)
            }),
        ] {
            assert!(
                matches!(r, Err(NodeError::Refused("protocol_mismatch"))),
                "{r:?}"
            );
        }
    }
    let r = net.n("bob").preview_invitation("inim://i/AAAA", 0);
    assert!(matches!(r, Err(NodeError::Refused("invitation_invalid"))));
    net.run_for(MIN).expect("run");
    assert_eq!(net.log.len(), since, "nothing sent");
    assert!(net.n("bob").db().invite_ins().expect("in").is_empty());

    // a request of a later version: no word to whoever asks
    let (a, b) = (net.idx("alice"), net.idx("bob"));
    let kept = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let k = kept.clone();
    net.drop_filter = Some(Box::new(move |s| {
        let enrolls = Frame::decode(&s.bytes)
            .is_ok_and(|f| [FrameType::EnrollReq, FrameType::EnrollResp].contains(&f.t));
        if enrolls {
            k.borrow_mut().push(s.clone());
        }
        enrolls
    }));
    net.call("bob", |n, now| n.use_invitation(&once, None, None, now))
        .expect("use");
    net.run_for(10 * SEC).expect("run");
    let req = kept.borrow().first().cloned().expect("a request");
    let asked = net.n("alice").stat("enroll_protocol_mismatch");
    let body = net
        .n("bob")
        .db()
        .invite_ins()
        .expect("in")
        .remove(0)
        .request;
    let (eid, eh, _) = net
        .session_of("alice", Role::Enrollment)
        .map(|(id, s)| (id, s.hash, ()))
        .expect("enrollment");
    let (bl, bh) = lane(&net, "bob");
    let since = net.log.len();
    for f in split(FrameType::EnrollReq, [5; 16], &later(&body, 2)).expect("split") {
        net.inject_at(a, eid, bh, &f.encode().expect("frame"))
            .expect("inject");
    }
    net.run_for(SEC).expect("run");
    assert_eq!(net.n("alice").stat("enroll_protocol_mismatch"), asked + 1);
    let to_him = net.log[since..].iter().filter(|s| s.from == a).count();
    assert_eq!(to_him, 0, "no word");
    assert_eq!(req.from, b);

    // somebody else says that it answers him, in a later version: nothing
    net.events("bob");
    for f in split(FrameType::EnrollResp, [7; 16], &later(&body, 2)).expect("split") {
        net.inject_at(b, bl, [9; 32], &f.encode().expect("frame"))
            .expect("inject");
    }
    assert!(net.events("bob").is_empty());

    // the answer to his request is of a later version: it is over
    for f in split(FrameType::EnrollResp, [6; 16], &later(&body, 2)).expect("split") {
        net.inject_at(b, bl, eh, &f.encode().expect("frame"))
            .expect("inject");
    }
    let alice = net.npub("alice");
    let failed: Vec<&str> = net
        .events("bob")
        .iter()
        .filter_map(|e| match e {
            NodeEvent::EnrollmentFailed { id, npub, reason }
                if *id == once_id && *npub == alice =>
            {
                Some(*reason)
            }
            _ => None,
        })
        .collect();
    assert_eq!(failed, ["protocol_mismatch"]);
    let since = net.log.len();
    net.run_for(HOUR).expect("run");
    assert_eq!(net.log.len(), since, "he asks no more");
    // of two requests it ends the one it is for, also as a frame of another
    // version
    let (_, hers) = net
        .call("carol", |n, now| {
            n.create_invitation(&InviteOptions::default(), now)
        })
        .expect("invitation");
    net.run_for(MIN).expect("run");
    for uri in [&link, &hers] {
        net.call("bob", |n, now| n.use_invitation(uri, None, None, now))
            .expect("use");
    }
    net.run_for(10 * SEC).expect("run");
    let (_, s) = net
        .session_of("carol", Role::Enrollment)
        .expect("enrollment");
    let ch = s.hash;
    net.inject_at(b, bl, ch, &later(&ping(1), 2))
        .expect("inject");
    net.run_for(SEC).expect("run");
    let open = net.n("bob").db().invite_ins().expect("in");
    let of = |who| open.iter().filter(move |r| r.inviter == who);
    let (alice, carol) = (net.npub("alice"), net.npub("carol"));
    assert!(of(alice).any(|r| r.state == "requested"));
    assert!(
        of(carol).all(|r| r.state == "rejected"),
        "{:?}",
        of(carol).count()
    );
    report(
        "PM3 an invitation and a link of version 2 are refused as `protocol_mismatch`, nothing stored or sent; a request of version 2 is counted and not answered; an answer of version 2 ends the request with that reason",
    );
}

/// PM4: a card, a key, an offer of a later version inside the conversation.
#[test]
fn pm4_a_later_payload() {
    let (mut net, g, bob) = contacts(5_604);
    let alice = net.npub("alice");
    let had = net.n("alice").db().peer_lanes().expect("lanes").remove(0);
    let tell = |net: &mut SimNet, tag: &str, body: &[u8]| {
        let ev = MarmotAppEvent::new(
            hex::encode(net.npub("bob")),
            net.now / 1000,
            INIM_APP_KIND,
            vec![vec!["d".into(), tag.into()]],
            b64url_encode(body),
        );
        net.call("bob", |n, now| n.send_app_event(&g, &ev, now))
            .expect("send");
        net.run_for(5 * SEC).expect("run");
    };
    let mut m = Map::new();
    m.insert(Key::from("v"), Value::Uint(3));
    m.insert(Key::from("what"), Value::Text("nobody knows".into()));
    let new = inim_cbor::encode(&Value::Map(m)).expect("cbor");
    tell(&mut net, D_TAG_CARD_UPDATE, &new);
    assert_eq!(told(&mut net), [Some(speaks(&[3], &[]))]);
    for tag in [D_TAG_ROTATE, D_TAG_OFFER, D_TAG_CARD_UPDATE] {
        tell(&mut net, tag, &new);
    }
    // (the frames they came in were of version 1, and that ends nothing; nor
    // does another start, and nothing is told again)
    assert_eq!(told(&mut net), []);
    for _ in 0..2 {
        let known = net.n("alice").protocol_of(&bob).cloned();
        assert_eq!(known, Some(speaks(&[3], &[])));
        net.restart(0).expect("restart");
        net.run_for(MIN).expect("run");
    }
    assert_eq!(told(&mut net), []);
    // one that is no CBOR is only broken
    tell(&mut net, D_TAG_ROTATE, b"\xff");
    assert_eq!(told(&mut net), []);
    let now = net.n("alice").db().peer_lanes().expect("lanes").remove(0);
    assert_eq!(
        (had.card, had.client_key),
        (now.card, now.client_key),
        "what she had"
    );
    // Bob moves: a card she reads
    net.call("bob", |n, now| n.migrate_lane(1, now))
        .expect("migrate");
    assert!(run_until(&mut net, HOUR, |n| n
        .n("alice")
        .protocol_of(&bob)
        .is_none()));
    assert_eq!(told(&mut net), [None]);
    net.restart(0).expect("restart");
    assert!(net.n("alice").protocol_of(&bob).is_none(), "it is over");
    // what another build could not read, this one may
    tell(&mut net, D_TAG_CARD_UPDATE, &new);
    assert_eq!(told(&mut net), [Some(speaks(&[3], &[]))]);
    net.crash(0);
    let o = &net.nodes[0].opts;
    let c = rusqlite::Connection::open(&o.inim_db).expect("open");
    let key = hex::encode(derive_db_key(&o.root, DB_LABEL_CORE).expose());
    let sql = "UPDATE settings SET value = '[3,\"0\"]' WHERE key LIKE 'protocol.%'";
    c.execute_batch(&format!(
        "PRAGMA key = \"x'{key}'\"; PRAGMA cipher_compatibility = 4; {sql};"
    ))
    .expect("of another build");
    assert_eq!(c.changes(), 1);
    drop(c);
    net.start(0).expect("start");
    assert!(net.n("alice").protocol_of(&bob).is_none());
    say_now(&mut net, "alice", &g, "still here");
    net.run_for(MIN).expect("run");
    assert_eq!(texts(&mut net, "bob", &g).len(), 1);
    let _ = alice;
    report(
        "PM4 a card, a key and an offer of version 3 in our conversation: told once, what we had stays, known after a start as well; a card that can be read ends it",
    );
}

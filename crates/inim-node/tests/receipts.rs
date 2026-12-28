//! Phase 5 patch P5.5: what was read, and whom that is told (AC-P5-D04).
//! Rows RC1 … RC9 of docs/plans/p5-test-matrix.md.
mod support;

use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_node::profile::INIM_APP_KIND;
use inim_node::sim::SimNet;
use inim_node::{CrashPoint, DeliveryState, InviteOptions, NodeError, NodeEvent};
use inim_wire::contact::b64url_encode;
use inim_wire::read::{D_TAG_READ, READ_ID, Read};
use support::*;

/// Everybody tells everybody.
fn all_tell(net: &mut SimNet, who: &[&str]) {
    for w in who {
        net.call(w, |n, now| n.set_read_receipts(true, now))
            .expect("policy");
    }
}

fn state(net: &mut SimNet, who: &str, g: &[u8], id: &str, at: &str) -> DeliveryState {
    let npub = net.npub(at);
    net.n(who)
        .deliveries(g, id)
        .expect("deliveries")
        .into_iter()
        .find(|d| d.npub == npub)
        .map(|d| d.state)
        .expect("a recipient")
}

fn read(net: &mut SimNet, who: &str, g: &[u8], id: &str) -> u64 {
    net.call(who, |n, now| n.mark_read(g, id, now))
        .expect("mark_read")
}

fn unread(net: &mut SimNet, who: &str, g: &[u8]) -> usize {
    net.n(who).unread(g).expect("unread").len()
}

/// What the events of `who` say of `id` at `at`, in order.
fn told(net: &SimNet, events: &[NodeEvent], id: &str, at: &str) -> Vec<DeliveryState> {
    let npub = net.npub(at);
    events
        .iter()
        .filter_map(|e| match e {
            NodeEvent::Delivery {
                app_event_id,
                npub: n,
                state,
                ..
            } if app_event_id == id && *n == npub => Some(*state),
            _ => None,
        })
        .collect()
}

/// The receipts among the rows of `who` in `g`.
fn receipts(net: &mut SimNet, who: &str, g: &[u8]) -> usize {
    rows(net, who, g)
        .iter()
        .filter(|r| r.kind == INIM_APP_KIND)
        .filter_map(|r| MarmotAppEvent::decode(&r.payload).ok())
        .filter(|e| e.first_tag_value("d") == Some(D_TAG_READ))
        .count()
}

fn whole(net: &SimNet) {
    assert_eq!(net.check_events(), Vec::<String>::new());
    assert!(net.refusals.is_empty(), "E8 {:?}", net.refusals);
}

/// RC1 (AC-P5-D04).
#[test]
fn rc1_read() {
    let mut net = SimNet::new(&["alice", "bob"], 1_001).expect("net");
    let g = found(&mut net, "alice", &["bob"], &[]);
    all_tell(&mut net, &["alice", "bob"]);
    let ids: Vec<String> = (0..3)
        .map(|i| say_now(&mut net, "alice", &g, &format!("a{i}")))
        .collect();
    net.run_for(10_000).expect("run");
    // (what one says oneself is not unread)
    say_now(&mut net, "bob", &g, "mine");
    assert_eq!(unread(&mut net, "bob", &g), 3);
    let _ = net.events("bob");
    assert_eq!(read(&mut net, "bob", &g, &ids[1]), 2);
    net.run_for(2_000).expect("run");
    let evs = net.events("alice");
    for (id, s) in ids.iter().zip([
        DeliveryState::Read,
        DeliveryState::Read,
        DeliveryState::Delivered,
    ]) {
        assert_eq!(state(&mut net, "alice", &g, id, "bob"), s);
        let want = match s {
            DeliveryState::Read => vec![DeliveryState::Delivered, DeliveryState::Read],
            _ => vec![DeliveryState::Delivered],
        };
        assert_eq!(told(&net, &evs, id, "bob"), want);
    }
    // again, and one that was read before: nothing new
    assert_eq!(read(&mut net, "bob", &g, &ids[1]), 0);
    assert_eq!(read(&mut net, "bob", &g, &ids[0]), 0);
    let i = net.idx("bob");
    net.restart(i).expect("restart");
    net.run_for(60_000).expect("run");
    assert_eq!(unread(&mut net, "bob", &g), 1);
    assert_eq!(receipts(&mut net, "alice", &g), 1);
    // nothing to read appeared anywhere
    assert_eq!(texts(&mut net, "alice", &g).len(), 1);
    let new = net.events("bob");
    assert!(
        !new.iter().any(|e| matches!(e, NodeEvent::Message { .. })),
        "{new:?}"
    );
    assert!(matches!(
        net.call("bob", |n, now| n.mark_read(&g, &"0".repeat(64), now)),
        Err(NodeError::Refused("no_such_message"))
    ));
    whole(&net);
    report(
        "RC1 the second of three texts is read: the first two are `read` at their author within 2 s, told once each after `delivered`; one stays unread, also after a start; nothing appears in the conversation",
    );
}

/// RC2: nobody is told unless both say so, and nothing of before.
#[test]
fn rc2_off_until_said() {
    let mut net = SimNet::new(&["alice", "bob"], 1_002).expect("net");
    let g = found(&mut net, "alice", &["bob"], &[]);
    let write = |net: &mut SimNet, tag: &str| -> Vec<String> {
        let ids = (0..20)
            .map(|i| say_now(net, "alice", &g, &format!("{tag}{i}")))
            .collect();
        net.run_for(60_000).expect("run");
        ids
    };
    let all = |net: &mut SimNet, ids: &[String], s: DeliveryState| {
        for id in ids {
            assert_eq!(state(net, "alice", &g, id, "bob"), s, "{id}");
        }
    };
    let first = write(&mut net, "off");
    let sent = net.log.len();
    assert_eq!(read(&mut net, "bob", &g, &first[19]), 20);
    net.run_for(60_000).expect("run");
    assert_eq!(net.log.len(), sent, "not one datagram");
    all(&mut net, &first, DeliveryState::Delivered);
    // only the reader
    all_tell(&mut net, &["bob"]);
    let second = write(&mut net, "reader");
    read(&mut net, "bob", &g, &second[19]);
    net.run_for(60_000).expect("run");
    all(&mut net, &second, DeliveryState::Delivered);
    assert!(net.n("alice").stat("read_not_wanted") > 0);
    // only the author
    net.call("bob", |n, now| n.set_read_receipts(false, now))
        .expect("policy");
    all_tell(&mut net, &["alice"]);
    let third = write(&mut net, "author");
    let sent = net.log.len();
    read(&mut net, "bob", &g, &third[19]);
    net.run_for(60_000).expect("run");
    assert_eq!(net.log.len(), sent, "not one datagram");
    all(&mut net, &third, DeliveryState::Delivered);
    // both: from now on
    all_tell(&mut net, &["bob"]);
    let fourth = write(&mut net, "both");
    read(&mut net, "bob", &g, &fourth[19]);
    net.run_for(60_000).expect("run");
    all(&mut net, &fourth, DeliveryState::Read);
    for old in [&first, &second, &third] {
        all(&mut net, old, DeliveryState::Delivered);
    }
    // read, and switched off before the first receipt was answered: no more
    let fifth: Vec<String> = (0..400)
        .map(|i| say_now(&mut net, "alice", &g, &format!("many{i}")))
        .collect();
    net.run_for(120_000).expect("run");
    let n = receipts(&mut net, "bob", &g);
    read(&mut net, "bob", &g, &fifth[399]);
    // (and on again: what was read before that is not told either)
    for on in [false, true] {
        net.call("bob", |n, now| n.set_read_receipts(on, now))
            .expect("policy");
    }
    net.run_for(60_000).expect("run");
    assert_eq!(receipts(&mut net, "bob", &g), n + 1);
    whole(&net);
    report(
        "RC2 nobody said anything: 20 texts read, no datagram more; only the reader or only the author tells: the author is told nothing; both: what is read from then on is `read`, what was read before stays `delivered`; switched off, no receipt follows the one on its way",
    );
}

/// RC3: for one contact otherwise than for all.
#[test]
fn rc3_for_one_contact() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 1_003).expect("net");
    let gb = found(&mut net, "alice", &["bob"], &[]);
    let gc = found(&mut net, "alice", &["carol"], &[]);
    all_tell(&mut net, &["bob", "carol"]);
    let (nb, nc) = (net.npub("bob"), net.npub("carol"));
    // (for all, for Bob, for Carol) → (Bob is told, Carol is told)
    let cases = [
        ((false, Some(true), None), (true, false)),
        ((true, None, Some(false)), (true, false)),
        ((true, Some(false), None), (false, true)),
        ((true, None, None), (true, true)),
        ((false, None, None), (false, false)),
    ];
    for (k, ((all, b, c), (tb, tc))) in cases.into_iter().enumerate() {
        net.call("alice", |n, now| {
            n.set_read_receipts(all, now)?;
            n.set_read_receipts_for(&nb, b, now)?;
            n.set_read_receipts_for(&nc, c, now)
        })
        .expect("policy");
        for (who, g, told) in [("bob", &gb, tb), ("carol", &gc, tc)] {
            // she reads what they write, and they read what she writes
            let hers = say_now(&mut net, "alice", g, &format!("to {who} {k}"));
            let theirs = say_now(&mut net, who, g, &format!("from {who} {k}"));
            net.run_for(10_000).expect("run");
            read(&mut net, "alice", g, &theirs);
            read(&mut net, who, g, &hers);
            net.run_for(10_000).expect("run");
            let want = if told {
                DeliveryState::Read
            } else {
                DeliveryState::Delivered
            };
            assert_eq!(state(&mut net, who, g, &theirs, "alice"), want, "{who} {k}");
            assert_eq!(state(&mut net, "alice", g, &hers, who), want, "{who} {k}");
        }
    }
    let (all, but) = net.n("alice").read_receipts().expect("policy");
    assert!(!all && but.is_empty());
    whole(&net);
    report(
        "RC3 off for all but one, on for all but one, as for all: exactly those are told, and only from them is it taken",
    );
}

/// RC4: one on its way at a time.
#[test]
fn rc4_one_at_a_time() {
    let mut net = SimNet::unpaired(&["alice", "bob"], 1_004).expect("net");
    let opts = InviteOptions {
        lifetime_s: 600,
        auto_accept: true,
        name: None,
    };
    let (_, uri) = net
        .call("alice", |n, now| n.create_invitation(&opts, now))
        .expect("invitation");
    net.call("bob", |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use_invitation");
    assert!(run_until(&mut net, 600_000, |n| one_contact(
        n, "alice", "bob"
    ) && rotated(
        n, "alice", "bob"
    )));
    let g = groups_with(&mut net, "alice", "bob").remove(0);
    all_tell(&mut net, &["alice", "bob"]);
    let write = |net: &mut SimNet, tag: &str| -> Vec<String> {
        let ids = (0..300)
            .map(|i| say_now(net, "alice", &g, &format!("{tag}{i}")))
            .collect();
        net.run_for(300_000).expect("run");
        assert_eq!(unread(net, "bob", &g), 300);
        ids
    };
    let ids = write(&mut net, "a");
    for id in &ids {
        read(&mut net, "bob", &g, id);
        net.run_for(10).expect("run");
    }
    net.run_for(5_000).expect("run");
    let n = receipts(&mut net, "bob", &g);
    assert!(n <= 8, "{n} receipts");
    for id in &ids {
        assert_eq!(state(&mut net, "alice", &g, id, "bob"), DeliveryState::Read);
    }
    let ids = write(&mut net, "b");
    let i = net.idx("alice");
    net.crash(i);
    for id in &ids {
        read(&mut net, "bob", &g, id);
        net.run_for(1_000).expect("run");
    }
    net.run_for(3_600_000).expect("run");
    assert_eq!(receipts(&mut net, "bob", &g), n + 1, "one waits");
    net.start(i).expect("start");
    let back = net.now;
    let ok = run_until(&mut net, 60_000, |net| {
        ids.iter()
            .all(|id| state(net, "alice", &g, id, "bob") == DeliveryState::Read)
    });
    assert!(ok);
    let m = receipts(&mut net, "bob", &g) - n;
    assert!(m <= 3, "{m} receipts");
    let took = net.now - back;
    whole(&net);
    report(&format!(
        "RC4 300 texts read 10 ms apart: {n} receipts; 300 read while the author is away: one waits, and {:.1} s after her return all are `read`, with {m}",
        took as f64 / 1000.0
    ));
}

/// RC5: a group: the author alone is told.
#[test]
fn rc5_in_a_group() {
    let who = ["alice", "bob", "carol", "dave", "erin", "frank"];
    let mut net = SimNet::new(&who, 1_005).expect("net");
    let g = found(&mut net, "alice", &who[1..], &[]);
    // Erin has no conversation with her, Frank reads nothing
    let of = |net: &mut SimNet, w: &str| found(net, "alice", &[w], &[]);
    let own: Vec<(&str, Vec<u8>)> = ["bob", "carol", "dave", "frank"]
        .into_iter()
        .map(|w| (w, of(&mut net, w)))
        .collect();
    all_tell(&mut net, &who);
    let ids: Vec<String> = (0..10)
        .map(|i| say_now(&mut net, "alice", &g, &format!("a{i}")))
        .collect();
    net.run_for(120_000).expect("run");
    let since = net.log.len();
    for w in ["bob", "carol", "dave", "erin"] {
        assert_eq!(read(&mut net, w, &g, &ids[9]), 10);
    }
    net.run_for(60_000).expect("run");
    for id in &ids {
        for (w, s) in [
            ("bob", DeliveryState::Read),
            ("carol", DeliveryState::Read),
            ("dave", DeliveryState::Read),
            ("erin", DeliveryState::Delivered),
            ("frank", DeliveryState::Delivered),
        ] {
            assert_eq!(state(&mut net, "alice", &g, id, w), s, "{w}");
        }
    }
    for w in who {
        assert_eq!(receipts(&mut net, w, &g), 0, "{w}: none in the group");
    }
    for (w, c) in &own {
        let n = usize::from(*w != "frank");
        assert_eq!(receipts(&mut net, "alice", c), n, "{w}");
    }
    // whom something was sent
    let events: Vec<(usize, Option<usize>)> = net.log[since..]
        .iter()
        .filter(|s| {
            inim_wire::Frame::decode(&s.bytes).is_ok_and(|f| f.t == inim_wire::FrameType::Event)
        })
        .map(|s| (s.from, s.to))
        .collect();
    assert_eq!(events, [(1, Some(0)), (2, Some(0)), (3, Some(0))]);
    whole(&net);
    report(
        "RC5 ten texts in a group of six, read by four: `read` at the three that have a conversation with the author, by one datagram from each to her; nobody else gets one, and none of the group's epoch is a receipt",
    );
}

/// RC6: whoever dies, whenever.
#[test]
fn rc6_crashes() {
    let points = [
        ("bob", CrashPoint::ReadBeforeReceipt),
        ("bob", CrashPoint::ReceiptAfterStored),
        ("bob", CrashPoint::AfterSendBeforeFreeze),
        ("bob", CrashPoint::AfterFreezeBeforeTransmit),
        ("alice", CrashPoint::AfterIngestBeforeStored),
        ("alice", CrashPoint::AfterIngestBeforeAck),
        ("bob", CrashPoint::AfterDeliveredBeforeConfirm),
    ];
    for (k, (who, point)) in points.into_iter().enumerate() {
        let mut net = SimNet::new(&["alice", "bob"], 1_060 + k as u64).expect("net");
        let g = found(&mut net, "alice", &["bob"], &[]);
        all_tell(&mut net, &["alice", "bob"]);
        let ids: Vec<String> = (0..300)
            .map(|i| say_now(&mut net, "alice", &g, &format!("a{i}")))
            .collect();
        net.run_for(300_000).expect("run");
        let i = net.idx(who);
        net.n(who).arm_crash(point);
        let r = net.call("bob", |n, now| n.mark_read(&g, &ids[299], now));
        assert!(
            r.is_ok() || matches!(r, Err(NodeError::Crashed(_))),
            "{point:?}: {r:?}"
        );
        assert!(
            run_until(&mut net, 30_000, |n| !n.is_up(i)),
            "{point:?} was not met"
        );
        net.run_for(5_000).expect("run");
        net.start(i).expect("start");
        net.run_for(120_000).expect("run");
        assert_eq!(unread(&mut net, "bob", &g), 0);
        let evs = net.events("alice");
        for id in &ids {
            assert_eq!(
                told(&net, &evs, id, "bob"),
                [DeliveryState::Delivered, DeliveryState::Read],
                "{point:?}"
            );
        }
        whole(&net);
    }
    report(
        "RC6 the reader dies before a receipt was made, after it was stored, before and after it was encrypted, and at the answer; the author with it in her engine and before her `ACK`: 300 texts are `read`, told once each",
    );
}

/// RC7: what nobody may say changes nothing.
#[test]
fn rc7_said_wrongly() {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 1_007).expect("net");
    let ab = found(&mut net, "alice", &["bob"], &[]);
    let ac = found(&mut net, "alice", &["carol"], &[]);
    let g = found(&mut net, "alice", &["bob", "carol"], &[]);
    all_tell(&mut net, &["alice", "bob", "carol"]);
    let to_bob = say_now(&mut net, "alice", &ab, "to bob");
    let to_carol = say_now(&mut net, "alice", &ac, "to carol");
    let to_all = say_now(&mut net, "alice", &g, "to all");
    let bobs = say_now(&mut net, "bob", &ab, "bob's");
    net.run_for(30_000).expect("run");
    let first = |id: &str| -> [u8; READ_ID] {
        hex::decode(&id[..2 * READ_ID])
            .expect("hex")
            .try_into()
            .expect("8")
    };
    let content = |group: Option<&[u8]>, id: &str| {
        Read {
            group: group.map(<[u8]>::to_vec),
            ids: vec![first(id)],
        }
        .to_content()
        .expect("content")
    };
    let tell = |net: &mut SimNet, who: &str, conv: &[u8], body: String| {
        let ev = MarmotAppEvent::new(
            hex::encode(net.npub(who)),
            net.now / 1000,
            INIM_APP_KIND,
            vec![vec!["d".into(), D_TAG_READ.into()]],
            body,
        );
        net.call(who, |n, now| n.send_app_event(conv, &ev, now))
            .expect("send");
        net.run_for(5_000).expect("run");
    };
    let mut m = inim_cbor::Map::new();
    m.insert("v".into(), inim_cbor::Value::Uint(2));
    m.insert("m".into(), inim_cbor::Value::Bytes(vec![1; 8]));
    let later = b64url_encode(&inim_cbor::encode(&inim_cbor::Value::Map(m)).expect("cbor"));
    let mut m = inim_cbor::Map::new();
    m.insert("v".into(), inim_cbor::Value::Uint(1));
    m.insert("m".into(), inim_cbor::Value::Bytes(vec![1; 8 * 257]));
    let long = b64url_encode(&inim_cbor::encode(&inim_cbor::Value::Map(m)).expect("cbor"));
    let wrong: Vec<(&str, &str, Vec<u8>, String, &'static str)> = vec![
        (
            "his own",
            "bob",
            ab.clone(),
            content(None, &bobs),
            "read_of_none",
        ),
        (
            "not for him",
            "bob",
            ab.clone(),
            content(Some(&ac), &to_carol),
            "read_of_none",
        ),
        (
            "of another group",
            "bob",
            ab.clone(),
            content(None, &to_all),
            "read_of_none",
        ),
        (
            "of no group",
            "bob",
            ab.clone(),
            content(Some(&[5; 16]), &to_bob),
            "read_of_none",
        ),
        (
            "in a group",
            "bob",
            g.clone(),
            content(None, &to_all),
            "read_elsewhere",
        ),
        (
            "in a group",
            "bob",
            g.clone(),
            content(Some(&ab), &to_bob),
            "read_elsewhere",
        ),
        (
            "a later version",
            "bob",
            ab.clone(),
            later,
            "read_later_version",
        ),
        ("257 ids", "bob", ab.clone(), long, "read_malformed"),
        (
            "no CBOR",
            "bob",
            ab.clone(),
            "AAAA".into(),
            "read_malformed",
        ),
        (
            "no base64",
            "bob",
            ab.clone(),
            "\u{1f4d6}".into(),
            "read_malformed",
        ),
    ];
    for (what, who, conv, body, count) in wrong {
        let before = net.n("alice").stat(count);
        tell(&mut net, who, &conv, body);
        assert_eq!(net.n("alice").stat(count), before + 1, "{what}");
    }
    let still = |net: &mut SimNet| {
        assert_eq!(
            state(net, "alice", &ab, &to_bob, "bob"),
            DeliveryState::Delivered
        );
        assert_eq!(
            state(net, "alice", &ac, &to_carol, "carol"),
            DeliveryState::Delivered
        );
        for w in ["bob", "carol"] {
            assert_eq!(
                state(net, "alice", &g, &to_all, w),
                DeliveryState::Delivered
            );
        }
    };
    still(&mut net);
    // and one that is right is taken
    tell(&mut net, "bob", &ab, content(Some(&g), &to_all));
    assert_eq!(
        state(&mut net, "alice", &g, &to_all, "bob"),
        DeliveryState::Read
    );
    assert_eq!(
        state(&mut net, "alice", &g, &to_all, "carol"),
        DeliveryState::Delivered
    );
    whole(&net);
    report(
        "RC7 a receipt for his own message, for one that did not go to him, of another group or of none, one said in a group, of a later version, of 257 ids, no CBOR, no base64: each counted, nothing changes; one that is right is taken",
    );
}

/// RC8: the receipt comes before the `ACK`.
#[test]
fn rc8_before_the_ack() {
    let mut net = SimNet::new(&["alice", "bob"], 1_008).expect("net");
    let g = found(&mut net, "alice", &["bob"], &[]);
    all_tell(&mut net, &["alice", "bob"]);
    net.run_for(30_000).expect("run");
    // Bob's `ACK`s are lost, his messages are not
    net.drop_filter = Some(Box::new(|s| {
        s.from == 1
            && inim_wire::Frame::decode(&s.bytes).is_ok_and(|f| f.t == inim_wire::FrameType::Ack)
    }));
    let id = say_now(&mut net, "alice", &g, "hello");
    net.run_for(1_000).expect("run");
    assert_eq!(
        state(&mut net, "alice", &g, &id, "bob"),
        DeliveryState::Sent
    );
    read(&mut net, "bob", &g, &id);
    net.run_for(1_000).expect("run");
    assert_eq!(
        state(&mut net, "alice", &g, &id, "bob"),
        DeliveryState::Read
    );
    let evs = net.events("alice");
    assert_eq!(
        told(&net, &evs, &id, "bob"),
        [DeliveryState::Delivered, DeliveryState::Read]
    );
    let since = net.log.len();
    net.run_for(300_000).expect("run");
    let again = frames(&net, "alice", "bob", since)
        .iter()
        .filter(|(_, f)| f.t == inim_wire::FrameType::Event)
        .count();
    assert_eq!(again, 0, "the text is not sent again");
    net.drop_filter = None;
    net.run_for(60_000).expect("run");
    assert_eq!(texts(&mut net, "bob", &g).len(), 1);
    whole(&net);
    report(
        "RC8 every `ACK` of a text is lost and its receipt arrives: `delivered`, then `read`, told once each, and the text is not sent again",
    );
}

/// RC9: old receipts are forgotten.
#[test]
fn rc9_forgotten() {
    const DAY: u64 = 86_400_000;
    let mut net = SimNet::new(&["alice", "bob"], 1_009).expect("net");
    let g = found(&mut net, "alice", &["bob"], &[]);
    all_tell(&mut net, &["alice", "bob"]);
    let mut ids = Vec::new();
    for i in 0..5 {
        let id = say_now(&mut net, "alice", &g, &format!("a{i}"));
        net.run_for(5_000).expect("run");
        read(&mut net, "bob", &g, &id);
        net.run_for(5_000).expect("run");
        ids.push(id);
    }
    assert_eq!(receipts(&mut net, "bob", &g), 5);
    net.run_for(50 * DAY).expect("run");
    say_now(&mut net, "alice", &g, "still here");
    net.run_for(3_600_000).expect("run");
    assert_eq!(receipts(&mut net, "bob", &g), 5);
    net.run_for(7 * DAY).expect("run");
    // the minute's upkeep runs while something is on its way
    for i in 0..3 {
        say_now(&mut net, "alice", &g, &format!("b{i}"));
        say_now(&mut net, "bob", &g, &format!("b{i}"));
        net.run_for(1_200_000).expect("run");
    }
    for w in ["alice", "bob"] {
        assert_eq!(receipts(&mut net, w, &g), 0, "{w}");
    }
    for id in &ids {
        assert_eq!(state(&mut net, "alice", &g, id, "bob"), DeliveryState::Read);
    }
    assert_eq!(texts(&mut net, "bob", &g).len(), 9);
    assert_eq!(texts(&mut net, "alice", &g).len(), 3);
    whole(&net);
    report(
        "RC9 57 days later the receipts are gone at both, what they said is known, and texts go on",
    );
}

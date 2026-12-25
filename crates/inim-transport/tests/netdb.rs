//! A8, A9, E10 and E11 of ADR-025 without a router (Phase 4 WP3 patch 7):
//! rows NB1 … NB9 of docs/plans/p4-test-matrix.md. The transport is the
//! real one; behind its socket sits `fake_router`. The clock is the test's
//! ([`clock`]), so the limits are the product's own.

mod fake_router;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use fake_router::{Act, FakeRouter, key_of};
use inim_els::record::{SlotDay, seal};
use inim_els::{LEASESET_LEN, OsRandom};
use inim_i2cp::control::NETDB_TIMEOUT;
use inim_transport::netdb::{PARALLEL, WAIT};
use inim_transport::{Config, Output, Transport};
use inim_transport_api::{
    Action, DestKeys, FloodfillKind, NETDB_PAYLOAD, NetdbAction, NetdbCopy, NetdbEvent, Role,
};
use inim_wire::request_box::slot_seeds;
use tokio::time::Instant;
use zeroize::Zeroizing;

const DAY: u32 = 20_811;
const I2PD: FloodfillKind = FloodfillKind::I2pd;

fn sock() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!("inim-nb-{}-{n}.sock", std::process::id()))
}

/// 50 ms for every twenty looks at the sockets: about 200 times faster than
/// a real clock, and nothing that needs no waiting takes as much as a second.
/// (Tokio's own jump to the next timer does not see what lies in a socket.)
async fn clock() {
    loop {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        tokio::time::advance(Duration::from_millis(50)).await;
    }
}

fn transport(control: &std::path::Path) -> Transport {
    tokio::spawn(clock());
    Transport::spawn(Config {
        i2cp: control.with_extension("none"),
        control: control.to_owned(),
        session_options: BTreeMap::new(),
    })
}

fn seeds() -> [[u8; 32]; 8] {
    slot_seeds(&[7; 32])
}

fn payload(b: u8) -> Vec<u8> {
    (0..NETDB_PAYLOAD).map(|i| b ^ (i % 251) as u8).collect()
}

fn publish(token: u64, slot: usize, published: u32) -> NetdbAction {
    NetdbAction::Publish {
        token,
        seed: seeds()[slot],
        published,
        expires: u16::MAX,
        payload: payload(token as u8),
        kind: I2PD,
        floodfills: 4,
    }
}

fn fetch(token: u64, slots: &[usize]) -> NetdbAction {
    NetdbAction::Fetch {
        token,
        seeds: slots.iter().map(|i| seeds()[*i]).collect(),
        day: DAY,
        kind: I2PD,
        floodfills: 3,
    }
}

/// `n` answers, with the time each took from now.
async fn answers(t: &mut Transport, n: usize) -> Vec<(Duration, NetdbEvent)> {
    let from = Instant::now();
    let mut v = Vec::new();
    while v.len() < n {
        let e = tokio::time::timeout(Duration::from_secs(600), t.next_output())
            .await
            .expect("an answer in ten minutes");
        match e {
            Some(Output::Netdb(e)) => v.push((from.elapsed(), e)),
            other => panic!("{other:?}"),
        }
    }
    v
}

/// Nothing more comes, however long one waits.
async fn no_more(t: &mut Transport) {
    let r = tokio::time::timeout(Duration::from_secs(300), t.next_output()).await;
    assert!(r.is_err(), "one answer too many: {r:?}");
}

/// (slot, copies, asked, none) of an E11.
fn e11(e: &NetdbEvent) -> (u8, &[NetdbCopy], u8, u8) {
    match e {
        NetdbEvent::Fetched {
            slot,
            day: DAY,
            copies,
            asked,
            answered_none,
            ..
        } => (*slot, copies, *asked, *answered_none),
        other => panic!("{other:?}"),
    }
}

fn is_zero(e: &NetdbEvent) -> bool {
    match e {
        NetdbEvent::Published { sent, .. } => *sent == 0,
        NetdbEvent::Fetched {
            copies,
            asked,
            answered_none,
            ..
        } => copies.is_empty() && (*asked, *answered_none) == (0, 0),
    }
}

/// NB1: what A8 hands to the router, and E10.
#[tokio::test(start_paused = true)]
async fn nb1_publish() {
    let p = sock();
    let r = FakeRouter::start(&p);
    let mut t = transport(&p);
    let at = DAY * 86_400 + 23 * 3_600;
    t.apply_netdb(vec![publish(5, 2, at)]);
    let got = answers(&mut t, 1).await;
    assert_eq!(got[0].1, NetdbEvent::Published { token: 5, sent: 2 });
    let ops = r.ops();
    assert_eq!(ops.len(), 1);
    let o = &ops[0];
    assert_eq!(
        (o.name.as_str(), o.kind.as_str(), o.floodfills),
        ("netdb.put", "i2pd", 4)
    );
    assert_eq!(o.record.len(), LEASESET_LEN, "as every INIM LeaseSet");
    let k = SlotDay::new(&seeds()[2], DAY).expect("day");
    assert_eq!(key_of(&o.record), k.store_hash());
    let rec = k.open(&o.record).expect("signed with the day's key");
    assert_eq!((rec.published, rec.expires), (at, u16::MAX));
    assert!(rec.payload == payload(5));
    // the kind reaches the router, and the day of the key is `published`'s
    let mut java = publish(6, 2, at + 3_600);
    if let NetdbAction::Publish { kind, .. } = &mut java {
        *kind = FloodfillKind::Java;
    }
    t.apply_netdb(vec![java]);
    answers(&mut t, 1).await;
    let o = &r.ops()[1];
    assert_eq!(o.kind, "java");
    let next = SlotDay::new(&seeds()[2], DAY + 1).expect("day");
    assert_eq!(o.keys, [next.store_hash()]);
    assert_eq!(
        t.stats().into_iter().collect::<Vec<_>>(),
        [("netdb_done", 2), ("netdb_put", 2), ("netdb_sent", 4)]
    );
    no_more(&mut t).await;
}

/// NB2: A9 asks for the slots of the day; one E11 per seed, with every copy
/// that opens and no other.
#[tokio::test(start_paused = true)]
async fn nb2_fetch() {
    let p = sock();
    let r = FakeRouter::start(&p);
    let mut t = transport(&p);
    let at = DAY * 86_400 + 60;
    t.apply_netdb(vec![publish(1, 3, at)]);
    answers(&mut t, 1).await;
    let put = |slot: usize, day: u32, at: u32, body: &[u8]| {
        let k = SlotDay::new(&seeds()[slot], DAY).expect("day").store_hash();
        let (rec, _) =
            seal(&seeds()[slot], day * 86_400 + at, 600, body, &mut OsRandom).expect("seal");
        (k, rec)
    };
    // slot 3: a second copy, and one whose signature is wrong
    let (k, other) = put(3, DAY, 61, &payload(9));
    r.add("i2pd", k, other.clone());
    let mut bad = other;
    bad[200] ^= 1;
    r.add("i2pd", k, bad);
    // slot 5: somebody's payload of another length; slot 6: a record under a
    // key of another day, and rubbish
    let (k, short) = put(5, DAY, 62, b"short");
    r.add("i2pd", k, short);
    let (k, foreign) = put(6, DAY + 1, 0, &payload(1));
    r.add("i2pd", k, foreign);
    r.add("i2pd", k, vec![0; 500]);

    t.apply_netdb(vec![fetch(77, &[0, 3, 5, 6])]);
    let got = answers(&mut t, 4).await;
    assert!(got.iter().all(|(_, e)| e.token() == 77));
    // as they came: the fake answers for the last key first
    let order: Vec<u8> = got.iter().map(|(_, e)| e11(e).0).collect();
    assert_eq!(order, [3, 2, 1, 0]);
    let of = |slot: u8| {
        let e = got.iter().find(|(_, e)| e11(e).0 == slot).expect("slot");
        let (_, c, asked, none) = e11(&e.1);
        (c.to_vec(), asked, none)
    };
    assert_eq!(of(0), (vec![], 2, 2));
    let (copies, asked, none) = of(1);
    assert_eq!((copies.len(), asked, none), (2, 2, 0));
    assert_eq!((copies[0].published, copies[1].published), (at, at + 1));
    assert!(copies[0].payload == payload(1) && copies[1].payload == payload(9));
    let (copies, ..) = of(2);
    assert_eq!(
        copies[0].payload, b"short",
        "its length is the node's matter"
    );
    assert_eq!(of(3), (vec![], 2, 0), "neither a copy nor none");
    let o = &r.ops()[1];
    assert_eq!(
        (o.name.as_str(), o.day, o.kind.as_str(), o.floodfills),
        ("netdb.get", u64::from(DAY), "i2pd", 3)
    );
    let want: Vec<[u8; 32]> = [0, 3, 5, 6]
        .iter()
        .map(|i| SlotDay::new(&seeds()[*i], DAY).expect("day").store_hash())
        .collect();
    assert_eq!(o.keys, want, "in the order of the seeds");
    let s = t.stats();
    assert_eq!((s["netdb_copies"], s["netdb_copies_not_opened"]), (3, 3));
    no_more(&mut t).await;
}

/// NB3: whatever the router answers, or does not, every seed has one E11 and
/// every record one E10; what was answered stays.
#[tokio::test(start_paused = true)]
async fn nb3_every_end() {
    let p = sock();
    let r = FakeRouter::start(&p);
    let mut t = transport(&p);
    t.apply_netdb(vec![publish(1, 7, DAY * 86_400)]);
    answers(&mut t, 1).await;
    // (what the router does, answers with numbers, the time it takes, the
    // counter)
    let all = NETDB_TIMEOUT;
    let now = Duration::ZERO;
    let cases = [
        (Act::Do, 8, now, "netdb_done"),
        (Act::End("no_tunnels"), 0, now, "netdb_no_tunnels"),
        (Act::End("no_floodfills"), 0, now, "netdb_no_floodfills"),
        (Act::End("timeout"), 0, now, "netdb_timeout"),
        (Act::End("busy"), 0, now, "netdb_busy"),
        (Act::End("later_word"), 0, now, "netdb_other_end"),
        (Act::Refuse("stopped"), 0, now, "netdb_refused"),
        (Act::Refuse("unknown_op"), 0, now, "netdb_refused"),
        (Act::BreakAfter(0), 0, now, "netdb_lost"),
        (Act::BreakAfter(3), 3, now, "netdb_lost"),
        (Act::GarbageAfter(5), 5, now, "netdb_lost"),
        (Act::Muddle, 7, now, "netdb_done"),
        (Act::Silence, 0, all, "netdb_lost"),
    ];
    for (i, (act, real, takes, name)) in cases.iter().enumerate() {
        let before = t.stats().get(name).copied().unwrap_or(0);
        let token = 100 + i as u64;
        r.script([act.clone()]);
        t.apply_netdb(vec![fetch(token, &[0, 1, 2, 3, 4, 5, 6, 7])]);
        let got = answers(&mut t, 8).await;
        let mut slots: Vec<u8> = got.iter().map(|(_, e)| e11(e).0).collect();
        slots.sort_unstable();
        assert_eq!(slots, [0, 1, 2, 3, 4, 5, 6, 7], "{act:?}");
        let n = got.iter().filter(|(_, e)| !is_zero(e)).count();
        assert_eq!(n, *real, "{act:?}");
        // slot 7 is the first the fake answers for: its copy came through
        if *real > 0 && *act != Act::Muddle {
            let (_, e) = &got[0];
            assert_eq!((e11(e).0, e11(e).1.len()), (7, 1), "{act:?}");
        }
        let last = got.last().expect("eight").0;
        assert!(
            last >= *takes && last <= *takes + Duration::from_secs(1),
            "{act:?}: {last:?}"
        );
        assert_eq!(t.stats()[name], before + 1, "{act:?}");
    }
    for act in [
        Act::End("no_floodfills"),
        Act::Refuse("bad_args"),
        Act::BreakAfter(0),
        Act::Silence,
    ] {
        r.script([act.clone()]);
        t.apply_netdb(vec![publish(9, 0, DAY * 86_400)]);
        let got = answers(&mut t, 1).await;
        assert_eq!(
            got[0].1,
            NetdbEvent::Published { token: 9, sent: 0 },
            "{act:?}"
        );
    }
    no_more(&mut t).await;
}

/// NB4: no router: the action waits for one, and is answered with zeros when
/// none comes.
#[tokio::test(start_paused = true)]
async fn nb4_no_router() {
    let p = sock();
    let mut t = transport(&p);
    t.apply_netdb(vec![fetch(1, &[0, 1]), publish(2, 0, DAY * 86_400)]);
    let got = answers(&mut t, 3).await;
    for (at, e) in &got {
        assert!(is_zero(e), "{e:?}");
        assert!(
            *at <= WAIT && *at >= WAIT - Duration::from_secs(2),
            "{at:?}"
        );
    }
    assert_eq!(t.stats()["netdb_no_router"], 2);
    // it comes back after ten seconds: carried out
    t.apply_netdb(vec![publish(3, 0, DAY * 86_400)]);
    tokio::time::sleep(Duration::from_secs(10)).await;
    let r = FakeRouter::start(&p);
    let got = answers(&mut t, 1).await;
    assert_eq!(got[0].1, NetdbEvent::Published { token: 3, sent: 2 });
    assert!(got[0].0 <= Duration::from_secs(1), "{:?}", got[0].0);
    // and goes in the middle of an operation: at once
    r.script([Act::Silence]);
    t.apply_netdb(vec![fetch(4, &[0])]);
    tokio::time::sleep(Duration::from_secs(3)).await;
    drop(r);
    let got = answers(&mut t, 1).await;
    assert!(is_zero(&got[0].1) && got[0].0 <= Duration::from_secs(1));
    // a socket nobody accepts on
    let _deaf = std::os::unix::net::UnixListener::bind(&p).expect("bind");
    t.apply_netdb(vec![fetch(5, &[0])]);
    let got = answers(&mut t, 1).await;
    assert!(is_zero(&got[0].1) && got[0].0 <= WAIT);
    let _ = std::fs::remove_file(&p);
    no_more(&mut t).await;
}

/// NB5: more actions than the router runs at once: in order, never more
/// than eight, and every answer before the node gives up on it.
#[tokio::test(start_paused = true)]
async fn nb5_many_at_once() {
    let node_waits = Duration::from_millis(inim_node::keeper::ANSWER_MS);
    assert!(WAIT + NETDB_TIMEOUT + Duration::from_secs(3) < node_waits);
    let p = sock();
    let r = FakeRouter::start(&p);
    let mut t = transport(&p);
    // each takes 10 s: three rounds of eight begin (at 0, 10 and 20 s)
    r.delay(Duration::from_secs(10));
    t.apply_netdb((0..30).map(|i| fetch(i, &[0, 1])).collect());
    let got = answers(&mut t, 60).await;
    assert_eq!(r.most.load(Ordering::SeqCst), PARALLEL);
    let real: Vec<u64> = got
        .iter()
        .filter(|(_, e)| !is_zero(e))
        .map(|(_, e)| e.token())
        .collect();
    let mut first: Vec<u64> = real.clone();
    first.sort_unstable();
    first.dedup();
    assert_eq!(first, (0..24).collect::<Vec<_>>(), "the first 24, in order");
    assert_eq!(real.len(), 48);
    for (at, e) in got.iter().filter(|(_, e)| is_zero(e)) {
        assert!(e.token() >= 24);
        assert!(
            *at >= WAIT && *at <= WAIT + Duration::from_secs(1),
            "{at:?}"
        );
    }
    assert_eq!(t.stats()["netdb_not_begun"], 6);
    // the worst there is: begun at the last moment, never answered
    r.delay(Duration::from_millis(23_900));
    r.script(vec![Act::Do; 8]);
    r.script(vec![Act::Silence; 8]);
    t.apply_netdb((100..116).map(|i| fetch(i, &[0])).collect());
    let got = answers(&mut t, 16).await;
    assert_eq!(got.iter().filter(|(_, e)| is_zero(e)).count(), 8);
    let last = got.last().expect("16").0;
    assert!(
        last > Duration::from_secs(80) && last < node_waits,
        "{last:?}"
    );
    no_more(&mut t).await;
}

/// NB6: one that takes long holds up no other.
#[tokio::test(start_paused = true)]
async fn nb6_side_by_side() {
    let p = sock();
    let r = FakeRouter::start(&p);
    let mut t = transport(&p);
    r.script([Act::Silence]);
    t.apply_netdb(vec![fetch(1, &[0])]);
    tokio::time::sleep(Duration::from_millis(100)).await;
    t.apply_netdb(vec![fetch(2, &[0]), publish(3, 0, DAY * 86_400)]);
    let got = answers(&mut t, 3).await;
    let tokens: Vec<u64> = got.iter().map(|(_, e)| e.token()).collect();
    assert_eq!(tokens[2], 1);
    assert!(got[1].0 < Duration::from_secs(1) && got[2].0 > Duration::from_secs(60));
}

/// NB7: what the router would refuse, or what would make a record of another
/// length, never leaves the transport; it is answered with zeros at once.
#[tokio::test(start_paused = true)]
async fn nb7_not_well_formed() {
    let p = sock();
    let r = FakeRouter::start(&p);
    let mut t = transport(&p);
    let put = |len: usize, n: u8| match publish(1, 0, DAY * 86_400) {
        NetdbAction::Publish {
            token,
            seed,
            published,
            expires,
            kind,
            ..
        } => NetdbAction::Publish {
            token,
            seed,
            published,
            expires,
            payload: vec![0; len],
            kind,
            floodfills: n,
        },
        other => other,
    };
    let get = |seeds: Vec<[u8; 32]>, day: u32, floodfills: u8| NetdbAction::Fetch {
        token: 2,
        seeds,
        day,
        kind: I2PD,
        floodfills,
    };
    let nine: Vec<[u8; 32]> = (0..9).map(|i| [i; 32]).collect();
    let bad = vec![
        (put(NETDB_PAYLOAD - 1, 4), 1),
        (put(NETDB_PAYLOAD + 1, 4), 1),
        (put(NETDB_PAYLOAD, 0), 1),
        (put(NETDB_PAYLOAD, 9), 1),
        (get(nine, DAY, 3), 9),
        (get(vec![[1; 32], [2; 32], [1; 32]], DAY, 3), 3),
        (get(vec![[1; 32]], u32::MAX / 86_400 + 1, 3), 1),
        (get(vec![[1; 32]], DAY, 0), 1),
        (get(vec![[1; 32]], DAY, 9), 1),
        (get(vec![], DAY, 3), 0),
    ];
    let n = bad.len() as u64;
    for (a, answers_due) in bad {
        let text = format!("{a:?}");
        t.apply_netdb(vec![a]);
        let got = answers(&mut t, answers_due).await;
        assert!(
            got.iter().all(|(at, e)| is_zero(e) && at.is_zero()),
            "{text}"
        );
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(t.stats()["netdb_bad_action"], n);
    assert!(r.ops().is_empty());
    // the last day there is, and the most there may be, are carried out
    t.apply_netdb(vec![
        get(seeds().to_vec(), u32::MAX / 86_400, 8),
        put(NETDB_PAYLOAD, 8),
    ]);
    answers(&mut t, 9).await;
    assert_eq!(r.ops().len(), 2);
    no_more(&mut t).await;
}

/// NB8: the node's end dropped: what is under way ends with it. A
/// Destination and the box do not disturb each other.
#[tokio::test(start_paused = true)]
async fn nb8_the_end() {
    let p = sock();
    let r = FakeRouter::start(&p);
    let t = transport(&p);
    r.script(vec![Act::Silence; 3]);
    // a Destination whose router has no I2CP: it goes on trying
    t.apply(vec![Action::OpenDestination {
        id: 1,
        role: Role::Lane { n: 1 },
        keys: DestKeys {
            seed: Zeroizing::new([1; 32]),
            crypto: Zeroizing::new([2; 32]),
            padding: [3; 32],
            ls_keys: vec![inim_transport_api::SecretEncKey {
                enc_type: 4,
                key: Zeroizing::new([4; 32]),
            }],
        },
    }]);
    t.apply_netdb((0..3).map(|i| fetch(i, &[0])).collect());
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(r.ops().len(), 3);
    assert_eq!(r.open.load(Ordering::SeqCst), 3);
    drop(t);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(r.open.load(Ordering::SeqCst), 0, "every connection closed");
}

/// NB9: nothing the transport shows says whose box was looked at.
#[tokio::test(start_paused = true)]
async fn nb9_nothing_shown() {
    let p = sock();
    let _r = FakeRouter::start(&p);
    let mut t = transport(&p);
    let actions = vec![publish(1, 0, DAY * 86_400), fetch(2, &[0, 1])];
    let mut shown = format!("{actions:?}");
    t.apply_netdb(actions);
    let got = answers(&mut t, 3).await;
    shown += &format!("{got:?} {t:?} {:?}", t.stats());
    let k = SlotDay::new(&seeds()[0], DAY).expect("day");
    shown += &format!("{k:?}");
    for secret in [seeds()[0], k.store_hash()] {
        let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        let list = format!("{}, {}, {}", secret[0], secret[1], secret[2]);
        assert!(
            !shown.contains(&hex[..12]) && !shown.contains(&list),
            "{shown}"
        );
    }
}

/// NB10: who gets an E10 finds its end among the counters already. On several
/// threads, as in `inimd`; the reader is quicker than the counter now and then
/// if the event goes first (run 51779817470).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nb10_counted_before_told() {
    let p = sock();
    let r = FakeRouter::start(&p);
    let mut t = transport(&p);
    for i in 1..=500 {
        r.script([Act::End("no_floodfills")]);
        t.apply_netdb(vec![publish(i, 0, DAY * 86_400)]);
        assert_eq!(answers(&mut t, 1).await.len(), 1);
        assert_eq!(t.stats()["netdb_no_floodfills"], i);
    }
}

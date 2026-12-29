//! E-13, the node's part: the keys of the stream plane. Rows NK2 … NK14 of
//! docs/plans/e13-node.md §4 (NK1 is with the rules, `stream_keys/tests.rs`).
mod support;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_node::db::{Direction, InboxRow, OfferPolicy};
use inim_node::profile::INIM_APP_KIND;
use inim_node::sim::{Partition, SimNet};
use inim_node::{CrashPoint, InviteOptions, NodeError, NodeEvent, Npub};
use inim_stream::{Budget, End, Event, Places, Plane, PublicKey, Settings, StreamKey};
use inim_transport_api::{Action, ActionKind, StreamRefusal, StreamState};
use inim_wire::stream::{D_TAG_STREAM_KEY, MAX_NUMBER, StreamKeyMsg};
use support::*;

const SEC: u64 = 1_000;
const MIN: u64 = 60 * SEC;
const HOUR: u64 = 60 * MIN;
const DAY: u64 = 24 * HOUR;

const UP: Option<StreamState> = Some(StreamState::Connected);

// ------------------------------------------------------------- helpers

/// Nodes with streams, but for those of `without`.
fn network(names: &[&str], without: &[&str], seed: u64) -> SimNet {
    let mut net = SimNet::unpaired(names, seed).expect("net");
    for n in names {
        if !without.contains(n) {
            switch(&mut net, n, true);
        }
    }
    net
}

/// Starts `who` again, with streams or without.
fn switch(net: &mut SimNet, who: &str, on: bool) {
    let i = net.idx(who);
    net.nodes[i].opts.streams = on;
    net.restart(i).expect("restart");
}

/// Contacts by an invitation of `a`; their conversation.
fn befriend(net: &mut SimNet, a: &str, b: &str) -> Vec<u8> {
    let o = InviteOptions {
        lifetime_s: 600,
        auto_accept: true,
        name: None,
    };
    let (_, uri) = net
        .call(a, |n, now| n.create_invitation(&o, now))
        .expect("create_invitation");
    let before = conversation(net, a, b);
    net.call(b, |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use_invitation");
    assert!(
        run_until(net, 10 * MIN, |n| {
            let now = conversation(n, a, b);
            now.is_some() && now != before
        }),
        "{}",
        say_why(net, "no conversation", a, b)
    );
    conversation(net, a, b).expect("one")
}

fn conversation(net: &mut SimNet, a: &str, b: &str) -> Option<Vec<u8>> {
    let (na, nb) = (net.npub(a), net.npub(b));
    let one = net.n(a).conversation_with(&nb).expect("conversation");
    let other = net.n(b).conversation_with(&na).expect("conversation");
    one.filter(|g| other.as_ref() == Some(g))
}

/// The messages with a stream key that `who` wrote in `g`, the oldest first.
fn said(net: &mut SimNet, who: &str, g: &[u8]) -> Vec<StreamKeyMsg> {
    rows(net, who, g)
        .iter()
        .filter(|r| r.kind == INIM_APP_KIND && r.direction == Direction::Out)
        .filter_map(|r| MarmotAppEvent::decode(&r.payload).ok())
        .filter(|e| e.first_tag_value("d") == Some(D_TAG_STREAM_KEY))
        .map(|e| StreamKeyMsg::from_content(&e.content).expect("content"))
        .collect()
}

/// `who` says `k` in `g`, whatever its rules are.
fn say_key(net: &mut SimNet, who: &str, g: &[u8], k: StreamKeyMsg) {
    let author = hex::encode(net.npub(who));
    net.call(who, |n, now| {
        let ev = MarmotAppEvent::new(
            author,
            now / 1000,
            INIM_APP_KIND,
            vec![vec!["d".into(), D_TAG_STREAM_KEY.into()]],
            k.to_content().expect("content"),
        );
        n.send_app_event(g, &ev, now)
    })
    .expect("send_app_event");
}

/// My public key for `other` and its key for me, as `who` handed them to its
/// transport (A10) and did not take back (A11).
fn handed(net: &mut SimNet, who: &str, other: &str) -> Option<([u8; 32], [u8; 32])> {
    let i = net.idx(other);
    let hashes: BTreeSet<_> = net.nodes[i].sessions.values().map(|s| s.hash).collect();
    let i = net.idx(who);
    let of = (net.nodes[i].sessions.values())
        .flat_map(|s| &s.streams)
        .find(|(h, _)| hashes.contains(*h))?;
    let me = StreamKey::from_seed(*of.1.0).expect("seed").public();
    Some((me.0, of.1.1))
}

/// Streams work between the two: each holds the key the other one uses.
fn fits(net: &mut SimNet, a: &str, b: &str) -> bool {
    match (handed(net, a, b), handed(net, b, a)) {
        (Some((ma, ta)), Some((mb, tb))) => ma == tb && mb == ta,
        _ => false,
    }
}

/// The profile of `who` as it is now, and as it was put back.
fn copy(net: &SimNet, who: &str) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let o = &net.nodes[net.idx(who)].opts;
    [&o.inim_db, &o.engine_db]
        .into_iter()
        .flat_map(|p| [p.clone(), p.with_extension("db-wal")])
        .map(|p| (p.clone(), std::fs::read(&p).ok()))
        .collect()
}

fn put_back(net: &mut SimNet, who: &str, files: &[(PathBuf, Option<Vec<u8>>)]) {
    let i = net.idx(who);
    if net.is_up(i) {
        net.crash(i);
    }
    // (that takes longer than a minute)
    net.run_for(2 * MIN).expect("run");
    for (p, b) in files {
        let _ = std::fs::remove_file(p);
        let _ = std::fs::remove_file(p.with_extension("db-shm"));
        if let Some(b) = b {
            std::fs::write(p, b).expect("write");
        }
    }
    net.is_an_old_copy(who);
    net.start(i).expect("start");
}

fn both_say(net: &mut SimNet, a: &str, b: &str, g: &[u8]) -> usize {
    said(net, a, g).len() + said(net, b, g).len()
}

// ---------------------------------------------------------------- rows

/// NK2: two who have just met.
#[test]
fn nk2_just_met() {
    let mut worst = (0, 0);
    for seed in 0..12 {
        let mut net = network(&["alice", "bob"], &[], 13_020 + seed);
        net.faults.base_delay_ms = 20;
        net.faults.jitter_ms = 3_000;
        let g = befriend(&mut net, "alice", "bob");
        let t0 = net.now;
        assert!(
            run_until(&mut net, MIN, |n| fits(n, "alice", "bob")),
            "{seed}"
        );
        let s = (net.now - t0) / SEC;
        assert_eq!(net.try_stream("alice", "bob"), UP);
        assert_eq!(net.try_stream("bob", "alice"), UP);
        net.run_for(2 * DAY).expect("run");
        let n = both_say(&mut net, "alice", "bob", &g);
        assert!((2..=3).contains(&n), "{n} messages");
        worst = (worst.0.max(s), worst.1.max(n));
        assert!(fits(&mut net, "alice", "bob"));
        for (w, o) in [("alice", "bob"), ("bob", "alice")] {
            let p = net.npub(o);
            assert_eq!(net.n(w).stream_state(&p), UP, "{w}");
        }
        g0(&net, "nk2");
    }
    report(&format!(
        "NK2 two who have just met, 12 times: each has the key the other uses after {} s at most, by {} messages at most; two days later not one more",
        worst.0, worst.1
    ));
}

/// NK3: a contact whose node knows nothing of streams, and learns of them.
#[test]
fn nk3_a_node_without() {
    let mut net = network(&["alice", "bob"], &["bob"], 13_030);
    let g = befriend(&mut net, "alice", "bob");
    // he is there every day, and says no `HELLO`: she has heard him
    for d in 0..30 {
        for h in 0..4 {
            say_now(&mut net, "bob", &g, &format!("{d} {h}"));
            net.run_for(DAY / 4).expect("run");
        }
    }
    // (old ones are forgotten, so the counter)
    let hers = |net: &mut SimNet| net.n("alice").stat("stream_key_said");
    let n = hers(&mut net);
    assert!((30..=36).contains(&n), "{n}");
    assert_eq!(said(&mut net, "bob", &g).len(), 0);
    assert_eq!(handed(&mut net, "bob", "alice"), None);
    assert_eq!(net.try_stream("alice", "bob"), None);
    // a start of his: his `HELLO` names no streams
    switch(&mut net, "bob", false);
    net.run_for(MIN).expect("run");
    let n = hers(&mut net);
    for d in 0..30 {
        say_now(&mut net, "bob", &g, &format!("without {d}"));
        net.run_for(DAY).expect("run");
    }
    assert_eq!(hers(&mut net), n, "not one more");
    // nor can one be wanted: it would never come
    let bob = net.npub("bob");
    let r = net.call("alice", |n, now| n.want_stream(&bob, now));
    assert!(
        matches!(r, Err(NodeError::Refused("no_streams_there"))),
        "{r:?}"
    );
    assert_eq!(hers(&mut net), n);
    // another build of his
    switch(&mut net, "bob", true);
    let t0 = net.now;
    assert!(run_until(&mut net, MIN, |n| fits(n, "alice", "bob")));
    let s = (net.now - t0) / SEC;
    assert_eq!(net.try_stream("alice", "bob"), UP);
    let there = net.call("alice", |n, now| n.want_stream(&bob, now));
    assert!(there.expect("want"));
    g0(&net, "nk3");
    report(&format!(
        "NK3 a contact without streams: {n} messages in 30 days (after 1, 2, 4 … 24 h), none once its `HELLO` was heard; it learns of them, and they work after {s} s, the other one untouched"
    ));
}

/// Alice's contacts Bob and Carol know each other from a group of hers alone.
/// Bob may change it, too.
fn meet_in_a_group(net: &mut SimNet) -> Vec<u8> {
    for o in ["bob", "carol"] {
        befriend(net, "alice", o);
    }
    for o in ["bob", "carol"] {
        net.call(o, |n, now| n.set_offer_policy(OfferPolicy::Auto, now))
            .expect("policy");
    }
    let m: Vec<Npub> = ["bob", "carol"].iter().map(|x| net.npub(x)).collect();
    let _ = net.events("alice");
    net.call("alice", |n, now| n.create_group("three", &m, &m[..1], now))
        .expect("create_group");
    let mut g = None;
    assert!(run_until(net, 10 * MIN, |n| {
        g = g.take().or_else(|| {
            n.events("alice").into_iter().find_map(|e| match e {
                NodeEvent::GroupCreated { group, .. } => Some(group),
                _ => None,
            })
        });
        g.is_some() && lane(n, "bob", "carol") && lane(n, "carol", "bob")
    }));
    g.expect("group")
}

/// Whether `who` can write to `other` on a lane of its own.
fn lane(net: &mut SimNet, who: &str, other: &str) -> bool {
    let o = net.npub(other);
    net.n(who).lane_of(&o).is_some()
}

/// NK4: two who know each other from a group.
#[test]
fn nk4_in_a_group() {
    let mut net = network(&["alice", "bob", "carol"], &[], 13_040);
    let g = meet_in_a_group(&mut net);
    for d in 0..5 {
        say_now(&mut net, "bob", &g, &format!("{d}"));
        net.run_for(DAY).expect("run");
    }
    for w in ["alice", "bob", "carol"] {
        assert_eq!(said(&mut net, w, &g).len(), 0, "{w} says nothing unasked");
    }
    assert!(fits(&mut net, "alice", "bob") && fits(&mut net, "alice", "carol"));
    assert_eq!(handed(&mut net, "bob", "carol"), None);
    // Bob wants a file of hers
    let carol = net.npub("carol");
    let there = net.call("bob", |n, now| n.want_stream(&carol, now));
    assert!(!there.expect("want"));
    let t0 = net.now;
    assert!(run_until(&mut net, MIN, |n| fits(n, "bob", "carol")));
    let s = (net.now - t0) / SEC;
    assert_eq!(net.try_stream("bob", "carol"), UP);
    let there = net.call("bob", |n, now| n.want_stream(&carol, now));
    assert!(there.expect("want"));
    net.run_for(DAY).expect("run");
    for (w, o) in [("bob", "carol"), ("carol", "bob")] {
        let k = said(&mut net, w, &g);
        assert_eq!(k.len(), 1, "{w}");
        assert_eq!(k[0].to, Some(net.npub(o)));
    }
    // Alice saw both, and has nothing of it
    let ai = net.idx("alice");
    let hers: usize = (net.nodes[ai].sessions.values())
        .map(|s| s.streams.len())
        .sum();
    assert_eq!(hers, 2, "her two contacts");
    assert_eq!(net.n("alice").stat("stream_key_taken"), 2);
    // said to nobody: it counts for nobody
    let k = StreamKeyMsg {
        key: [5; 32],
        number: MAX_NUMBER,
        holds: 0,
        to: None,
    };
    say_key(&mut net, "alice", &g, k);
    net.run_for(MIN).expect("run");
    for w in ["bob", "carol"] {
        assert_eq!(net.n(w).stat("stream_key_for_nobody"), 1, "{w}");
    }
    // nor does what is for somebody else, however it came as far as that
    let row = InboxRow {
        group_id: g.clone(),
        app_event_id: hex::encode([3; 32]),
        author: net.npub("alice"),
        d_tag: D_TAG_STREAM_KEY.into(),
        content: StreamKeyMsg {
            to: Some(carol),
            ..k
        }
        .to_content()
        .expect("content"),
    };
    net.n("bob").db().inbox_put(&row, 1).expect("inbox");
    say_now(&mut net, "alice", &g, "a word");
    net.run_for(MIN).expect("run");
    assert_eq!(net.n("bob").stat("stream_key_for_nobody"), 2);
    assert!(fits(&mut net, "alice", "bob") && fits(&mut net, "bob", "carol"));
    // who is no contact of mine cannot be wanted
    let nobody = [7u8; 32];
    let r = net.call("bob", |n, now| n.want_stream(&nobody, now));
    assert!(
        matches!(r, Err(NodeError::Refused("not_a_contact"))),
        "{r:?}"
    );
    g0(&net, "nk4");
    report(&format!(
        "NK4 two members who are no contacts otherwise: in five days nobody says a key in the group; one wants a stream: a message each, and it works after {s} s; the third one has no key of it"
    ));
}

/// NK5: a copy of the profile comes back.
#[test]
fn nk5_an_old_copy() {
    let mut line = Vec::new();
    for (seed, late) in [(13_050, false), (13_051, true)] {
        let mut net = network(&["alice", "bob"], &["alice", "bob"], seed);
        let g = befriend(&mut net, "alice", "bob");
        say_now(&mut net, "bob", &g, "met");
        net.run_for(HOUR).expect("run");
        let before_all = copy(&net, "alice");
        // hers is said, and he has none yet
        switch(&mut net, "alice", true);
        say_now(&mut net, "bob", &g, "a word");
        net.run_for(2 * HOUR).expect("run");
        assert_eq!(said(&mut net, "alice", &g).len(), 1);
        let before_his = copy(&net, "alice");
        switch(&mut net, "bob", true);
        assert!(run_until(&mut net, 5 * MIN, |n| fits(n, "alice", "bob")));
        net.run_for(2 * HOUR).expect("run");
        let with_both = copy(&net, "alice");

        for (what, files) in [
            ("from before hers", &before_all),
            ("with an older one of hers", &with_both),
            ("from before his", &before_his),
        ] {
            let n0 = both_say(&mut net, "alice", "bob", &g);
            put_back(&mut net, "alice", files);
            let t0 = net.now;
            if late {
                // whoever tries, and when, does not matter
                net.run_for(20 * MIN).expect("run");
            }
            let mut tries = 0;
            let ok = run_until(&mut net, HOUR, |n| {
                if fits(n, "alice", "bob") {
                    return true;
                }
                if n.now >= t0 + tries * 5 * MIN {
                    tries += 1;
                    n.try_stream("bob", "alice");
                }
                false
            });
            assert!(ok, "{seed} {what}");
            let s = (net.now - t0) / SEC;
            assert_eq!(net.try_stream("alice", "bob"), UP, "{what}");
            net.run_for(5 * HOUR).expect("run");
            assert!(fits(&mut net, "alice", "bob"), "{what}: and it stays so");
            // (her own messages since are not in her copy: his part, and hers
            // from here on)
            let n = both_say(&mut net, "alice", "bob", &g).abs_diff(n0);
            assert!(n <= 5, "{what}: {n} messages");
            if !late {
                assert!(s <= 10 * 60, "{what}: {s} s");
                line.push(format!("{what} {s} s"));
            }
            say_now(&mut net, "bob", &g, what);
            net.run_for(MIN).expect("run");
        }
        assert!(net.n("alice").stat("stream_key_no_number") == 0);
    }
    report(&format!(
        "NK5 Alice's profile comes back from a backup: streams work again after: {}",
        line.join(", ")
    ));
}

/// NK6: how often a refusal makes a node say its key.
#[test]
fn nk6_refused_again_and_again() {
    let mut net = network(&["alice", "bob"], &[], 13_060);
    let g = befriend(&mut net, "alice", "bob");
    assert!(run_until(&mut net, MIN, |n| fits(n, "alice", "bob")));
    net.run_for(HOUR).expect("run");
    let (ai, bob) = (net.idx("alice"), net.npub("bob"));
    let n0 = said(&mut net, "alice", &g).len();
    let (id, hash) = {
        let (id, s) = (net.nodes[ai].sessions.iter())
            .find(|(_, s)| !s.streams.is_empty())
            .expect("her lane");
        (*id, *s.streams.keys().next().expect("him"))
    };
    let refuse = |net: &mut SimNet, why: StreamRefusal| {
        for _ in 0..100 {
            net.tell_stream(ai, id, hash, StreamState::Refused(why));
            net.run_for(30 * SEC).expect("run");
        }
    };
    for why in [
        StreamRefusal::Version,
        StreamRefusal::NoAnswer,
        StreamRefusal::Full,
        StreamRefusal::Fault,
    ] {
        refuse(&mut net, why);
        assert_eq!(
            net.n("alice").stream_state(&bob),
            Some(StreamState::Refused(why))
        );
    }
    assert_eq!(
        said(&mut net, "alice", &g).len(),
        n0,
        "not for another reason"
    );
    let t0 = net.now;
    refuse(&mut net, StreamRefusal::Key);
    assert!(net.now < t0 + HOUR);
    assert_eq!(said(&mut net, "alice", &g).len(), n0 + 1, "one at once");
    net.run_until(t0 + HOUR + MIN).expect("run");
    assert_eq!(
        said(&mut net, "alice", &g).len(),
        n0 + 2,
        "one when the hour is over"
    );
    net.run_for(DAY).expect("run");
    assert_eq!(said(&mut net, "alice", &g).len(), n0 + 2);
    // it was the same key all the time
    let keys: BTreeSet<_> = said(&mut net, "alice", &g).iter().map(|k| k.key).collect();
    assert_eq!(keys.len(), 1);
    report(
        "NK6 100 refusals for the key in 50 minutes: one message at once and one when the hour is over; 400 for other reasons: none",
    );
}

/// NK7: a contact that says anything whatever.
#[test]
fn nk7_a_contact_that_lies() {
    let mut net = network(&["alice", "bob", "carol"], &[], 13_070);
    let g = befriend(&mut net, "alice", "bob");
    let c = befriend(&mut net, "alice", "carol");
    assert!(run_until(&mut net, MIN, |n| fits(n, "alice", "bob")
        && fits(n, "alice", "carol")));
    net.run_for(HOUR).expect("run");
    let (na, nc) = (
        said(&mut net, "alice", &g).len(),
        said(&mut net, "alice", &c).len(),
    );
    let with_carol = handed(&mut net, "alice", "carol");
    let t0 = net.now;
    let numbers = [
        0,
        1,
        2,
        t0 - DAY,
        t0,
        t0 + DAY,
        MAX_NUMBER / 2,
        MAX_NUMBER - 1,
        MAX_NUMBER,
    ];
    for k in 0..100usize {
        let (s, h) = (numbers[k % 8 + 1], numbers[k * 5 % 9]);
        let key = [k as u8 + 1; 32];
        say_key(
            &mut net,
            "bob",
            &g,
            StreamKeyMsg {
                key,
                number: s,
                holds: h,
                to: None,
            },
        );
        // what is no key at all, and what is for somebody else
        if k % 10 == 0 {
            let to = Some(net.npub("carol"));
            say_key(
                &mut net,
                "bob",
                &g,
                StreamKeyMsg {
                    key,
                    number: MAX_NUMBER,
                    holds: 0,
                    to,
                },
            );
        }
        net.run_for(3 * MIN).expect("run");
        if k % 7 == 0 {
            net.try_stream("bob", "alice");
        }
    }
    net.run_for(HOUR).expect("run");
    let hours = (net.now - t0).div_ceil(HOUR) as usize;
    let n = said(&mut net, "alice", &g).len() - na;
    assert!(n <= 2 * hours, "{n} in {hours} h");
    assert!(net.n("alice").stat("stream_key_no_number") > 0);
    assert_eq!(net.refusals.len(), 0);
    // nothing changed for the others
    assert_eq!(said(&mut net, "alice", &c).len(), nc);
    assert_eq!(handed(&mut net, "alice", "carol"), with_carol);
    assert_eq!(net.try_stream("alice", "carol"), UP);
    talk(&mut net, "alice", "bob", "still there");
    // he behaves: with the last number there is he can say one more, for
    // another key with the same number counts
    let seed = [9u8; 32];
    let mine = StreamKey::from_seed(seed).expect("seed").public().0;
    say_key(
        &mut net,
        "bob",
        &g,
        StreamKeyMsg {
            key: mine,
            number: MAX_NUMBER,
            holds: 0,
            to: None,
        },
    );
    net.run_for(2 * HOUR).expect("run");
    assert_eq!(handed(&mut net, "alice", "bob").expect("A10").1, mine);
    g0(&net, "nk7");
    report(&format!(
        "NK7 a contact says 100 keys in 5 hours, with every number there is as its own and as mine: {n} answers in {hours} h, nothing changes for another contact, and texts go on"
    ));
}

/// NK8: the access ends, and begins again.
#[test]
fn nk8_revoked_and_added_again() {
    let mut net = network(&["alice", "bob"], &[], 13_080);
    let g = befriend(&mut net, "alice", "bob");
    assert!(run_until(&mut net, MIN, |n| fits(n, "alice", "bob")));
    let first = handed(&mut net, "alice", "bob").expect("A10");
    let (ai, bob) = (net.idx("alice"), net.npub("bob"));
    let a0 = net.actions.len();
    net.call("alice", |n, now| n.revoke_contact(&bob, now))
        .expect("revoke");
    let kinds: Vec<ActionKind> = net.actions[a0..]
        .iter()
        .filter(|a| a.node == ai && a.kind != ActionKind::A7)
        .map(|a| a.kind)
        .collect();
    use ActionKind::{A3, A4, A6, A11};
    assert_eq!(kinds, [A11, A4, A6, A3]);
    assert_eq!(handed(&mut net, "alice", "bob"), None);
    assert_eq!(net.n("alice").stream_state(&bob), None);
    assert!(!net.n("alice").knows_stream_key_for_test(&bob).expect("row"));
    // a key of his that comes late counts for nothing
    let late = |net: &mut SimNet, id: u8| {
        let content = StreamKeyMsg {
            key: [4; 32],
            number: MAX_NUMBER,
            holds: 0,
            to: None,
        };
        let row = InboxRow {
            group_id: g.clone(),
            app_event_id: hex::encode([id; 32]),
            author: bob,
            d_tag: D_TAG_STREAM_KEY.into(),
            content: content.to_content().expect("content"),
        };
        net.n("alice").db().inbox_put(&row, 1).expect("inbox");
        net.restart(ai).expect("restart");
        net.run_for(MIN).expect("run");
    };
    late(&mut net, 1);
    assert_eq!(net.n("alice").stat("stream_key_taken"), 0);
    assert!(!net.n("alice").knows_stream_key_for_test(&bob).expect("row"));

    // the two add each other again
    let alice = net.npub("alice");
    net.call("bob", |n, now| n.revoke_contact(&alice, now))
        .expect("revoke");
    net.run_for(MIN).expect("run");
    let new = befriend(&mut net, "alice", "bob");
    assert_ne!(new, g);
    assert!(run_until(&mut net, MIN, |n| fits(n, "alice", "bob")));
    let second = handed(&mut net, "alice", "bob").expect("A10");
    assert!(first.0 != second.0 && first.1 != second.1, "new keys");
    late(&mut net, 2);
    assert_eq!(net.n("alice").stat("stream_key_of_before"), 1);
    assert!(fits(&mut net, "alice", "bob"));
    assert_eq!(handed(&mut net, "alice", "bob"), Some(second));
    assert!(net.refusals.is_empty(), "{:?}", net.refusals);
    report(
        "NK8 a revocation: A11, A4, A6, A3; nothing of the keys is left; added again both have new ones, and a key from the conversation of before changes nothing",
    );
}

/// NK9: when the transport is given the keys.
#[test]
fn nk9_the_transport() {
    use ActionKind::{A5, A6, A10, A11};
    let mut net = network(&["alice", "bob"], &[], 13_090);
    befriend(&mut net, "alice", "bob");
    assert!(run_until(&mut net, MIN, |n| fits(n, "alice", "bob")));
    net.run_for(HOUR).expect("run");
    let (ai, bi) = (net.idx("alice"), net.idx("bob"));
    let of = |net: &SimNet, i: usize, from: usize| -> Vec<(ActionKind, [u8; 32])> {
        net.actions[from..]
            .iter()
            .filter(|a| a.node == i && [A5, A6, A10, A11].contains(&a.kind))
            .map(|a| (a.kind, a.remote.expect("remote")))
            .collect()
    };
    let lane1 = |net: &SimNet, i: usize| {
        let id = net.nodes[i].lane1.expect("lane 1");
        net.nodes[i].sessions[&id].hash
    };
    // a start
    let a0 = net.actions.len();
    net.restart(ai).expect("restart");
    let him = lane1(&net, bi);
    assert_eq!(of(&net, ai, a0)[..2], [(A5, him), (A10, him)]);
    net.run_for(HOUR).expect("run");
    // the reset his `HELLO` brings takes no key away: his start is no end of a
    // connection
    let a0 = net.actions.len();
    net.restart(bi).expect("restart");
    net.run_for(HOUR).expect("run");
    let hers = of(&net, ai, a0);
    assert!(hers.contains(&(A6, him)), "a reset: {hers:?}");
    assert!(!hers.iter().any(|a| a.0 == A11), "{hers:?}");
    assert!(fits(&mut net, "alice", "bob"));
    // he moves to another address
    let a0 = net.actions.len();
    net.call("bob", |n, now| n.migrate_lane(1, now))
        .expect("migrate");
    assert!(run_until(&mut net, 5 * MIN, |n| fits(n, "alice", "bob")));
    let (old, new) = (him, lane1(&net, bi));
    assert_ne!(old, new);
    assert_eq!(
        of(&net, ai, a0)[..4],
        [(A11, old), (A6, old), (A5, new), (A10, new)]
    );
    assert_eq!(net.try_stream("alice", "bob"), UP);
    assert!(net.refusals.is_empty(), "{:?}", net.refusals);
    report(
        "NK9 A10 comes after A5 at a start and after a move, A11 for the old address before A6; a contact that starts anew keeps its keys",
    );
}

/// NK10: whoever dies, whenever.
#[test]
fn nk10_crashes() {
    let points = [
        CrashPoint::StreamKeyAfterStored,
        CrashPoint::StreamKeyAfterTaken,
        CrashPoint::AfterSendBeforeFreeze,
        CrashPoint::AfterFreezeBeforeTransmit,
        CrashPoint::AfterIngestBeforeStored,
        CrashPoint::AfterIngestBeforeAck,
        CrashPoint::AfterDeliveredBeforeConfirm,
    ];
    for (k, point) in points.into_iter().enumerate() {
        for who in ["alice", "bob"] {
            let mut net = network(&["alice", "bob"], &["alice", "bob"], 13_100 + k as u64);
            let g = befriend(&mut net, "alice", "bob");
            net.run_for(HOUR).expect("run");
            switch(&mut net, "alice", true);
            switch(&mut net, "bob", true);
            let i = net.idx(who);
            net.n(who).arm_crash(point);
            assert!(
                run_until(&mut net, 10 * MIN, |n| !n.is_up(i)),
                "{who} {point:?} was not met"
            );
            net.run_for(5 * SEC).expect("run");
            net.start(i).expect("start");
            assert!(
                run_until(&mut net, 5 * MIN, |n| fits(n, "alice", "bob")),
                "{who} {point:?}"
            );
            net.run_for(DAY).expect("run");
            for w in ["alice", "bob"] {
                let keys: BTreeSet<_> = said(&mut net, w, &g).iter().map(|k| k.key).collect();
                assert_eq!(keys.len(), 1, "{who} {point:?}: {w} has one key");
            }
            assert!(
                both_say(&mut net, "alice", "bob", &g) <= 4,
                "{who} {point:?}"
            );
            g0(&net, "nk10");
        }
    }
    report(
        "NK10 either dies at any of seven points: after the start both have the keys, and each has made one",
    );
}

/// NK11: a key said on a branch that lost.
#[test]
fn nk11_a_branch_that_lost() {
    let mut net = network(&["alice", "bob", "carol"], &[], 13_110);
    let g = meet_in_a_group(&mut net);
    net.run_for(HOUR).expect("run");
    let side: BTreeSet<usize> = [net.idx("bob")].into_iter().collect();
    let (carol, t0) = (net.npub("carol"), net.now);
    // Bob changes the group alone, and says his key there; the others change
    // it more often
    net.partitions.push(Partition {
        from_ms: t0,
        until_ms: t0 + 3 * MIN,
        side,
    });
    let rename = |net: &mut SimNet, who: &str, name: &str| {
        net.call(who, |n, now| n.rename(&g, name, now)).is_ok()
    };
    assert!(rename(&mut net, "bob", "loses"));
    net.run_for(10 * SEC).expect("run");
    net.call("bob", |n, now| n.want_stream(&carol, now))
        .expect("want");
    for k in 0..3 {
        net.run_for(20 * SEC).expect("run");
        assert!(rename(&mut net, "alice", &format!("wins {k}")));
    }
    net.run_until(t0 + 3 * MIN).expect("run");
    assert!(run_until(&mut net, 30 * MIN, |n| fits(n, "bob", "carol")));
    let s = (net.now - t0) / SEC - 180;
    assert_eq!(net.try_stream("bob", "carol"), UP);
    assert!(net.settle(2 * HOUR).expect("settle"));
    assert_snapshots_equal(&mut net, &["alice", "bob", "carol"], &g);
    report(&format!(
        "NK11 a key said while cut off, on a branch that lost: streams work {s} s after the two halves met"
    ));
}

/// NK12: the keys the nodes hand out, on the stream plane itself.
#[test]
fn nk12_on_the_plane() {
    let mut net = network(&["alice", "bob"], &["alice", "bob"], 13_120);
    let g = befriend(&mut net, "alice", "bob");
    net.run_for(HOUR).expect("run");
    let before = copy(&net, "alice");
    switch(&mut net, "alice", true);
    switch(&mut net, "bob", true);
    assert!(run_until(&mut net, 5 * MIN, |n| fits(n, "alice", "bob")));
    let ends = |net: &mut SimNet| -> [Vec<Event>; 2] {
        let start = Instant::now();
        let mut planes: Vec<Plane> = [("alice", "bob"), ("bob", "alice")]
            .into_iter()
            .map(|(w, o)| {
                let i = net.idx(w);
                let hash = {
                    let j = net.idx(o);
                    net.nodes[j]
                        .sessions
                        .values()
                        .map(|s| s.hash)
                        .collect::<BTreeSet<_>>()
                };
                let (seed, peer) = (net.nodes[i].sessions.values())
                    .flat_map(|s| &s.streams)
                    .find(|(h, _)| hash.contains(*h))
                    .map(|(_, k)| k.clone())
                    .expect("A10");
                let me = StreamKey::from_seed(*seed).expect("seed");
                let s = Settings::default();
                Plane::new(
                    &me,
                    &PublicKey(peer),
                    s,
                    Budget::new(384 << 10),
                    Places::new(4),
                    start,
                )
                .expect("plane")
            })
            .collect();
        planes[0].connect(start).expect("connect");
        let mut now = start;
        let mut got = [Vec::new(), Vec::new()];
        for _ in 0..200 {
            now += Duration::from_millis(50);
            for i in 0..2 {
                if planes[i].timeout().is_some_and(|t| t <= now) {
                    planes[i].on_timeout(now);
                }
                while let Some(d) = planes[i].transmit(now) {
                    planes[1 - i].receive(now, &d);
                }
                while let Some(e) = planes[i].poll() {
                    got[i].push(e);
                }
            }
        }
        got
    };
    let connected = |e: &Event| matches!(e, Event::Connected { .. });
    let refused = |e: &Event| {
        matches!(
            e,
            Event::Ended {
                end: End::KeyRefused,
                ..
            }
        )
    };
    let e = ends(&mut net);
    assert!(
        e[0].iter().any(connected) && e[1].iter().any(connected),
        "{e:?}"
    );

    // her copy of before: she makes another key. As long as he does not have it
    // they say so, and then they connect
    let bi = net.idx("bob");
    net.crash(bi);
    put_back(&mut net, "alice", &before);
    net.start(bi).expect("start");
    say_now(&mut net, "bob", &g, "back");
    let mut seen = false;
    assert!(run_until(&mut net, 10 * MIN, |n| {
        if !seen && handed(n, "alice", "bob").is_some() && !fits(n, "alice", "bob") {
            let e = ends(n);
            assert!(
                e[0].iter().any(refused) || e[1].iter().any(refused),
                "{e:?}"
            );
            seen = true;
        }
        fits(n, "alice", "bob")
    }));
    let e = ends(&mut net);
    assert!(
        e[0].iter().any(connected) && e[1].iter().any(connected),
        "{e:?}"
    );
    report(&format!(
        "NK12 two planes with the keys of A10 connect; after a copy came back they do again (in between refused for the key: {seen})"
    ));
}

/// NK13: nothing prints a key.
#[test]
fn nk13_no_secret_is_printed() {
    let mut net = network(&["alice", "bob"], &[], 13_130);
    befriend(&mut net, "alice", "bob");
    assert!(run_until(&mut net, MIN, |n| fits(n, "alice", "bob")));
    let ai = net.idx("alice");
    let (seed, peer) = (net.nodes[ai].sessions.values())
        .flat_map(|s| s.streams.values())
        .next()
        .cloned()
        .expect("A10");
    let mut all = String::new();
    net.restart(ai).expect("restart");
    all += &format!("{:?}", net.events("alice"));
    all += &format!("{:?}", net.n("alice").stats());
    let a = Action::SetStreamPeer {
        id: 3,
        remote: inim_transport_api::RemoteRef {
            signing: [1; 32],
            crypto: [2; 32],
            padding: [3; 32],
            statics: vec![],
        },
        own_seed: seed.clone(),
        peer_key: peer,
    };
    let shown = format!("{a:?}");
    assert_eq!(shown, "A10 SetStreamPeer { id: 3 }");
    all += &shown;
    for secret in [&seed[..], &peer[..]] {
        let (hex, list) = (hex::encode(secret), format!("{secret:?}"));
        assert!(!all.contains(&hex) && !all.contains(&list[1..list.len() - 1]));
    }
    report("NK13 neither A10 nor a counter nor an event shows a key");
}

/// NK14: nobody who is away has a key waiting.
#[test]
fn nk14_away() {
    let mut net = network(&["alice", "bob"], &["alice", "bob"], 13_140);
    let g = befriend(&mut net, "alice", "bob");
    net.run_for(HOUR).expect("run");
    let bi = net.idx("bob");
    net.crash(bi);
    // she learns of streams while he is away
    switch(&mut net, "alice", true);
    let since = net.log.len();
    net.run_for(MIN).expect("run");
    let hellos = net.log.len() - since;
    net.run_for(30 * DAY).expect("run");
    assert_eq!(
        said(&mut net, "alice", &g).len(),
        0,
        "nothing waits for him"
    );
    let after = net.log.len() - since;
    net.nodes[bi].opts.streams = true;
    net.start(bi).expect("start");
    let t0 = net.now;
    assert!(run_until(&mut net, MIN, |n| fits(n, "alice", "bob")));
    let s = (net.now - t0) / SEC;

    // he asks for her key twice within the hour: the second time it waits, and
    // he goes. It goes on waiting for him, and for no hour
    net.run_for(2 * HOUR).expect("run");
    let his = handed(&mut net, "bob", "alice").expect("A10").0;
    let ask = |net: &mut SimNet| {
        let k = StreamKeyMsg {
            key: his,
            number: said(net, "bob", &g)[0].number,
            holds: 0,
            to: None,
        };
        say_key(net, "bob", &g, k);
        net.run_for(5 * MIN).expect("run");
    };
    let n = said(&mut net, "alice", &g).len();
    ask(&mut net);
    ask(&mut net);
    assert_eq!(said(&mut net, "alice", &g).len(), n + 1);
    net.crash(bi);
    let ai = net.idx("alice");
    net.restart(ai).expect("restart");
    net.run_for(DAY).expect("run");
    assert_eq!(said(&mut net, "alice", &g).len(), n + 1, "he is not there");
    net.start(bi).expect("start");
    net.run_for(MIN).expect("run");
    assert_eq!(said(&mut net, "alice", &g).len(), n + 2);
    g0(&net, "nk14");
    report(&format!(
        "NK14 a contact is away for 30 days: no key waits for it ({after} datagrams, {hellos} of them in the first minute); it is back, and streams work after {s} s"
    ));
}

/// NK15: a member known from a group alone offers anew, with another key and
/// at another address: his copy from before his offer came back.
#[test]
fn nk15_offered_anew() {
    use ActionKind::{A5, A6, A10, A11};
    let mut net = network(&["alice", "bob", "carol"], &[], 13_150);
    net.set_lane_keys("bob", 1).expect("lane keys");
    net.set_lane_idle("bob", 60).expect("lane idle");
    let policy = |net: &mut SimNet, who: &str, p: OfferPolicy| {
        net.call(who, |n, now| n.set_offer_policy(p, now))
            .expect("policy");
    };
    for (o, p) in [("bob", OfferPolicy::Never), ("carol", OfferPolicy::Auto)] {
        befriend(&mut net, "alice", o);
        policy(&mut net, o, p);
    }
    let (bob, carol) = (net.npub("bob"), net.npub("carol"));
    net.call("alice", |n, now| {
        n.create_group("three", &[bob, carol], &[bob], now)
    })
    .expect("create_group");
    net.run_for(MIN).expect("run");
    // in the group, and he has offered nobody anything
    let before = copy(&net, "bob");
    policy(&mut net, "bob", OfferPolicy::Auto);
    assert!(run_until(&mut net, HOUR, |n| {
        lane(n, "bob", "carol") && lane(n, "carol", "bob")
    }));
    net.call("carol", |n, now| n.want_stream(&bob, now))
        .expect("want");
    assert!(run_until(&mut net, 5 * MIN, |n| fits(n, "bob", "carol")));
    net.run_for(HOUR).expect("run");
    let at = |net: &mut SimNet| {
        let id = net.n("bob").lane_of(&carol).expect("a lane");
        net.nodes[net.idx("bob")].sessions[&id].hash
    };
    let old = at(&mut net);
    let (ci, a0) = (net.idx("carol"), net.actions.len());
    put_back(&mut net, "bob", &before);
    policy(&mut net, "bob", OfferPolicy::Auto);
    assert!(run_until(&mut net, 3 * DAY, |n| {
        n.n("carol").stat("offer_key_replaced") >= 1 && lane(n, "bob", "carol")
    }));
    net.run_for(MIN).expect("run");
    let new = at(&mut net);
    assert_ne!(old, new);
    let moved: Vec<_> = (net.actions[a0..].iter())
        .filter(|a| a.node == ci && [A5, A6, A10, A11].contains(&a.kind))
        .map(|a| (a.kind, a.remote.expect("remote")))
        .filter(|(_, r)| [old, new].contains(r))
        .skip_while(|(k, _)| *k != A11)
        .take(4)
        .collect();
    assert_eq!(moved, [(A11, old), (A6, old), (A5, new), (A10, new)]);
    // and it works again
    let t0 = net.now;
    net.call("carol", |n, now| n.want_stream(&bob, now))
        .expect("want");
    net.call("bob", |n, now| n.want_stream(&carol, now))
        .expect("want");
    assert!(run_until(&mut net, HOUR, |n| fits(n, "bob", "carol")));
    let s = (net.now - t0) / SEC;
    assert_eq!(net.try_stream("carol", "bob"), UP);
    assert!(net.refusals.is_empty(), "{:?}", net.refusals);
    report(&format!(
        "NK15 a member known from a group offers anew, another key at another address: A11 for the old one, A6, A5, A10 for the new one; both want a stream, and it works after {s} s"
    ));
}

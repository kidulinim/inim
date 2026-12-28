//! Phase 5 patch P5.5: a contact that has me no more is added again from my
//! side, without giving up what there is before it says yes. Rows AA1 … AA6
//! of docs/plans/p5-test-matrix.md.
mod support;

use std::collections::{BTreeMap, BTreeSet};

use inim_node::db::BoxReading;
use inim_node::sim::{Rng, SimNet};
use inim_node::{
    CrashPoint, EnrollRequestView, InviteOptions, LinkOptions, NodeError, NodeEvent, SearchOptions,
    SearchStart,
};
use support::*;

const SEC: u64 = 1_000;
const MIN: u64 = 60 * SEC;
const HOUR: u64 = 60 * MIN;
const DAY: u64 = 24 * HOUR;

/// How she asks him.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// A new one-time invitation of his.
    Once,
    /// A link of his she never used.
    Link,
    /// The link they met by.
    SameLink,
    /// By his npub.
    Box,
}

const WAYS: [Way; 4] = [Way::Once, Way::Link, Way::SameLink, Way::Box];

/// Two that met by a link of his, with two texts; and what he hands out.
struct Pair {
    net: SimNet,
    she: &'static str,
    he: &'static str,
    /// Their conversation.
    old: Vec<u8>,
    link: String,
}

/// Both orders of npub: `turn` says who is the smaller.
fn pair(seed: u64, turn: bool) -> Pair {
    let mut net = SimNet::unpaired_at(&["alice", "bob"], seed, 9 * HOUR).expect("net");
    let (she, he) = if (net.npub("alice") < net.npub("bob")) == turn {
        ("alice", "bob")
    } else {
        ("bob", "alice")
    };
    net.call(he, |n, now| n.set_box_reading(BoxReading::Hourly, now))
        .expect("reading");
    net.call(she, |n, now| n.set_box_reading(BoxReading::Hourly, now))
        .expect("reading");
    let link = new_link(&mut net, he);
    net.call(she, |n, now| n.use_invitation(&link, None, None, now))
        .expect("use");
    asked(&mut net, he, she);
    yes(&mut net, he, she);
    assert!(meet(&mut net, 10 * MIN, she, he));
    let p = net.npub(he);
    let old = net.n(she).conversation_with(&p).expect("c").expect("one");
    talks(&mut net, she, he, &old, "before");
    net.run_for(HOUR).expect("run");
    Pair {
        net,
        she,
        he,
        old,
        link,
    }
}

fn new_link(net: &mut SimNet, who: &str) -> String {
    let (_, uri) = net
        .call(who, |n, now| n.create_link(&LinkOptions::default(), now))
        .expect("link");
    net.run_for(MIN).expect("run");
    uri
}

fn new_once(net: &mut SimNet, who: &str, auto_accept: bool) -> String {
    let o = InviteOptions {
        auto_accept,
        ..InviteOptions::default()
    };
    let (_, uri) = net
        .call(who, |n, now| n.create_invitation(&o, now))
        .expect("invitation");
    net.run_for(MIN).expect("run");
    uri
}

fn questions(net: &mut SimNet, who: &str, whom: &str) -> Vec<EnrollRequestView> {
    let p = net.npub(whom);
    let mut q = net.n(who).enrollment_requests().expect("requests");
    q.retain(|q| q.npub == p);
    q
}

fn asked(net: &mut SimNet, who: &str, by: &str) -> EnrollRequestView {
    let ok = run_until(net, 2 * HOUR, |n| {
        n.is_up(n.idx(who)) && !questions(n, who, by).is_empty()
    });
    assert!(ok, "{who} is not asked: {}", say_why(net, "", who, by));
    questions(net, who, by).remove(0)
}

fn yes(net: &mut SimNet, who: &str, whom: &str) {
    let (q, p) = (questions(net, who, whom).remove(0), net.npub(whom));
    net.call(who, |n, now| n.accept_request(&q.id, &p, now))
        .expect("accept");
}

fn no(net: &mut SimNet, who: &str, whom: &str) {
    let (q, p) = (questions(net, who, whom).remove(0), net.npub(whom));
    net.call(who, |n, now| n.reject_request(&q.id, &p, now))
        .expect("reject");
}

fn removes(net: &mut SimNet, who: &str, whom: &str) {
    let p = net.npub(whom);
    net.call(who, |n, now| n.revoke_contact(&p, now))
        .expect("revoke");
    net.run_for(MIN).expect("run");
}

fn talks(net: &mut SimNet, a: &str, b: &str, g: &[u8], tag: &str) {
    let (ta, tb) = (format!("{tag} {a}"), format!("{tag} {b}"));
    say_now(net, a, g, &ta);
    say_now(net, b, g, &tb);
    let has = |n: &mut SimNet, w: &str, t: &str| texts(n, w, g).iter().any(|(_, x)| x == t);
    assert!(
        run_until(net, 10 * MIN, |n| has(n, b, &ta) && has(n, a, &tb)),
        "{tag}: texts"
    );
}

/// `asks` uses what `whose` hands out, with the word `again` or without.
fn ask(
    net: &mut SimNet,
    asks: &str,
    whose: &str,
    way: Way,
    uri: &str,
    again: bool,
) -> Result<[u8; 16], NodeError> {
    if way == Way::Box {
        let (p, o) = (net.npub(whose), SearchOptions::default());
        return net
            .call(asks, |n, now| {
                if again {
                    n.search_again(&p, &o, now)
                } else {
                    n.search(&p, &o, now)
                }
            })
            .map(|s| match s {
                SearchStart::Placed(id) => id,
                SearchStart::Accepted => [0; 16],
            });
    }
    net.call(asks, |n, now| {
        if again {
            n.use_invitation_again(uri, None, None, now)
        } else {
            n.use_invitation(uri, None, None, now)
        }
    })
}

fn uri_for(p: &mut Pair, way: Way) -> String {
    match way {
        Way::Once => new_once(&mut p.net, p.he, false),
        Way::Link => new_link(&mut p.net, p.he),
        Way::SameLink => p.link.clone(),
        Way::Box => String::new(),
    }
}

/// What she has of him: contact, conversation, safety number, and that
/// nothing was revoked.
fn hers(p: &mut Pair) -> (bool, Option<Vec<u8>>, Option<String>, bool) {
    let him = p.net.npub(p.he);
    let n = p.net.n(p.she);
    (
        n.db().is_active_peer(&him).expect("db"),
        n.conversation_with(&him).expect("c"),
        n.enrollment_sas(&him).expect("sas"),
        n.revocation_status(&him).expect("r").is_some(),
    )
}

/// One contact each, one conversation the same at both, `old` only read,
/// texts both ways, nothing refused by a router since `refusals`.
fn new_one(p: &mut Pair, what: &str) {
    let (nh, ns) = (p.net.npub(p.he), p.net.npub(p.she));
    let old = p.old.clone();
    // Who asks by npub is found when the box is read, 50 to 70 minutes after it
    // was read last. When both ask that way nothing else brings them together,
    // and with both boxes just read an hour was too short (CI run 52379299286).
    let ok = run_until(&mut p.net, 90 * MIN, |n| {
        if !n.is_up(0) || !n.is_up(1) {
            return false;
        }
        let one = n.n(p.she).conversation_with(&nh).expect("c");
        let other = n.n(p.he).conversation_with(&ns).expect("c");
        let open = [loose_ends(n, p.she, p.he), loose_ends(n, p.he, p.she)].concat();
        one.is_some()
            && one == other
            && one.as_deref() != Some(&old[..])
            && open.iter().all(|l| l.ends_with(" rejected"))
    });
    assert!(
        ok,
        "{what}: {}",
        say_why(&mut p.net, "no new one", p.she, p.he)
    );
    let g = p
        .net
        .n(p.she)
        .conversation_with(&nh)
        .expect("c")
        .expect("g");
    let (s1, s2) = (
        p.net.n(p.she).enrollment_sas(&nh).expect("sas"),
        p.net.n(p.he).enrollment_sas(&ns).expect("sas"),
    );
    assert!(s1.is_some() && s1 == s2, "{what}: {s1:?} {s2:?}");
    let before = p.net.refusals.len();
    talks(&mut p.net, p.she, p.he, &g, "again");
    for w in [p.she, p.he] {
        let t = p.net.now / 1_000;
        let r = p.net.call(w, |n, now| n.send_text(&old, "old", t, now));
        assert!(
            matches!(r, Err(NodeError::Refused("conversation_closed"))),
            "{what}: {r:?}"
        );
        assert!(
            texts(&mut p.net, w, &old)
                .iter()
                .any(|(_, t)| t.starts_with("before")),
            "{what}: the one before is there to be read"
        );
        assert!(questions(&mut p.net, w, if w == p.she { p.he } else { p.she }).is_empty());
    }
    assert_eq!(p.net.refusals.len(), before, "{what}: {:?}", p.net.refusals);
    assert_eq!(p.net.check_events(), Vec::<String>::new(), "{what}");
    // a start changes nothing of it
    for i in 0..2 {
        p.net.restart(i).expect("restart");
    }
    p.net.run_for(MIN).expect("run");
    talks(&mut p.net, p.she, p.he, &g, "after a start");
}

/// AA1: he removed her; she asks to be his contact again.
#[test]
fn aa1_added_again() {
    for (k, way) in WAYS.into_iter().enumerate() {
        for turn in [false, true] {
            let what = format!("{way:?}, {turn}");
            let mut p = pair(1_100 + k as u64, turn);
            let (she, he) = (p.she, p.he);
            removes(&mut p.net, he, she);
            let uri = uri_for(&mut p, way);
            let before = hers(&mut p);
            assert!(before.0 && before.1 == Some(p.old.clone()) && !before.3);
            if way != Way::Box {
                let now = p.net.now;
                let v = p.net.n(she).preview_invitation(&uri, now).expect("view");
                assert!(v.contact, "{what}");
            }
            // without the word nothing happens
            let since = p.net.log.len();
            let r = ask(&mut p.net, she, he, way, &uri, false);
            if way == Way::SameLink {
                assert!(r.is_ok(), "{what}: the one there was");
            } else {
                assert!(
                    matches!(r, Err(NodeError::Refused("already_contact"))),
                    "{what}: {r:?}"
                );
            }
            p.net.run_for(MIN).expect("run");
            assert_eq!(p.net.log.len(), since, "{what}: not one datagram");
            // with it he is asked, and she has what she had
            ask(&mut p.net, she, he, way, &uri, true).expect("again");
            let q = asked(&mut p.net, he, she);
            assert!(!q.again, "{what}: she is no contact of his");
            p.net.run_for(3 * MIN).expect("run");
            assert_eq!(hers(&mut p), before, "{what}: until he says yes");
            assert_eq!(questions(&mut p.net, he, she).len(), 1, "{what}");
            p.net.events(she);
            yes(&mut p.net, he, she);
            new_one(&mut p, &what);
            let them = p.net.npub(he);
            let evs = p.net.events(she);
            let added = evs
                .iter()
                .filter(|e| matches!(e, NodeEvent::ContactAdded { npub, .. } if *npub == them))
                .count();
            assert_eq!(added, 1, "{what}");
            // the word is used up, and the same invitation does nothing now
            let rows = p.net.n(she).db().invite_ins().expect("in");
            assert!(rows.iter().all(|r| !r.again), "{what}");
            let g = p.net.n(she).conversation_with(&them).expect("c");
            let r = ask(&mut p.net, she, he, way, &uri, false);
            assert_eq!(r.is_ok(), way != Way::Box, "{what}: {r:?}");
            p.net.run_for(MIN).expect("run");
            assert_eq!(p.net.n(she).conversation_with(&them).expect("c"), g);
            assert!(questions(&mut p.net, he, she).is_empty(), "{what}");
        }
    }
    report(
        "AA1 he removed her, and she asks again by a new invitation, a new link, the link they met by, and his npub, both orders of npub: refused without the word; with it her contact and conversation stay until he says yes; then one contact and one conversation each, the one before only read, texts both ways, no send refused",
    );
}

/// AA2: he says no, or nothing.
#[test]
fn aa2_he_does_not_want() {
    for (k, way) in WAYS.into_iter().enumerate() {
        for answers in [true, false] {
            let what = format!("{way:?}, he answers: {answers}");
            let mut p = pair(1_110 + k as u64, k % 2 == 0);
            let (she, he) = (p.she, p.he);
            removes(&mut p.net, he, she);
            let uri = uri_for(&mut p, way);
            let before = hers(&mut p);
            let id = ask(&mut p.net, she, he, way, &uri, true).expect("again");
            asked(&mut p.net, he, she);
            if answers {
                no(&mut p.net, he, she);
            }
            // longer than any of them waits, but a search (30 days)
            p.net
                .run_for(if way == Way::Box { DAY } else { 15 * DAY })
                .expect("run");
            assert_eq!(hers(&mut p), before, "{what}");
            if way == Way::Box {
                p.net
                    .call(she, |n, now| n.withdraw_search(&id, now))
                    .expect("withdraw");
            }
            let i = p.net.idx(she);
            p.net.restart(i).expect("restart");
            p.net.run_for(MIN).expect("run");
            assert_eq!(hers(&mut p), before, "{what}: after a start");
            // and she can still ask
            let him = p.net.npub(he);
            let open = p.net.n(she).db().invite_ins().expect("in");
            assert!(
                !open
                    .iter()
                    .any(|r| r.inviter == him && ["requested", "acknowledged"].contains(&&*r.state)),
                "{what}"
            );
        }
    }
    report(
        "AA2 he refuses, or does not answer until the request ends: her contact, conversation and safety number are the ones she had",
    );
}

/// AA3: he had not removed her at all.
#[test]
fn aa3_he_had_not_removed_her() {
    for (k, way) in WAYS.into_iter().enumerate() {
        for agrees in [false, true] {
            let what = format!("{way:?}, he agrees: {agrees}");
            let mut p = pair(1_120 + k as u64, k % 2 == 1);
            let (she, he) = (p.she, p.he);
            // one that would be accepted by itself is no exception
            let uri = if way == Way::Once {
                new_once(&mut p.net, he, true)
            } else {
                uri_for(&mut p, way)
            };
            ask(&mut p.net, she, he, way, &uri, true).expect("again");
            let q = asked(&mut p.net, he, she);
            assert!(q.again, "{what}: he is told that she is a contact");
            let old = p.old.clone();
            talks(&mut p.net, she, he, &old, "meanwhile");
            if agrees {
                yes(&mut p.net, he, she);
                new_one(&mut p, &what);
            } else {
                no(&mut p.net, he, she);
                p.net.run_for(HOUR).expect("run");
                let (nh, ns) = (p.net.npub(he), p.net.npub(she));
                assert_eq!(
                    p.net.n(she).conversation_with(&nh).expect("c"),
                    Some(old.clone())
                );
                assert_eq!(
                    p.net.n(he).conversation_with(&ns).expect("c"),
                    Some(old.clone())
                );
                for i in 0..2 {
                    p.net.restart(i).expect("restart");
                }
                p.net.run_for(MIN).expect("run");
                talks(&mut p.net, she, he, &old, "as before");
            }
        }
    }
    report(
        "AA3 he had not removed her: he is asked all the same (also by an invitation that accepts by itself), and told that she is a contact; no: they go on in the conversation they had; yes: both have the new one",
    );
}

/// AA4: crashes at every step, and starts.
#[test]
fn aa4_crashes_and_starts() {
    let points = [
        (true, CrashPoint::EnrollAfterRequestPersisted),
        (false, CrashPoint::EnrollAfterClaimPersisted),
        (false, CrashPoint::LinkAfterRequestPersisted),
        (false, CrashPoint::EnrollAfterAcceptPersisted),
        (true, CrashPoint::RevokeAfterPersisted),
        (true, CrashPoint::AgainAfterOldRevoked),
        (true, CrashPoint::EnrollAfterResponseStored),
        (false, CrashPoint::EnrollAfterResponseDelivered),
        (true, CrashPoint::SearchAfterPersisted),
    ];
    let mut met = 0;
    for (k, (hers, point)) in points.into_iter().enumerate() {
        for way in WAYS {
            let what = format!("{way:?}, {point:?}, {}", if hers { "she" } else { "he" });
            let mut p = pair(1_130 + k as u64, k % 2 == 0);
            let (she, he) = (p.she, p.he);
            removes(&mut p.net, he, she);
            let uri = uri_for(&mut p, way);
            let dies = if hers { she } else { he };
            let i = p.net.idx(dies);
            p.net.n(dies).arm_crash(point);
            let r = ask(&mut p.net, she, he, way, &uri, true);
            assert!(r.is_ok() || !p.net.is_up(i), "{what}: {r:?}");
            // each time somebody dies, it is started 20 s later; he says yes
            let mut down = 0;
            let end = p.net.now + 4 * HOUR;
            let mut said = false;
            while p.net.now < end {
                p.net.run_for(10 * SEC).expect("run");
                if !p.net.is_up(i) {
                    down += 1;
                    p.net.run_for(20 * SEC).expect("run");
                    p.net.start(i).expect("start");
                }
                if !questions(&mut p.net, he, she).is_empty() {
                    let (q, n) = (questions(&mut p.net, he, she).remove(0), p.net.npub(she));
                    let _ = p.net.call(he, |x, now| x.accept_request(&q.id, &n, now));
                    said = true;
                    if !p.net.is_up(i) {
                        continue;
                    }
                }
                if said && one_contact_again(&mut p) {
                    break;
                }
            }
            if !p.net.is_up(i) {
                p.net.start(i).expect("start");
            }
            met += usize::from(down > 0);
            new_one(&mut p, &what);
        }
    }
    assert!(met >= 24, "{met} of 36 crashed");

    // a start does not replace a contact made in the meantime: he added her
    // by an invitation of hers, and her request to him is what is left over
    for turn in [false, true] {
        let mut p = pair(1_139, turn);
        let (she, he) = (p.she, p.he);
        removes(&mut p.net, he, she);
        let once = new_once(&mut p.net, he, false);
        let i = p.net.idx(he);
        ask(&mut p.net, she, he, Way::Once, &once, true).expect("again");
        asked(&mut p.net, he, she);
        let hers = new_once(&mut p.net, she, true);
        ask(&mut p.net, he, she, Way::Once, &hers, false).expect("use");
        new_one(&mut p, "met another way");
        let him = p.net.npub(he);
        let g = p.net.n(she).conversation_with(&him).expect("c");
        for j in [i, 1 - i] {
            p.net.restart(j).expect("restart");
        }
        p.net.run_for(DAY).expect("run");
        assert_eq!(p.net.n(she).conversation_with(&him).expect("c"), g);
    }
    report(&format!(
        "AA4 either dies at nine points between the word and the first text, four ways each ({met} of 36 met their point): one contact, one conversation; a start afterwards replaces nothing"
    ));
}

fn one_contact_again(p: &mut Pair) -> bool {
    let (nh, ns) = (p.net.npub(p.he), p.net.npub(p.she));
    if !p.net.is_up(0) || !p.net.is_up(1) {
        return false;
    }
    let one = p.net.n(p.she).conversation_with(&nh).expect("c");
    let other = p.net.n(p.he).conversation_with(&ns).expect("c");
    one.is_some() && one == other && one != Some(p.old.clone())
}

/// AA5: both ask, at about the same time.
#[test]
fn aa5_both_ask() {
    let mut runs = 0;
    let mut rng = Rng::new(1_150);
    for hers in WAYS {
        for his in [Way::Once, Way::Link, Way::Box] {
            for turn in [false, true] {
                for first in [false, true] {
                    let what = format!("she {hers:?}, he {his:?}, {turn}, she first: {first}");
                    let mut p = pair(1_150 + runs, turn);
                    let (she, he) = (p.she, p.he);
                    removes(&mut p.net, he, she);
                    let to_him = uri_for(&mut p, hers);
                    let to_her = match his {
                        Way::Once => new_once(&mut p.net, she, false),
                        Way::Box => String::new(),
                        _ => new_link(&mut p.net, she),
                    };
                    let gap = rng.below(20_000);
                    let go = |net: &mut SimNet, hers_now: bool| {
                        let r = if hers_now {
                            ask(net, she, he, hers, &to_him, true)
                        } else {
                            ask(net, he, she, his, &to_her, false)
                        };
                        r.expect("ask");
                    };
                    go(&mut p.net, first);
                    p.net.run_for(gap).expect("run");
                    // whoever was asked first may have to be asked: the other
                    // had not said anything yet
                    go(&mut p.net, !first);
                    for w in [she, he] {
                        p.net.events(w);
                    }
                    new_one(&mut p, &what);
                    for w in [she, he] {
                        let new = p.net.events(w);
                        assert!(
                            !new.iter()
                                .any(|e| matches!(e, NodeEvent::EnrollRequest { .. })),
                            "{what}: {w} is asked"
                        );
                    }
                    runs += 1;
                }
            }
        }
    }
    report(&format!(
        "AA5 both ask each other again within 20 s, {runs} ways and orders: nobody has to be asked, one contact, one conversation"
    ));
}

/// AA6: anything in any order, "again" among it; then both stay there, and
/// whoever has the other asks again if the other has it no more.
#[test]
fn aa6_random() {
    // one seed alone with AGAIN_SEED set, more of them with AGAIN_X
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
    let one = env("AGAIN_SEED");
    let mut did: BTreeMap<&str, u64> = BTreeMap::new();
    let mut last = 0;
    for seed in one.map_or(0..20 * env("AGAIN_X").unwrap_or(1), |s| s..s + 1) {
        let mut p = pair(20_000 + seed, seed % 2 == 0);
        let net = &mut p.net;
        let mut rng = Rng::new(0xA6 + seed);
        net.faults.loss = [0.0, 0.05, 0.15][rng.below(3) as usize];
        net.faults.dup = 0.05;
        net.faults.jitter_ms = 2_000;
        net.publish_delay_ms = [0, 6_500, 15_000][rng.below(3) as usize];
        let up = |net: &mut SimNet, w: &str| {
            let i = net.idx(w);
            if !net.is_up(i) {
                net.start(i).expect("start");
            }
        };
        for _ in 0..8 + rng.below(12) {
            let who = ["alice", "bob"][rng.below(2) as usize];
            let peer = if who == "alice" { "bob" } else { "alice" };
            let np = net.npub(peer);
            let name = match rng.below(16) {
                0..=2 => "again by npub",
                3 | 4 => "again by a link",
                5 => "again by an invitation",
                6 | 7 => "remove",
                8 | 9 => "accept",
                10 => "reject",
                11 => "search",
                12 => "close",
                13 => "restart",
                14 => "cut off",
                _ => "withdraw",
            };
            *did.entry(name).or_default() += 1;
            if one.is_some() {
                println!("t+{} s {who}: {name}", (net.now - net.start_ms) / 1000);
            }
            let i = net.idx(who);
            match name {
                "close" if net.is_up(i) => net.crash(i),
                "close" => {}
                "restart" => net.restart(i).expect("restart"),
                "cut off" => net.partitions.push(inim_node::sim::Partition {
                    from_ms: net.now,
                    until_ms: net.now + rng.below(10 * MIN),
                    side: BTreeSet::from([0]),
                }),
                "again by a link" | "again by an invitation" => {
                    up(net, who);
                    up(net, peer);
                    let o = InviteOptions {
                        lifetime_s: 3_600,
                        auto_accept: rng.below(2) == 0,
                        name: None,
                    };
                    let uri = net.call(peer, |n, now| match name {
                        "again by a link" => n.create_link(&LinkOptions::default(), now),
                        _ => n.create_invitation(&o, now),
                    });
                    if let Ok((_, uri)) = uri {
                        let _ =
                            net.call(who, |n, now| n.use_invitation_again(&uri, None, None, now));
                    }
                }
                _ => {
                    up(net, who);
                    let o = SearchOptions::default();
                    let _ = net.call(who, |n, now| match name {
                        "again by npub" => n.search_again(&np, &o, now).map(|_| ()),
                        "search" => n.search(&np, &o, now).map(|_| ()),
                        "remove" => n.revoke_contact(&np, now),
                        "withdraw" => match n.searches()?.last() {
                            Some(s) => n.withdraw_search(&s.id.clone(), now),
                            None => Ok(()),
                        },
                        _ => match n.enrollment_requests()?.first() {
                            Some(r) if name == "accept" => {
                                n.accept_request(&r.id.clone(), &np, now)
                            }
                            Some(r) => n.reject_request(&r.id.clone(), &np, now),
                            None => Ok(()),
                        },
                    });
                }
            }
            let pause = match rng.below(10) {
                0..=5 => rng.below(30 * SEC),
                6..=8 => rng.below(5 * MIN),
                _ => rng.below(5 * HOUR),
            };
            net.run_for(pause).expect("run");
        }
        // now both are there; who is asked says yes, and an hour later
        // whoever has the other asks again
        net.faults.loss = 0.0;
        net.partitions.clear();
        let t = net.now;
        let mut done = false;
        let mut hours = 0;
        while net.now < t + 12 * HOUR && !done {
            for (who, peer) in [("alice", "bob"), ("bob", "alice")] {
                up(net, who);
                let np = net.npub(peer);
                let _ = net.call(who, |n, now| n.box_screen(true, now));
                if let Some(q) = questions(net, who, peer).first() {
                    let _ = net.call(who, |n, now| n.accept_request(&q.id, &np, now));
                }
            }
            if (net.now - t) / HOUR >= hours {
                hours += 1;
                let has = |net: &mut SimNet, w: &str, p: &str| {
                    let p = net.npub(p);
                    net.n(w).db().is_active_peer(&p).expect("db")
                };
                let (a, b) = (has(net, "alice", "bob"), has(net, "bob", "alice"));
                let (who, peer) = if a {
                    ("alice", "bob")
                } else {
                    ("bob", "alice")
                };
                let np = net.npub(peer);
                if !(a && b && one_and_the_same(net)) {
                    let o = SearchOptions::default();
                    let _ = net.call(who, |n, now| n.search_again(&np, &o, now));
                }
            }
            net.run_for(5 * MIN).expect("run");
            let open = [
                loose_ends(net, "alice", "bob"),
                loose_ends(net, "bob", "alice"),
            ]
            .concat();
            // (one that was refused waits until its term ends)
            done = one_and_the_same(net)
                && open
                    .iter()
                    .all(|l| ended(l) || l.ends_with("my request acknowledged"))
                && questions(net, "alice", "bob").is_empty()
                && questions(net, "bob", "alice").is_empty();
        }
        last = last.max(net.now - t);
        assert!(
            done,
            "seed {seed}: {}",
            say_why(net, "no contact", "alice", "bob")
        );
        let nb = net.npub("bob");
        let g = net
            .n("alice")
            .conversation_with(&nb)
            .expect("c")
            .expect("g");
        talks(net, "alice", "bob", &g, "after all");
        net.run_for(2 * DAY).expect("run");
        talks(net, "alice", "bob", &g, "two days later");
        assert_eq!(net.check_events(), Vec::<String>::new(), "seed {seed}");
        assert!(net.refusals.is_empty(), "seed {seed}: {:?}", net.refusals);
    }
    report(&format!(
        "AA6 random: every run ends with one contact and one conversation, {} min after both are there at most; {did:?}",
        last / MIN
    ));
}

/// The end of a request that nobody waits for any more.
fn ended(line: &str) -> bool {
    ["rejected", "expired", "consumed", "closed"]
        .iter()
        .any(|e| line.ends_with(e))
}

fn one_and_the_same(net: &mut SimNet) -> bool {
    let (na, nb) = (net.npub("alice"), net.npub("bob"));
    let one = net.n("alice").conversation_with(&nb).expect("c");
    let other = net.n("bob").conversation_with(&na).expect("c");
    one.is_some()
        && one == other
        && net.n("alice").db().is_active_peer(&nb).expect("db")
        && net.n("bob").db().is_active_peer(&na).expect("db")
}

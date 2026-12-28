//! Phase 5 patch P5.5: damaged databases, a damaged group, two nodes on one
//! profile (AC-T-12, AC-T-24). Rows DS1 … DS5 of docs/plans/p5-test-matrix.md.
mod support;

use std::fs::OpenOptions;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use inim_core::keystore::{DB_LABEL_CORE, DB_LABEL_ENGINE, derive_db_key};
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_node::sim::{self, SimNet};
use inim_node::{
    ChangeState, DeliveryState, FILES_EVERY_MS, GroupStatus, InviteOptions, LinkOptions, Node,
    NodeError, NodeEvent,
};
use rusqlite::Connection;
use support::*;

const SEC: u64 = 1_000;
const MIN: u64 = 60 * SEC;
const HOUR: u64 = 60 * MIN;
/// SQLCipher's default, and the engine's.
const PAGE: u64 = 4_096;

const CORE: &str = "core";
const ENGINE: &str = "engine";

fn file_of(net: &SimNet, i: usize, which: &str) -> PathBuf {
    match which {
        CORE => net.nodes[i].opts.inim_db.clone(),
        _ => net.nodes[i].opts.engine_db.clone(),
    }
}

fn pages(p: &Path) -> u64 {
    std::fs::metadata(p).expect("file").len() / PAGE
}

/// One byte in the middle of page `no` (from 0) is another.
fn spoil(p: &Path, no: u64) {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .open(p)
        .expect("open");
    let at = no * PAGE + PAGE / 2;
    let mut b = [0u8];
    f.read_exact_at(&mut b, at).expect("read");
    f.write_all_at(&[b[0] ^ 0x55], at).expect("write");
}

/// Its databases without a write-ahead log beside them.
fn settle_files(net: &mut SimNet, i: usize) {
    let root = net.nodes[i].opts.root.clone();
    for (which, label) in [(CORE, DB_LABEL_CORE), (ENGINE, DB_LABEL_ENGINE)] {
        let c = Connection::open(file_of(net, i, which)).expect("open");
        let key = hex::encode(derive_db_key(&root, label).expose());
        c.execute_batch(&format!(
            "PRAGMA key = \"x'{key}'\"; PRAGMA cipher_compatibility = 4;"
        ))
        .expect("key");
        c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .expect("checkpoint");
    }
}

fn what(r: &NodeError) -> &'static str {
    match r {
        NodeError::Damaged { what, detail } => {
            assert!(!detail.is_empty());
            what
        }
        e => panic!("not said to be damaged: {e:?}"),
    }
}

/// DS1 (AC-T-12): one page of either database is spoiled, and the node does
/// not open.
#[test]
fn ds1_found_at_the_start() {
    let mut net = SimNet::new(&["alice", "bob"], 5_701).expect("net");
    let g = found(&mut net, "alice", &["bob"], &[]);
    for k in 0..150 {
        say_now(&mut net, "alice", &g, &format!("a{k} {}", "x".repeat(200)));
        say_now(&mut net, "bob", &g, &format!("b{k}"));
        net.run_for(500).expect("run");
    }
    net.run_for(MIN).expect("run");
    net.crash(0);
    settle_files(&mut net, 0);
    let mut line = Vec::new();
    let since = net.log.len();
    for which in [CORE, ENGINE] {
        let p = file_of(&net, 0, which);
        let n = pages(&p);
        let step = (n / 25).max(1);
        let mut tried = 0;
        for no in (0..n).step_by(step as usize) {
            spoil(&p, no);
            let e = Node::open(&net.nodes[0].opts, net.now).expect_err("it opened");
            assert_eq!(what(&e), which, "page {no} of {n}: {e}");
            // as it was
            spoil(&p, no);
            tried += 1;
        }
        // cut short in the middle, and empty of sense from the first byte on
        let whole = std::fs::read(&p).expect("read");
        for bad in [whole[..whole.len() / 2 + 7].to_vec(), vec![7; whole.len()]] {
            std::fs::write(&p, &bad).expect("write");
            let e = Node::open(&net.nodes[0].opts, net.now).expect_err("it opened");
            assert_eq!(what(&e), which, "{e}");
        }
        std::fs::write(&p, &whole).expect("write");
        line.push(format!("{which}: {tried} of {n} pages"));
    }
    assert_eq!(net.log.len(), since);
    // whole again: as if nothing had been
    net.start(0).expect("start");
    say_now(&mut net, "alice", &g, "still here");
    net.run_for(MIN).expect("run");
    assert_eq!(
        texts(&mut net, "bob", &g).last().expect("one").1,
        "still here"
    );
    report(&format!(
        "DS1 one page spoiled at a time ({}), half a file, a file of nothing: the node opened in no case and named the database",
        line.join(", ")
    ));
}

/// DS2 (AC-T-12): a database is spoiled under a node that runs.
#[test]
fn ds2_found_while_it_runs() {
    let mut line = Vec::new();
    for (k, which) in [CORE, ENGINE].into_iter().enumerate() {
        let mut net = SimNet::new(&["alice", "bob"], 5_710 + k as u64).expect("net");
        net.go_on_after_errors();
        let g = found(&mut net, "alice", &["bob"], &[]);
        for k in 0..150 {
            say_now(&mut net, "alice", &g, &format!("a{k}"));
            say_now(&mut net, "bob", &g, &format!("b{k}"));
        }
        net.run_for(5 * MIN).expect("run");
        // (a new start: nothing of it is in memory)
        net.restart(0).expect("restart");
        net.run_for(MIN).expect("run");
        net.crash(0);
        settle_files(&mut net, 0);
        net.start(0).expect("start");
        net.run_for(MIN).expect("run");
        let p = file_of(&net, 0, which);
        for no in 1..pages(&p) {
            spoil(&p, no);
        }
        let mut stopped = None;
        for k in 0..2_000 {
            let t = net.now / 1000;
            let since = net.log.len();
            let r = net.call("alice", |n, now| {
                n.send_text(&g, &format!("after {k}"), t, now)
            });
            if let Err(e @ NodeError::Damaged { .. }) = r {
                // what the call had to send stayed here
                let left = net.log[since..].iter().filter(|s| s.from == 0).count();
                assert_eq!((what(&e), left), (which, 0));
                stopped = Some(k);
                break;
            }
            let _ = net.run_for(SEC);
            if !net.is_up(0) {
                stopped = Some(k);
                break;
            }
        }
        let after = stopped.expect("it was never noticed");
        assert!(!net.is_up(0), "the node is stopped");
        let since = net.log.len();
        net.run_for(HOUR).expect("run");
        assert!(
            net.log[since..].iter().all(|s| s.from != 0),
            "not one datagram"
        );
        let e = net.start(0).expect_err("nor does it open again");
        assert_eq!(what(&e), which);
        line.push(format!("{which}: after {after} more texts"));
    }
    report(&format!(
        "DS2 all pages of a database spoiled under a running node: it stops at the first error ({}), sends nothing more, and does not open again",
        line.join(", ")
    ));
}

/// DS7 (AC-T-12): a database is spoiled under a node that has all it needs of it
/// in memory, and so never reads it again.
#[test]
fn ds7_looked_at_by_itself() {
    let mut line = Vec::new();
    for (k, which) in [CORE, ENGINE].into_iter().enumerate() {
        for by_itself in [false, true] {
            let mut net = SimNet::new(&["alice", "bob"], 5_770 + k as u64).expect("net");
            net.go_on_after_errors();
            net.nodes[0].opts.look_at_files = by_itself;
            net.restart(0).expect("restart");
            let g = found(&mut net, "alice", &["bob"], &[]);
            say_now(&mut net, "alice", &g, "before");
            // it is not woken for it
            net.run_for(HOUR).expect("run");
            assert!(net.n("alice").stat("files_whole") <= 3);
            // whole, it goes on
            for _ in 0..120 {
                say_now(&mut net, "bob", &g, "a word");
                net.run_for(30 * SEC).expect("run");
            }
            let looks = net.n("alice").stat("files_whole");
            assert_eq!(looks > 0, by_itself, "{looks}");
            assert!(looks <= 125, "{looks} in an hour");
            // the file and its log, all over, and nobody reads it on purpose
            let p = file_of(&net, 0, which);
            for f in [p.clone(), p.with_extension("db-wal")] {
                let mut b = std::fs::read(&f).unwrap_or_default();
                for at in (100..b.len()).step_by(1_024) {
                    b[at] ^= 0x55;
                }
                std::fs::write(&f, &b).expect("write");
            }
            let t0 = net.now;
            // (30 s from one look to the next, more where one takes long: it is
            // the time of this machine, which may have other things to do)
            let next = net.n("alice").next_look_for_test();
            assert_eq!(next.is_some(), by_itself);
            // (it may be overdue: nobody wakes the node for it)
            let until = next.unwrap_or(t0 + 2 * MIN).max(t0);
            while net.is_up(0) && net.now <= until + 4 * SEC {
                say_now(&mut net, "bob", &g, "are you there?");
                let _ = net.run_for(2 * SEC);
            }
            let s = (net.now - t0) / SEC;
            if by_itself {
                assert!(!net.is_up(0), "{which}: {s} s");
                line.push(format!("{which}: {s} s"));
            } else {
                let still = if net.is_up(0) { "not in" } else { "in" };
                line.push(format!("{which} without looking: {still} {s} s"));
            }
        }
    }
    report(&format!(
        "DS7 both files of a database spoiled under a node that has it in memory: {}",
        line.join(", ")
    ));
}

/// DS3: an error that is no damage.
#[test]
fn ds3_not_every_error() {
    let mut net = SimNet::new(&["alice", "bob"], 5_703).expect("net");
    net.go_on_after_errors();
    let g = found(&mut net, "alice", &["bob"], &[]);
    let had = pages(&file_of(&net, 0, CORE));
    // no room for one page more
    let room = |net: &mut SimNet, n: u64| {
        let c = net.n("alice").db().storage().conn();
        c.query_row(&format!("PRAGMA max_page_count = {n}"), [], |r| {
            r.get::<_, i64>(0)
        })
        .expect("pragma")
    };
    room(&mut net, had.max(1));
    let mut refused = 0;
    let t = net.now / 1000;
    for k in 0..400 {
        let r = net.call("alice", |n, now| {
            n.send_text(&g, &format!("full {k} {}", "y".repeat(2_000)), t, now)
        });
        match r {
            Ok(_) => {}
            Err(NodeError::Db(_)) => refused += 1,
            Err(e) => panic!("{e:?}"),
        }
    }
    assert!(refused > 10, "{refused}: the disk was not full");
    assert_eq!(net.n("alice").stat("files_whole"), 1, "looked at once");
    net.run_for(FILES_EVERY_MS + SEC).expect("run");
    assert!(net.is_up(0));
    let r = net.call("alice", |n, now| {
        n.send_text(&g, &"z".repeat(20_000), t, now)
    });
    assert!(matches!(r, Err(NodeError::Db(_))), "{r:?}");
    assert_eq!(
        net.n("alice").stat("files_whole"),
        2,
        "and once more ten minutes later"
    );
    // there is room again
    room(&mut net, 1 << 30);
    say_now(&mut net, "alice", &g, "there is room");
    net.run_for(10 * MIN).expect("run");
    assert!(
        texts(&mut net, "bob", &g)
            .iter()
            .any(|(_, t)| t == "there is room")
    );
    // a program that reads along and holds the database for a while
    let root = net.nodes[0].opts.root.clone();
    let c = Connection::open(file_of(&net, 0, CORE)).expect("open");
    let key = hex::encode(derive_db_key(&root, DB_LABEL_CORE).expose());
    c.execute_batch(&format!(
        "PRAGMA key = \"x'{key}'\"; PRAGMA cipher_compatibility = 4; BEGIN IMMEDIATE;"
    ))
    .expect("hold");
    net.n("alice")
        .db()
        .storage()
        .conn()
        .execute_batch("PRAGMA busy_timeout = 10;")
        .expect("pragma");
    let r = net.call("alice", |n, now| n.send_text(&g, "held", t, now));
    assert!(matches!(r, Err(NodeError::Db(_))), "{r:?}");
    c.execute_batch("ROLLBACK;").expect("let go");
    say_now(&mut net, "alice", &g, "let go");
    net.run_for(MIN).expect("run");
    assert!(
        texts(&mut net, "bob", &g)
            .iter()
            .any(|(_, t)| t == "let go")
    );
    // a file that cannot be opened just now, while the node has it open: that
    // says nothing, and it is looked at again
    net.run_for(FILES_EVERY_MS + SEC).expect("run");
    let looked = net.n("alice").stat("files_whole");
    let file = file_of(&net, 0, ENGINE);
    let away = file.with_extension("away");
    std::fs::rename(&file, &away).expect("rename");
    let why = NodeError::Db("something".into());
    let now = net.now;
    net.n("alice").step_failed(&why, now).expect("no damage");
    assert_eq!(net.n("alice").stat("files_not_looked_at"), 1);
    std::fs::rename(&away, &file).expect("rename");
    net.run_for(FILES_EVERY_MS + SEC).expect("run");
    say_now(&mut net, "alice", &g, "and on");
    net.run_for(MIN).expect("run");
    assert_eq!(net.n("alice").stat("files_whole"), looked + 1);
    assert_eq!(texts(&mut net, "bob", &g).last().expect("one").1, "and on");
    report(&format!(
        "DS3 a full disk ({refused} calls refused) and a database another program holds: the files are looked at once in ten minutes and are whole, and the node goes on when it is over"
    ));
}

/// Makes the engine's state of `g` at Alice unreadable, or takes it away.
fn spoil_group(net: &mut SimNet, g: &[u8], gone: bool) {
    net.crash(0);
    let root = net.nodes[0].opts.root.clone();
    sim::spoil_group(&file_of(net, 0, ENGINE), &root, g, gone);
}

fn damaged_told(net: &mut SimNet) -> Vec<Vec<u8>> {
    net.events("alice")
        .into_iter()
        .filter_map(|e| match e {
            NodeEvent::GroupDamaged { group, reason } => {
                assert!(!reason.is_empty());
                Some(group)
            }
            _ => None,
        })
        .collect()
}

/// DS4 (AC-T-12): one group cannot be read.
#[test]
fn ds4_one_group() {
    for gone in [false, true] {
        one_group(gone);
    }
    for seed in 0..5 {
        two_groups(seed);
    }
    report(
        "DS4 the state of one of three groups cannot be read, or is not there: `Damaged`, told once a start, a text and a change there are refused and leave nothing, the others go on; taken out and invited again it works, and so does a conversation whose contact is added again",
    );
}

/// Two of them, with somebody else in each: an invitation to the one takes the
/// place of that one alone.
fn two_groups(seed: u64) {
    let mut net = SimNet::new(&["alice", "bob", "carol"], 5_740 + seed).expect("net");
    let ab = found(&mut net, "bob", &["alice"], &["bob"]);
    let ac = found(&mut net, "carol", &["alice"], &["carol"]);
    for g in [&ab, &ac] {
        say_now(&mut net, "alice", g, "before");
    }
    net.run_for(MIN).expect("run");
    for g in [&ab, &ac] {
        spoil_group(&mut net, g, false);
    }
    net.start(0).expect("start");
    assert_eq!(damaged_told(&mut net).len(), 2);
    let me = net.npub("alice");
    net.call("bob", |n, now| n.remove(&ab, &[me], now))
        .expect("remove");
    net.run_for(10 * MIN).expect("run");
    net.call("bob", |n, now| n.invite(&ab, &[me], now))
        .expect("invite");
    assert!(run_until(&mut net, 2 * HOUR, |n| {
        n.n("alice").group_status(&ab).ok() == Some(GroupStatus::Ok)
    }));
    let n = net.n("alice");
    assert_eq!(n.stat("damaged_copy_deleted"), 1);
    let all = n.host().storage.list_groups().expect("groups");
    assert!(all.iter().any(|g| g.as_slice() == ac), "it is left alone");
    assert_eq!(n.group_status(&ac).ok(), Some(GroupStatus::Damaged));
}

fn one_group(gone: bool) {
    let mut net = SimNet::unpaired(&["alice", "bob", "carol"], 5_704).expect("net");
    let o = InviteOptions {
        auto_accept: true,
        ..InviteOptions::default()
    };
    for w in ["bob", "carol"] {
        let (_, uri) = net
            .call("alice", |n, now| n.create_invitation(&o, now))
            .expect("invitation");
        net.call(w, |n, now| n.use_invitation(&uri, None, None, now))
            .expect("use");
        assert!(run_until(&mut net, 10 * MIN, |n| one_contact(
            n, "alice", w
        )));
    }
    let ab = groups_with(&mut net, "alice", "bob").remove(0);
    let ac = groups_with(&mut net, "alice", "carol").remove(0);
    let abc = found(&mut net, "bob", &["alice"], &["bob"]);
    let (na, nb) = (net.npub("alice"), net.npub("bob"));
    for g in [&ab, &ac, &abc] {
        say_now(&mut net, "alice", g, "before");
    }
    net.run_for(MIN).expect("run");
    net.events("alice");

    // the group of Bob's
    spoil_group(&mut net, &abc, gone);
    net.start(0).expect("start");
    assert_eq!(damaged_told(&mut net), std::slice::from_ref(&abc));
    let status = |net: &mut SimNet, g: &[u8]| net.n("alice").group_status(g).expect("status");
    assert_eq!(status(&mut net, &abc), GroupStatus::Damaged);
    assert_eq!(status(&mut net, &ab), GroupStatus::Ok);
    let t = net.now / 1000;
    let n = rows(&mut net, "alice", &abc).len();
    let r = net.call("alice", |n, now| n.send_text(&abc, "there?", t, now));
    assert!(
        matches!(r, Err(NodeError::Refused("group_damaged"))),
        "{r:?}"
    );
    let r = net.call("alice", |n, now| n.rename(&abc, "x", now));
    assert!(
        matches!(r, Err(NodeError::Refused("group_damaged"))),
        "{r:?}"
    );
    assert_eq!(
        rows(&mut net, "alice", &abc).len(),
        n,
        "nothing of it is kept"
    );
    say_now(&mut net, "bob", &abc, "nobody reads this there");
    // the others go on
    for (who, g) in [("bob", &ab), ("carol", &ac)] {
        say_now(&mut net, "alice", g, "after");
        say_now(&mut net, who, g, "after");
    }
    net.run_for(MIN).expect("run");
    for (who, g) in [("bob", &ab), ("carol", &ac)] {
        assert_eq!(texts(&mut net, who, g).last().expect("one").1, "after");
        assert_eq!(texts(&mut net, "alice", g).last().expect("one").1, "after");
    }
    // once a start
    assert!(damaged_told(&mut net).is_empty());
    net.restart(0).expect("restart");
    assert_eq!(damaged_told(&mut net), std::slice::from_ref(&abc));
    // what was read before can still be read
    assert_eq!(
        rows(&mut net, "alice", &abc)
            .iter()
            .filter(|r| r.kind == 9)
            .count(),
        1
    );

    // Bob takes her out and invites her again
    net.call("bob", |n, now| n.remove(&abc, &[na], now))
        .expect("remove");
    net.run_for(10 * MIN).expect("run");
    let id = net
        .call("bob", |n, now| n.invite(&abc, &[na], now))
        .expect("invite");
    let ok = run_until(&mut net, 2 * HOUR, |n| {
        n.n("alice").group_status(&abc).ok() == Some(GroupStatus::Ok)
    });
    if !ok {
        eprintln!("{:?}", net.n("alice").stats());
        eprintln!("{:?}", net.n("bob").stats());
        eprintln!("{:?}", net.events("alice"));
        eprintln!("{:?}", net.events("bob"));
        eprintln!("{:?}", net.n("bob").changes());
    }
    assert!(ok);
    net.run_for(MIN).expect("run");
    let c = net.n("bob").changes().expect("changes");
    assert!(
        c.iter()
            .any(|c| c.id == id && c.state == ChangeState::Applied)
    );
    let back = say_now(&mut net, "bob", &abc, "welcome back");
    say_now(&mut net, "alice", &abc, "here again");
    net.run_for(MIN).expect("run");
    assert_eq!(
        texts(&mut net, "alice", &abc).last().expect("one").1,
        "welcome back"
    );
    assert_eq!(
        texts(&mut net, "bob", &abc).last().expect("one").1,
        "here again"
    );
    let d = net.n("bob").deliveries(&abc, &back).expect("d");
    assert!(
        d.iter().all(|d| d.state == DeliveryState::Delivered),
        "{d:?}"
    );
    net.restart(0).expect("restart");
    assert!(damaged_told(&mut net).is_empty(), "it is whole");

    // her conversation with Bob: he is added again
    spoil_group(&mut net, &ab, gone);
    net.start(0).expect("start");
    assert_eq!(damaged_told(&mut net), std::slice::from_ref(&ab));
    let (_, link) = net
        .call("bob", |n, now| n.create_link(&LinkOptions::default(), now))
        .expect("link");
    net.run_for(MIN).expect("run");
    net.call("alice", |n, now| {
        n.use_invitation_again(&link, None, None, now)
    })
    .expect("again");
    assert!(run_until(&mut net, 10 * MIN, |n| {
        !n.n("bob").enrollment_requests().expect("q").is_empty()
    }));
    let q = net.n("bob").enrollment_requests().expect("q").remove(0);
    net.call("bob", |n, now| n.accept_request(&q.id, &na, now))
        .expect("accept");
    assert!(run_until(&mut net, 20 * MIN, |n| {
        let one = n.n("alice").conversation_with(&nb).expect("c");
        let other = n.n("bob").conversation_with(&na).expect("c");
        one.is_some() && one == other && one != Some(ab.clone())
    }));
    let new = net
        .n("alice")
        .conversation_with(&nb)
        .expect("c")
        .expect("one");
    say_now(&mut net, "alice", &new, "a new one");
    say_now(&mut net, "bob", &new, "a new one");
    net.run_for(MIN).expect("run");
    for w in ["alice", "bob"] {
        assert_eq!(texts(&mut net, w, &new).last().expect("one").1, "a new one");
    }
    net.restart(0).expect("restart");
    assert!(
        damaged_told(&mut net).is_empty(),
        "the one before is only read"
    );
}

/// DS5 (AC-T-24): one profile, one node.
#[test]
fn ds5_one_node() {
    let mut net = SimNet::new(&["alice", "bob"], 5_705).expect("net");
    let g = found(&mut net, "alice", &["bob"], &[]);
    let bytes =
        |net: &SimNet| [CORE, ENGINE].map(|w| std::fs::read(file_of(net, 0, w)).expect("read"));
    let had = bytes(&net);
    for _ in 0..3 {
        let e = Node::open(&net.nodes[0].opts, net.now).expect_err("two of them");
        assert!(matches!(e, NodeError::Refused("profile_in_use")), "{e:?}");
    }
    assert_eq!(bytes(&net), had, "nothing was touched");
    say_now(&mut net, "alice", &g, "one of us");
    net.run_for(MIN).expect("run");
    assert_eq!(texts(&mut net, "bob", &g).len(), 1);
    net.crash(0);
    net.start(0).expect("the lock is free again");
    report(
        "DS5 a second node on the same profile is refused (`profile_in_use`) and touches nothing; when the first is gone it opens",
    );
}

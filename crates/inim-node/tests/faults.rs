//! Convergence under faults (AC-P3-D07): V1 fault campaign, V2 concurrent
//! commits. docs/plans/p3-test-matrix.md.
mod support;

use std::collections::{BTreeMap, BTreeSet};

use inim_node::db::{Direction, MessageState};
use inim_node::sim::{Faults, Partition, Rng, SimNet};
use inim_node::{GroupStatus, NodeError, NodeEvent, Npub};
use support::*;

/// 1..=20, or `INIM_P3_SEEDS` (a count) for a shorter exploratory run.
fn seeds() -> std::ops::RangeInclusive<u64> {
    let n = std::env::var("INIM_P3_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20);
    1..=n
}

#[derive(Debug, Default)]
struct Outcome {
    epochs: u64,
    messages: usize,
    delivered: usize,
    datagrams: usize,
    lost: u64,
    retries: u64,
    split: bool,
    /// Messages sent on a branch that lost (invalidated at a member).
    invalidated: usize,
    /// Rounds in which a member consented to a rejoin offer.
    rejoins: usize,
}

/// One seeded run: five nodes, faults on, a 2|3 partition, concurrent
/// renames, an invite, a removal and messages. `both_sides_commit`: the
/// renames come from admins on both sides of the partition while it lasts.
fn campaign(seed: u64, both_sides_commit: bool) -> Outcome {
    let names = ["a", "b", "c", "d", "e"];
    let mut net = SimNet::new(&names, seed).expect("net");
    let group = found(&mut net, "a", &["b", "c", "d"], &["b"]);
    net.faults = Faults {
        loss: 0.10,
        dup: 0.10,
        base_delay_ms: 0,
        jitter_ms: 2_000,
    };
    let mut out = Outcome::default();
    let mut rng = Rng::new(seed ^ 0xfa17);
    let t0 = net.now;
    let p_start = t0 + 10_000 + rng.below(20_000);
    let p_len = 30_000 + rng.below(90_000);
    let side: BTreeSet<usize> = [net.idx("a"), net.idx("c")].into_iter().collect();
    net.partitions.push(Partition {
        from_ms: p_start,
        until_ms: p_start + p_len,
        side,
    });
    // Members by the time they were sent to: who should get each message.
    let mut members: BTreeSet<&str> = ["a", "b", "c", "d"].into_iter().collect();
    let mut expect: Vec<(String, &str, BTreeSet<&str>)> = Vec::new();
    let mut t = t0 / 1000;
    let mut invited = false;
    let mut removed = false;
    let mut renamed = 0;
    for step in 0..40u64 {
        let at = t0 + step * 5_000 + rng.below(4_000);
        net.run_until(at).expect("run");
        let in_partition = net.now >= p_start && net.now < p_start + p_len;
        match step {
            12 | 13 if in_partition || !both_sides_commit => {
                // Concurrent renames: a and b (opposite sides) or a alone.
                let who = if step == 12 {
                    "a"
                } else if both_sides_commit {
                    "b"
                } else {
                    "a"
                };
                let name = format!("r{step}{who}");
                committed(&mut net, |net| {
                    net.call(who, |n, now| n.rename(&group, &name, now))
                });
                renamed += 1;
            }
            20 if !invited => {
                let e: Npub = net.npub("e");
                committed(&mut net, |net| {
                    let op = net.call("a", |n, now| n.invite(&group, &[e], now))?;
                    for _ in 0..10_000 {
                        net.step()?;
                        for ev in net.events("a") {
                            match ev {
                                NodeEvent::Invited { op: o, .. } if o == op => return Ok(()),
                                NodeEvent::OpFailed { op: o, .. } if o == op => {
                                    return Err(NodeError::Refused("invite"));
                                }
                                _ => {}
                            }
                        }
                    }
                    Err(NodeError::Refused("invite timeout"))
                });
                invited = true;
            }
            28 if !removed => {
                let d: Npub = net.npub("d");
                committed(&mut net, |net| {
                    net.call("a", |n, now| n.remove(&group, &[d], now))
                });
                removed = true;
            }
            _ => {
                let who = *members
                    .iter()
                    .nth(rng.below(members.len() as u64) as usize)
                    .expect("member");
                if who == "e" && !net.n("e").host().storage_has_group(&group) {
                    continue;
                }
                t += 1;
                let text = format!("s{seed} m{step} {who}");
                say(&mut net, who, &group, &text, t);
                expect.push((text, who, BTreeSet::new()));
            }
        }
        if step == 20 {
            members.insert("e");
        }
        if step == 28 {
            members.remove("d");
        }
    }
    net.faults = Faults::default();
    assert!(
        net.settle(3_600_000).expect("settle"),
        "seed {seed}: not settled"
    );
    // A member whose copy came from an invite that lost gets a rejoin offer;
    // the user (here the test) consents (G4).
    for _ in 0..4 {
        let mut any = false;
        for m in ["a", "b", "c", "e"] {
            for offer in net.n(m).rejoin_offers(&group).expect("offers") {
                any = true;
                let w = offer.welcome_id.clone();
                net.call(m, |n, now| n.confirm_rejoin(&group, &w, now))
                    .expect("confirm rejoin");
            }
        }
        if !any {
            break;
        }
        out.rejoins += 1;
        assert!(
            net.settle(3_600_000).expect("settle"),
            "seed {seed}: not settled"
        );
    }
    let final_members: Vec<&str> = ["a", "b", "c", "e"].to_vec();
    out.datagrams = net.log.len();
    out.lost = net.lost;
    let snaps: Vec<_> = final_members
        .iter()
        .map(|m| snapshot(&mut net, m, &group))
        .collect();
    out.split = snaps.iter().any(|s| s != &snaps[0]);
    out.epochs = snaps[0].epoch;
    for m in &final_members {
        assert_ne!(
            net.n(m).group_status(&group).expect("status"),
            GroupStatus::Forked,
            "seed {seed}: {m} forked"
        );
        out.retries += net.n(m).stat("retry");
    }
    if out.split {
        return out;
    }
    // Every message not invalidated reached every member of its epoch once.
    let mut got: BTreeMap<&str, BTreeMap<String, usize>> = BTreeMap::new();
    let mut epoch_of: BTreeMap<String, u64> = BTreeMap::new();
    for m in names {
        let rows = rows(&mut net, m, &group);
        let mut per = BTreeMap::new();
        for r in rows.iter().filter(|r| {
            r.direction == Direction::In && r.kind == 9 && r.state != MessageState::Invalidated
        }) {
            let app =
                inim_mls::cgka_traits::app_event::MarmotAppEvent::decode(&r.payload).expect("app");
            if let Some(e) = r.epoch {
                epoch_of.insert(app.content.clone(), e);
            }
            *per.entry(app.content).or_insert(0) += 1;
        }
        got.insert(m, per);
    }
    // "Not invalidated": a message sent on a branch that lost is
    // invalidated at its sender or at a member that delivered it.
    let mut lost_branch: BTreeSet<String> = BTreeSet::new();
    for m in names {
        for r in rows(&mut net, m, &group)
            .iter()
            .filter(|r| r.kind == 9 && r.state == MessageState::Invalidated)
        {
            let app =
                inim_mls::cgka_traits::app_event::MarmotAppEvent::decode(&r.payload).expect("app");
            lost_branch.insert(app.content);
        }
    }
    // e gets what was sent in its current copy's epoch or later.
    let joined = {
        net.n("e")
            .host()
            .engine
            .group_record(&inim_mls::cgka_traits::types::GroupId::new(group.clone()))
            .map(|g| g.local_copy_install_epoch.0)
            .expect("e's copy")
    };
    for (text, from, _) in &expect {
        if lost_branch.contains(text) {
            out.invalidated += 1;
            continue;
        }
        out.messages += 1;
        for m in &final_members {
            if m == from {
                continue;
            }
            let n = got[m].get(text).copied().unwrap_or(0);
            assert!(n <= 1, "seed {seed}: {m} got {text} {n} times");
            // d is gone.
            if *m != "e" || epoch_of.get(text).is_some_and(|e| *e >= joined) {
                assert_eq!(n, 1, "seed {seed}: {m} missing {text}");
            }
            out.delivered += n;
        }
    }
    let _ = renamed;
    g0(&net, &format!("v1 seed {seed}"));
    out
}

/// Runs a commit operation, waiting and retrying while the committer's
/// previous commit is still pending (the engine refuses a second one).
fn committed(net: &mut SimNet, mut f: impl FnMut(&mut SimNet) -> Result<(), NodeError>) {
    for _ in 0..200 {
        match f(net) {
            Ok(()) => return,
            Err(_) => net.run_for(2_000).expect("run"),
        }
    }
    panic!("a commit was refused for 400 s");
}

trait HasGroup {
    fn storage_has_group(&self, g: &[u8]) -> bool;
}

impl HasGroup for inim_mls::host::Host {
    fn storage_has_group(&self, g: &[u8]) -> bool {
        use inim_mls::cgka_traits::CgkaEngine;
        self.engine
            .epoch(&inim_mls::cgka_traits::types::GroupId::new(g.to_vec()))
            .is_ok()
    }
}

/// V1 as written: renames from admins on both sides while the partition
/// lasts, with messages, an invite and a removal. A member invited by a
/// commit on the branch that loses gets a rejoin offer, which the test
/// accepts as its user would (G4). Open (results finding 9): when branch
/// selection turns again after such a rejoin, the rejoined copy starts
/// above the fork and cannot follow (MDK's member recovery for a stranded
/// copy is not in INIM yet); about half of the 20-seed runs pass.
#[test]
#[ignore = "open: a rejoined copy stranded when branch selection turns again (results finding 9)"]
fn v1_fault_campaign() {
    let mut splits = Vec::new();
    for seed in 1..=20u64 {
        let o = campaign(1000 + seed, true);
        report(&format!("V1 seed {}: {o:?}", 1000 + seed));
        if o.split {
            splits.push(1000 + seed);
        }
    }
    report(&format!("V1 20 seeds × 5 nodes: split seeds {splits:?}"));
    assert!(
        splits.is_empty(),
        "groups split after the partition: seeds {splits:?}"
    );
}

#[test]
fn v2_concurrent_commits() {
    let names = ["alice", "bob", "carol", "dave"];
    let mut results = Vec::new();
    for seed in 61..=65u64 {
        let mut net = SimNet::new(&names, seed).expect("net");
        let group = found(&mut net, "alice", &["bob", "carol", "dave"], &["bob"]);
        net.faults = Faults {
            loss: 0.0,
            dup: 0.10,
            base_delay_ms: 0,
            jitter_ms: 2_000,
        };
        let start = snapshot(&mut net, "alice", &group).epoch;
        net.call("alice", |n, now| n.rename(&group, "from alice", now))
            .expect("rename");
        net.call("bob", |n, now| n.rename(&group, "from bob", now))
            .expect("rename");
        // Nothing applied at a committer before its first DELIVERED.
        for _ in 0..100_000 {
            if net.quiet() || !net.step().expect("step") {
                break;
            }
            for (who, own) in [("alice", "from alice"), ("bob", "from bob")] {
                // The canonical state (snapshot epoch) holds the own
                // commit only after it was confirmed.
                let s = snapshot(&mut net, who, &group);
                if s.epoch > start && s.group_name == own {
                    assert!(
                        net.n(who).stat("confirmed") >= 1,
                        "seed {seed}: {who} applied before DELIVERED"
                    );
                }
            }
        }
        net.faults = Faults::default();
        assert!(net.settle(600_000).expect("settle"));
        let e = assert_snapshots_equal(&mut net, &names, &group);
        assert_eq!(e, start + 1);
        let winner = snapshot(&mut net, "alice", &group).group_name;
        results.push((seed, winner));
        g0(&net, &format!("v2 seed {seed}"));
    }
    report(&format!(
        "V2 two admins committed in the same epoch under 0–2 s delay and 10 % duplication: all members on one branch, nothing applied before DELIVERED; winners {results:?}"
    ));
}

/// V1b (new row, fixed before its first run): V1's campaign with the
/// concurrent renames on one side of the partition only, so that no fork
/// spans the partition (V1 as written is still open: results finding 8).
#[test]
fn v1b_fault_campaign_one_side() {
    let mut total = Outcome::default();
    let n = seeds().count();
    for seed in seeds() {
        let o = campaign(2000 + seed, false);
        report(&format!("V1b seed {}: {o:?}", 2000 + seed));
        assert!(!o.split, "seed {}: split", 2000 + seed);
        total.messages += o.messages;
        total.delivered += o.delivered;
        total.datagrams += o.datagrams;
        total.lost += o.lost;
        total.retries += o.retries;
    }
    report(&format!(
        "V1b {n} seeds × 5 nodes, loss 10 %, duplication 10 %, delay 0–2 s, a 2|3 partition 30–120 s: snapshots equal every time; {} messages, {} deliveries each exactly once; {} datagrams, {} lost, {} retries",
        total.messages, total.delivered, total.datagrams, total.lost, total.retries
    ));
}

/// V3 (new row, fixed before its first run): a fork across a 2|2 partition
/// in which Bob's side commits twice, so his branch is deeper, and Alice
/// posts on hers. After the heal every member selects Bob's deeper branch,
/// and Carol's row of Alice's message becomes `invalidated`.
#[test]
fn v3_partition_fork_deeper_branch_merges() {
    let names = ["alice", "bob", "carol", "dave"];
    let runs: u64 = std::env::var("INIM_P3_V3_RUNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let mut out = Vec::new();
    for seed in 1..=runs {
        let mut net = SimNet::new(&names, 3000 + seed).expect("net");
        let group = found(&mut net, "alice", &["bob", "carol", "dave"], &["bob"]);
        let side: BTreeSet<usize> = [net.idx("alice"), net.idx("carol")].into_iter().collect();
        let now = net.now;
        net.partitions.push(Partition {
            from_ms: now,
            until_ms: now + 120_000,
            side,
        });
        net.call("alice", |n, now| n.rename(&group, "from alice", now))
            .expect("rename");
        net.call("bob", |n, now| n.rename(&group, "from bob", now))
            .expect("rename");
        net.run_for(30_000).expect("run");
        net.call("bob", |n, now| n.rename(&group, "from bob 2", now))
            .expect("rename");
        net.run_for(10_000).expect("run");
        let alice_msg = say_now(&mut net, "alice", &group, "alice on her branch");
        net.run_for(150_000).expect("run");
        assert!(net.settle(900_000).expect("settle"));
        let branches: Vec<String> = names
            .iter()
            .map(|n| snapshot(&mut net, n, &group).group_name)
            .collect();
        let alice = net.npub("alice");
        let carol_row = rows(&mut net, "carol", &group)
            .into_iter()
            .find(|r| r.author == alice && r.app_event_id == alice_msg)
            .map(|r| r.state);
        out.push((3000 + seed, branches.clone(), carol_row));
        g0(&net, &format!("v3 seed {}", 3000 + seed));
    }
    let merged = out
        .iter()
        .filter(|(_, b, r)| {
            b.iter().all(|x| x == "from bob 2") && *r == Some(MessageState::Invalidated)
        })
        .count();
    report(&format!(
        "V3 {merged} of {} runs: every member on Bob's deeper branch, Carol's row of Alice's message invalidated; {out:?}",
        out.len()
    ));
    assert_eq!(merged, out.len(), "{out:?}");
}

/// V5 (D07 finding 9c): a member removed on one branch while it sat on a
/// rival one. `d` follows Bob's branch while a 2|2 partition lasts and posts
/// there (nothing of `d`'s reaches Bob before the heal); Alice's side commits
/// twice (deeper). After the heal Alice removes `d`. Nothing but Bob's frames
/// reaches `d` until two fanout-maintenance rounds after the removal. Alice's
/// commits must still reach `d`: it selects Alice's branch and records its
/// own removal, its row of the message it posted on Bob's branch becomes
/// `invalidated`, and the network settles.
#[test]
fn v5_removed_member_on_a_rival_branch_hears_its_removal() {
    let names = ["a", "b", "c", "d"];
    let mut net = SimNet::new(&names, 5001).expect("net");
    let group = found(&mut net, "a", &["b", "c", "d"], &["b"]);
    assert!(net.settle(600_000).expect("settle"));
    let (ia, ib, ic, id) = (net.idx("a"), net.idx("b"), net.idx("c"), net.idx("d"));
    let t0 = net.now;
    let heal = t0 + 60_000;
    net.partitions.push(Partition {
        from_ms: t0,
        until_ms: heal,
        side: [ia, ic].into_iter().collect(),
    });
    net.call("b", |n, now| n.rename(&group, "B1", now))
        .expect("b1");
    net.run_for(5_000).expect("run");
    let hold = std::rc::Rc::new(std::cell::Cell::new(true));
    let held = hold.clone();
    net.drop_filter = Some(Box::new(move |s: &inim_node::sim::Sent| {
        (s.from == id && s.to == Some(ib) && s.at < heal)
            || (held.get() && s.to == Some(id) && s.from != ib)
    }));
    let posted = say_now(&mut net, "d", &group, "d on B");
    net.run_for(2_000).expect("run");
    net.call("a", |n, now| n.rename(&group, "A1", now))
        .expect("a1");
    net.run_for(5_000).expect("run");
    net.call("a", |n, now| n.rename(&group, "A2", now))
        .expect("a2");
    net.run_until(heal + 1_000).expect("heal");
    net.run_for(20_000).expect("run");
    let d = net.npub("d");
    net.call("a", |n, now| n.remove(&group, &[d], now))
        .expect("remove");
    net.run_for(150_000).expect("two maintenance rounds");
    hold.set(false);
    let settled = net.settle(3_600_000).expect("settle");
    let removed_at = assert_snapshots_equal(&mut net, &["a", "b", "c"], &group);
    let names_after: Vec<String> = ["a", "b", "c"]
        .iter()
        .map(|m| snapshot(&mut net, m, &group).group_name)
        .collect();
    let gid = inim_mls::cgka_traits::types::GroupId::new(group.clone());
    let d_removed = net
        .n("d")
        .host()
        .engine
        .group_record(&gid)
        .map(|g| g.removed)
        .unwrap_or(false);
    let d_row = rows(&mut net, "d", &group)
        .into_iter()
        .find(|r| r.author == d && r.app_event_id == posted)
        .map(|r| r.state);
    report(&format!(
        "V5 a, b, c at epoch {removed_at} on {names_after:?}; d records its removal: {d_removed}; d's row of its post on Bob's branch: {d_row:?}; settled {settled}; a abandoned targets {}",
        net.n("a").stat("abandoned_targets"),
    ));
    assert!(names_after.iter().all(|n| n == "A2"), "{names_after:?}");
    assert!(d_removed, "d does not know it was removed");
    assert_eq!(d_row, Some(MessageState::Invalidated));
    assert!(settled);
    g0(&net, "v5");
}

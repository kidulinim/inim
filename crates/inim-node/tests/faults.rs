//! Convergence under faults (AC-P3-D07): V1 fault campaign, V2 concurrent
//! commits. docs/plans/p3-test-matrix.md.
mod support;

use std::collections::{BTreeMap, BTreeSet};

use inim_node::db::{Direction, MessageState};
use inim_node::sim::{Faults, Partition, Rng, SimNet};
use inim_node::{GroupStatus, NodeError, NodeEvent, Npub, OfferCheck};
use inim_wire::{Frame, FrameType, OfferState, OfferStateBody};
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
    /// Finding 10 (reported, not a criterion): messages invalidated at their
    /// sender.
    withdrawn_at_sender: usize,
    /// Finding 10: messages invalidated at some member but delivered (not
    /// invalidated) to at least one member of the final group.
    withdrawn_but_delivered: usize,
}

/// Diagnostic trace of a campaign (the ignored test `v1_trace`): each
/// member's selected branch over time and the node counters that move with
/// branch selection. Off in the criterion tests.
#[derive(Default)]
struct Trace {
    on: bool,
    group: Vec<u8>,
    t0: u64,
    last: BTreeMap<&'static str, (u64, String, String, usize, String)>,
    stats: BTreeMap<(&'static str, &'static str), u64>,
    lines: Vec<String>,
}

const TRACE_COUNTERS: &[&str] = &[
    "commit_rolled_back",
    "restored",
    "invalidated",
    "change_superseded",
    "in_rejoin_offered",
    "rejoined",
    "in_joined",
    "confirmed",
    "welcome_ack_not_owed",
    "offer_withdrawn",
    "offer_current_again",
    "abandoned_targets",
];

impl Trace {
    fn stamp(&self, net: &SimNet) -> String {
        let t = net.now.saturating_sub(self.t0) / 100;
        format!("t={:>5}.{}", t / 10, t % 10)
    }

    fn note(&mut self, net: &SimNet, what: &str) {
        if self.on {
            let line = format!("{} ** {what}", self.stamp(net));
            self.lines.push(line);
        }
    }

    fn tick(&mut self, net: &mut SimNet) {
        if !self.on || self.group.is_empty() {
            return;
        }
        let gid = inim_mls::cgka_traits::types::GroupId::new(self.group.clone());
        for m in ["a", "b", "c", "d", "e"] {
            let view = net
                .n(m)
                .host()
                .engine
                .conformance_group_snapshot(&gid)
                .ok()
                .map(|s| {
                    (
                        s.epoch,
                        s.group_name.clone(),
                        s.selected_branch_id.chars().take(8).collect::<String>(),
                        s.sorted_member_identities_hex.len(),
                        format!("{:?}", s.convergence_status),
                    )
                });
            if let Some(v) = view
                && self.last.get(m) != Some(&v)
            {
                let line = format!(
                    "{} {m}: epoch {} name {} branch {} members {} {}",
                    self.stamp(net),
                    v.0,
                    v.1,
                    v.2,
                    v.3,
                    v.4
                );
                self.lines.push(line);
                self.last.insert(m, v);
            }
            for k in TRACE_COUNTERS {
                let n = net.n(m).stat(k);
                let old = self.stats.insert((m, k), n).unwrap_or(0);
                if n != old {
                    let line = format!("{} {m}:   {k} +{}", self.stamp(net), n - old);
                    self.lines.push(line);
                }
            }
        }
    }

    fn run_until(&mut self, net: &mut SimNet, until: u64) {
        if !self.on {
            net.run_until(until).expect("run");
            return;
        }
        while let Some(t) = net.next_event() {
            if t > until {
                break;
            }
            net.step().expect("step");
            self.tick(net);
        }
        net.run_until(until).expect("run");
    }

    fn settle(&mut self, net: &mut SimNet, max_ms: u64) -> bool {
        if !self.on {
            return net.settle(max_ms).expect("settle");
        }
        let until = net.now + max_ms;
        loop {
            if net.quiet() {
                return true;
            }
            match net.next_event() {
                Some(t) if t <= until => {
                    net.step().expect("step");
                    self.tick(net);
                }
                _ => return net.quiet(),
            }
        }
    }
}

/// One seeded run: five nodes, faults on, a 2|3 partition, concurrent
/// renames, an invite, a removal and messages. `both_sides_commit`: the
/// renames come from admins on both sides of the partition while it lasts.
fn campaign(seed: u64, both_sides_commit: bool) -> Outcome {
    campaign_traced(seed, both_sides_commit, &mut Trace::default())
}

fn campaign_traced(seed: u64, both_sides_commit: bool, tr: &mut Trace) -> Outcome {
    let names = ["a", "b", "c", "d", "e"];
    let mut net = SimNet::new(&names, seed).expect("net");
    let group = found(&mut net, "a", &["b", "c", "d"], &["b"]);
    tr.group = group.clone();
    tr.t0 = net.now;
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
    tr.note(
        &net,
        &format!(
            "partition {{a, c}} | {{b, d}} from {} s for {} s",
            (p_start - t0) / 1000,
            p_len / 1000
        ),
    );
    // Members by the time they were sent to: who should get each message.
    let mut members: BTreeSet<&str> = ["a", "b", "c", "d"].into_iter().collect();
    let mut expect: Vec<(String, &str, BTreeSet<&str>)> = Vec::new();
    let mut t = t0 / 1000;
    let mut invited = false;
    let mut removed = false;
    let mut renamed = 0;
    for step in 0..40u64 {
        let at = t0 + step * 5_000 + rng.below(4_000);
        tr.run_until(&mut net, at);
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
                tr.note(&net, &format!("{who} renames {name}"));
                committed(&mut net, |net| {
                    net.call(who, |n, now| n.rename(&group, &name, now).map(|_| ()))
                });
                renamed += 1;
            }
            20 if !invited => {
                tr.note(&net, "a invites e");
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
                tr.note(&net, "a removes d");
                let d: Npub = net.npub("d");
                committed(&mut net, |net| {
                    net.call("a", |n, now| n.remove(&group, &[d], now).map(|_| ()))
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
                tr.note(&net, &format!("{who} says {text}"));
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
    tr.note(&net, "faults off; settle");
    assert!(tr.settle(&mut net, 3_600_000), "seed {seed}: not settled");
    // A member whose copy came from an invite that lost gets a rejoin offer;
    // the user (here the test) asks its author whether it stands and
    // consents unless it is withdrawn (G4, V7).
    for _ in 0..4 {
        let mut any = false;
        for m in ["a", "b", "c", "e"] {
            for offer in net.n(m).rejoin_offers(&group).expect("offers") {
                let w = offer.welcome_id.clone();
                net.call(m, |n, now| n.check_rejoin_offer(&group, &w, now))
                    .expect("check offer");
                let deadline = net.now + inim_node::OFFER_QUERY_MS + 1_000;
                tr.run_until(&mut net, deadline);
                let answer = net.events(m).into_iter().find_map(|e| match e {
                    NodeEvent::OfferChecked {
                        welcome_id, state, ..
                    } if welcome_id == w => Some(state),
                    _ => None,
                });
                tr.note(&net, &format!("{m} offer check {answer:?}"));
                if answer == Some(OfferCheck::Withdrawn) {
                    continue;
                }
                any = true;
                tr.note(&net, &format!("{m} consents to a rejoin offer"));
                net.call(m, |n, now| n.confirm_rejoin(&group, &w, now))
                    .expect("confirm rejoin");
            }
        }
        if !any {
            break;
        }
        out.rejoins += 1;
        assert!(tr.settle(&mut net, 3_600_000), "seed {seed}: not settled");
    }
    tr.note(&net, "end");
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
    // Finding 10 (reported, not a criterion).
    for (text, from, _) in &expect {
        let at_sender = rows(&mut net, from, &group).iter().any(|r| {
            r.direction == Direction::Out
                && r.state == MessageState::Invalidated
                && inim_mls::cgka_traits::app_event::MarmotAppEvent::decode(&r.payload)
                    .is_ok_and(|a| a.content == *text)
        });
        if at_sender {
            out.withdrawn_at_sender += 1;
        }
        if lost_branch.contains(text)
            && final_members
                .iter()
                .any(|m| m != from && got[m].get(text).is_some_and(|n| *n > 0))
        {
            out.withdrawn_but_delivered += 1;
        }
    }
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
/// commit on the branch that loses gets a rejoin offer; the test asks the
/// offer's author whether it stands and consents unless it is withdrawn, as
/// its user would (G4, V7). Finding 9 (closed by 9a, 9b, 9c; rows V5, V7,
/// V8) made 1–2 of 20 seeds split. The report adds two numbers of finding
/// 10, which are not criteria.
#[test]
fn v1_fault_campaign() {
    let mut splits = Vec::new();
    let (mut at_sender, mut but_delivered) = (0, 0);
    for seed in 1..=20u64 {
        let o = campaign(1000 + seed, true);
        report(&format!("V1 seed {}: {o:?}", 1000 + seed));
        at_sender += o.withdrawn_at_sender;
        but_delivered += o.withdrawn_but_delivered;
        if o.split {
            splits.push(1000 + seed);
        }
    }
    report(&format!(
        "V1 20 seeds × 5 nodes: split seeds {splits:?}; finding 10: withdrawn at the sender {at_sender}, withdrawn somewhere but delivered to a final member {but_delivered}"
    ));
    assert!(
        splits.is_empty(),
        "groups split after the partition: seeds {splits:?}"
    );
}

/// Diagnostic, not a criterion: V1's campaign with a trace of each
/// member's selected branch over time and the counters that move with branch
/// selection (the tool that separated results finding 9 into 9a, 9b and 9c).
/// `INIM_V1_TRACE_SEEDS` (comma-separated, default 1012) picks the seeds;
/// the trace of a seed that split, or of every seed with
/// `INIM_V1_TRACE_ALL`, is printed.
#[test]
#[ignore = "diagnostic: trace of V1's campaign, run by hand"]
fn v1_trace() {
    let seeds: Vec<u64> = std::env::var("INIM_V1_TRACE_SEEDS")
        .unwrap_or_else(|_| "1012".into())
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect();
    let all = std::env::var_os("INIM_V1_TRACE_ALL").is_some();
    for seed in seeds {
        let mut tr = Trace {
            on: true,
            ..Trace::default()
        };
        let o = campaign_traced(seed, true, &mut tr);
        println!("V1 trace seed {seed}: {o:?}");
        if o.split || all {
            for l in &tr.lines {
                println!("V1 trace {seed} {l}");
            }
        }
    }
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
        // Since Phase 5 patch 2 Alice's node sends what she wrote on the
        // branch that lost again: here the loss itself is looked at.
        net.n("alice").keep_lost_for_test();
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
    // (with the others' help `d` is often on the right branch in time to send
    // its post again there)
    net.without_sync();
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

/// Alice's targets to `who` in every frozen fanout: (commit?, status,
/// attempts).
fn targets_to(
    net: &mut SimNet,
    who: &str,
    to: &str,
) -> Vec<(bool, inim_mls::cgka_traits::FanoutTargetStatus, u32)> {
    let endpoint = inim_mls::host::endpoint_for(&inim_mls::cgka_traits::types::MemberId::new(
        net.npub(to).to_vec(),
    ));
    net.n(who)
        .host()
        .engine
        .outbound_fanouts()
        .expect("fanouts")
        .into_iter()
        .filter_map(|f| {
            let i = f.target_index_of(&endpoint)?;
            Some((
                f.pending_kind().is_some(),
                f.target_status(i)?,
                f.target_attempt_count(i),
            ))
        })
        .collect()
}

/// V6 (ADR-021 item 8): our own router refuses a member (I2CP
/// `MessageStatus` 5 after its allowlist entry is removed, E-5). Alice's
/// router stops accepting `d` while a message of hers to `d` is still
/// unacknowledged; her node learns it from the status. Then: that message
/// and her next one end for `d` and reach the others; her rename waits for
/// `d`, unsent, without spending attempts; `d` stays at the epoch before it
/// even when Carol commits on top; in a 1:1 group with `d` Alice's message
/// and rename fail at once with `AccessRevoked`. When Alice allows `d`
/// again her rename goes out, `d` applies it and Carol's commit, every
/// member's snapshot is equal, the two ended messages never reach `d`, and
/// her next message does. A paused commit target is ended by `sync_window`
/// and not before.
#[test]
fn v6_policy_refusal_pauses_commits_and_ends_messages() {
    let names = ["a", "b", "c", "d"];
    let mut net = SimNet::new(&names, 6001).expect("net");
    // (what a member gets from others whoever refuses it: row SY11)
    net.without_sync();
    let group = found(&mut net, "a", &["b", "c", "d"], &["b", "c"]);
    let one = found(&mut net, "a", &["d"], &[]);
    assert!(net.settle(600_000).expect("settle"));
    let (ia, id) = (net.idx("a"), net.idx("d"));
    let before = epoch(&mut net, "d", &group);

    // An unacknowledged message to d when Alice's router stops accepting d.
    net.drop_filter = Some(Box::new(move |s: &inim_node::sim::Sent| {
        s.from == ia && s.to == Some(id)
    }));
    let m0 = say_now(&mut net, "a", &group, "m0 before the revocation");
    net.run_for(5_000).expect("run");
    net.revoke("a", "d");
    net.drop_filter = None;
    assert!(net.settle(900_000).expect("settle"));
    let refused_after_m0 = net.status5;
    let m1 = say_now(&mut net, "a", &group, "m1 after the revocation");
    assert!(net.settle(900_000).expect("settle"));

    // Alice renames; Carol commits on top; d posts (Alice's router drops it).
    net.call("a", |n, now| n.rename(&group, "A1", now))
        .expect("rename");
    assert!(net.settle(900_000).expect("settle"));
    let paused = targets_to(&mut net, "a", "d");
    net.call("c", |n, now| n.rename(&group, "C2", now))
        .expect("rename");
    let md = say_now(&mut net, "d", &group, "md while refused");
    // d keeps retrying its post to Alice (her router drops it silently).
    net.run_for(900_000).expect("run");
    let stuck = epoch(&mut net, "d", &group);
    let ahead = assert_snapshots_equal(&mut net, &["a", "b", "c"], &group);
    let paused_later = targets_to(&mut net, "a", "d");

    // A 1:1 group with d: refused at once, nothing staged.
    let t = net.now / 1000;
    let say_one = net.call("a", |n, now| n.send_text(&one, "to d alone", t, now));
    let rename_one = net.call("a", |n, now| n.rename(&one, "renamed", now));
    let one_epoch = epoch(&mut net, "a", &one);

    // Allowed again.
    net.allow("a", "d").expect("allow");
    assert!(net.settle(3_600_000).expect("settle"));
    let after = assert_snapshots_equal(&mut net, &["a", "b", "c", "d"], &group);
    let m2 = say_now(&mut net, "a", &group, "m2 after allowing d again");
    assert!(net.settle(900_000).expect("settle"));
    let a = net.npub("a");
    let d_has = |net: &mut SimNet, id: &str| {
        rows(net, "d", &group)
            .iter()
            .any(|r| r.author == a && r.app_event_id == id)
    };
    let (d_m0, d_m1, d_m2) = (
        d_has(&mut net, &m0),
        d_has(&mut net, &m1),
        d_has(&mut net, &m2),
    );
    let others_m0_m1: Vec<bool> = ["b", "c"]
        .iter()
        .flat_map(|w| {
            let r = rows(&mut net, w, &group);
            [m0.clone(), m1.clone()].map(|m| r.iter().any(|x| x.app_event_id == m))
        })
        .collect();
    let d = net.npub("d");
    let a_has_md = rows(&mut net, "a", &group)
        .iter()
        .any(|r| r.author == d && r.app_event_id == md);

    // sync_window ends a paused commit target, and nothing ends it before.
    net.revoke("a", "d");
    net.call("a", |n, now| n.rename(&group, "A3", now))
        .expect("rename");
    assert!(net.settle(900_000).expect("settle"));
    let start = net.now;
    net.run_until(start + inim_node::SYNC_WINDOW_MS - 3_600_000)
        .expect("run");
    net.call("a", |n, now| n.on_tick(now)).expect("tick");
    let before_window = targets_to(&mut net, "a", "d");
    net.run_until(start + inim_node::SYNC_WINDOW_MS + 120_000)
        .expect("run");
    net.call("a", |n, now| n.on_tick(now)).expect("tick");
    let after_window = targets_to(&mut net, "a", "d");

    report(&format!(
        "V6 status 5 after m0: {refused_after_m0}, in all {}; d at epoch {before} before, stuck at {stuck} while a, b, c reached {ahead}; Alice's targets to d after her rename {paused:?}, after Carol's commit {paused_later:?}; 1:1 send {:?}, rename {:?}, 1:1 epoch {one_epoch}; after allowing d: all at epoch {after}; d holds m0 {d_m0}, m1 {d_m1}, m2 {d_m2}; b, c hold m0, m1 {others_m0_m1:?}; a holds d's post {a_has_md}; paused rename target 1 h before sync_window {before_window:?}, after it {after_window:?}",
        net.status5,
        say_one.as_ref().err().map(|e| e.to_string()),
        rename_one.as_ref().err().map(|e| e.to_string()),
    ));
    assert!(refused_after_m0 >= 1);
    assert_eq!(stuck, before, "d must stay before Alice's first change");
    assert!(ahead >= before + 2);
    assert!(
        paused
            .iter()
            .all(|(commit, s, n)| *commit && s.is_outstanding() && *n == 0),
        "{paused:?}"
    );
    assert_eq!(paused, paused_later, "no attempt spent while paused");
    assert!(matches!(say_one, Err(NodeError::AccessRevoked)));
    assert!(matches!(rename_one, Err(NodeError::AccessRevoked)));
    assert_eq!(after, ahead, "d caught up with no further commit");
    assert!(!d_m0 && !d_m1 && d_m2, "{d_m0} {d_m1} {d_m2}");
    assert!(others_m0_m1.iter().all(|x| *x));
    assert!(
        before_window
            .iter()
            .any(|(commit, s, _)| *commit && s.is_outstanding()),
        "{before_window:?}"
    );
    assert!(
        after_window.iter().all(|(_, s, _)| !s.is_outstanding()),
        "{after_window:?}"
    );
    g0(&net, "v6");
}

/// V7 (D07 finding 9a): a rejoin offer follows its author's branch
/// selection (seed 1012 of V1, made deterministic). Partition {alice, carol,
/// erin} | {bob, dave}: Alice renames and invites Erin (Erin joins Alice's
/// branch A); Bob renames three times. Carol hears nothing from Bob's side;
/// Alice does after the heal: Bob's deeper branch B wins at Alice, her
/// invite is re-issued there and Erin gets a rejoin offer while keeping her
/// copy on A. With Alice unreachable Erin's query answers `Unconfirmed`
/// after 30 s; then `Current`. Carol renames three times on A: A is deeper
/// again, everyone selects it, and Erin's copy is on the selected branch.
/// Alice tells Erin the offer is withdrawn (`OFFER_STATE`): Erin no longer
/// lists it, her query answers `Withdrawn`, consent is refused, and a late
/// older state does not bring it back. All five are on one branch.
#[test]
fn v7_rejoin_offer_follows_its_author() {
    let names = ["alice", "bob", "carol", "dave", "erin"];
    let mut net = SimNet::new(&names, 7001).expect("net");
    // (Alice would tell Carol of Bob's side)
    net.without_sync();
    let group = found(
        &mut net,
        "alice",
        &["bob", "carol", "dave"],
        &["bob", "carol"],
    );
    let side: BTreeSet<usize> = ["alice", "carol", "erin"]
        .iter()
        .map(|n| net.idx(n))
        .collect();
    let (ia, ib, ic, id, ie) = (
        net.idx("alice"),
        net.idx("bob"),
        net.idx("carol"),
        net.idx("dave"),
        net.idx("erin"),
    );
    let t0 = net.now;
    net.partitions.push(Partition {
        from_ms: t0,
        until_ms: t0 + 180_000,
        side,
    });
    // Carol hears nothing from Bob's side, also after the heal.
    let cut_alice = std::rc::Rc::new(std::cell::Cell::new(false));
    let cut = cut_alice.clone();
    net.drop_filter = Some(Box::new(move |s: &inim_node::sim::Sent| {
        ((s.from == ib || s.from == id) && s.to == Some(ic))
            || (cut.get()
                && ((s.from == ia && s.to == Some(ie)) || (s.from == ie && s.to == Some(ia))))
    }));
    net.call("alice", |n, now| n.rename(&group, "from alice", now))
        .expect("rename");
    net.call("bob", |n, now| n.rename(&group, "from bob", now))
        .expect("rename");
    net.run_for(20_000).expect("run");
    let erin = net.npub("erin");
    net.call("alice", |n, now| n.invite(&group, &[erin], now))
        .expect("invite");
    net.run_for(30_000).expect("run");
    for i in 2..=3 {
        let name = format!("from bob {i}");
        net.call("bob", |n, now| n.rename(&group, &name, now))
            .expect("rename");
        net.run_for(20_000).expect("run");
    }
    net.run_until(t0 + 500_000).expect("run");
    let offers = net.n("erin").rejoin_offers(&group).expect("offers");
    let at_offer = (
        snapshot(&mut net, "alice", &group).group_name,
        snapshot(&mut net, "erin", &group).group_name,
    );
    assert_eq!(
        offers.len(),
        1,
        "Erin holds Alice's re-issued invite: {offers:?} {at_offer:?}"
    );
    assert_eq!(offers[0].welcomer, Some(net.npub("alice")));
    let w = offers[0].welcome_id.clone();
    let check = |net: &mut SimNet, w: &[u8]| {
        net.call("erin", |n, now| n.check_rejoin_offer(&group, w, now))
            .expect("check");
        net.run_for(40_000).expect("run");
        net.events("erin").into_iter().find_map(|e| match e {
            NodeEvent::OfferChecked {
                welcome_id,
                state,
                copy_ahead,
                ..
            } if welcome_id == w => Some((state, copy_ahead)),
            _ => None,
        })
    };
    cut_alice.set(true);
    let unreachable = check(&mut net, &w);
    cut_alice.set(false);
    let legit = check(&mut net, &w);

    // Carol renames three times on A: A is deeper than B again.
    for i in 1..=3 {
        let name = format!("from carol {i}");
        net.call("carol", |n, now| n.rename(&group, &name, now))
            .expect("rename");
        net.run_for(20_000).expect("run");
    }
    net.drop_filter = None;
    assert!(net.settle(1_800_000).expect("settle"));
    let epoch = assert_snapshots_equal(&mut net, &names, &group);
    let name = snapshot(&mut net, "alice", &group).group_name;
    let listed = net
        .n("erin")
        .rejoin_offers(&group)
        .expect("offers")
        .iter()
        .any(|o| o.welcome_id == w);
    let changed: Vec<bool> = net
        .events("erin")
        .into_iter()
        .filter_map(|e| match e {
            NodeEvent::RejoinOfferChanged {
                welcome_id,
                current,
                ..
            } if welcome_id == w => Some(current),
            _ => None,
        })
        .collect();
    let stale_check = check(&mut net, &w);
    let consent = net.call("erin", |n, now| n.confirm_rejoin(&group, &w, now));
    // An older state (seq 1, current) arriving late changes nothing.
    let stale = Frame::new(
        FrameType::OfferState,
        [0x77; 16],
        OfferStateBody {
            welcome: w.as_slice().try_into().expect("32"),
            state: Some((1, OfferState::Current)),
        }
        .encode()
        .expect("encode"),
    )
    .encode()
    .expect("frame");
    let alice_dest = net.nodes[ia].dest;
    net.inject(alice_dest, ie, &stale).expect("inject");
    let listed_after_stale = net
        .n("erin")
        .rejoin_offers(&group)
        .expect("offers")
        .iter()
        .any(|o| o.welcome_id == w);
    say_now(&mut net, "erin", &group, "erin never left");
    assert!(net.settle(600_000).expect("settle"));
    let reached = ["alice", "bob", "carol", "dave"]
        .iter()
        .filter(|n| {
            texts(&mut net, n, &group)
                .iter()
                .any(|(_, t)| t == "erin never left")
        })
        .count();
    report(&format!(
        "V7 at the offer Alice on \"{}\", Erin on \"{}\"; Erin's query with Alice unreachable {unreachable:?}, then {legit:?}; after Carol's three renames all five on \"{name}\" (epoch {epoch}); the offer listed {listed}, pushed changes {changed:?}, query {stale_check:?}, consent {:?}, listed after a stale state {listed_after_stale}; Erin's message reached {reached} of 4; Alice: withdrawn {}, current again {}, queries answered {}",
        at_offer.0,
        at_offer.1,
        consent.as_ref().err().map(|e| e.to_string()),
        net.n("alice").stat("offer_withdrawn"),
        net.n("alice").stat("offer_current_again"),
        net.n("alice").stat("offer_query_answered"),
    ));
    assert_eq!(unreachable.map(|x| x.0), Some(OfferCheck::Unconfirmed));
    assert_eq!(legit.map(|x| x.0), Some(OfferCheck::Current));
    assert!(name.starts_with("from carol"), "{name}");
    assert!(!listed, "the withdrawn offer is not listed");
    assert_eq!(changed, vec![false]);
    assert_eq!(stale_check.map(|x| x.0), Some(OfferCheck::Withdrawn));
    assert!(matches!(
        consent,
        Err(NodeError::Refused("offer_withdrawn"))
    ));
    assert!(!listed_after_stale);
    assert_eq!(reached, 4);
    g0(&net, "v7");
}

/// V9 (V1 run 13, `Storage(NotFound)`): a member removed while its own
/// message, queued behind its pending rename and regenerated when the rename
/// was confirmed, still waits for its first ACK. Applying its removal, the
/// engine deletes the member's queued intents (MDK
/// `prepare_local_group_termination`) but keeps the fanout that names one;
/// that fanout's first ACK must not fail the node. Every datagram takes 3 s,
/// with no loss, duplication or jitter, so the order is fixed: the removal
/// reaches d after its message went out and before the message's ACKs.
#[test]
fn v9_removed_member_gets_the_ack_of_its_regenerated_message() {
    let names = ["a", "b", "d"];
    let mut net = SimNet::new(&names, 9001).expect("net");
    let group = found(&mut net, "a", &["b", "d"], &["b", "d"]);
    assert!(net.settle(600_000).expect("settle"));
    net.faults = Faults {
        loss: 0.0,
        dup: 0.0,
        base_delay_ms: 3_000,
        jitter_ms: 0,
    };
    let t0 = net.now;
    net.call("d", |n, now| n.rename(&group, "from d", now))
        .expect("rename");
    // Queued behind d's pending rename; regenerated when it is confirmed
    // (its first ACK, at t0 + 6 s).
    let posted = say_now(&mut net, "d", &group, "d while its rename is pending");
    // b has applied d's rename (received at t0 + 3 s) and removes d; the
    // commit reaches d at t0 + 7.5 s, after d's message went out (t0 + 6 s)
    // and before its ACKs (t0 + 12 s).
    net.run_until(t0 + 4_500).expect("run");
    let d = net.npub("d");
    net.call("b", |n, now| n.remove(&group, &[d], now))
        .expect("remove");
    net.run_until(t0 + 10_000).expect("run");
    let gid = inim_mls::cgka_traits::types::GroupId::new(group.clone());
    let removed_before_ack = net
        .n("d")
        .host()
        .engine
        .group_record(&gid)
        .map(|g| g.removed)
        .unwrap_or(false);
    let named = net
        .n("d")
        .host()
        .engine
        .outbound_fanouts()
        .expect("fanouts")
        .iter()
        .filter(|f| f.queued_intent_id().is_some())
        .count();
    // The ACKs of d's message arrive (t0 + 12 s): before the fix the node
    // failed here with Host(Engine(Storage(NotFound))).
    let run = net.run_until(t0 + 20_000);
    net.faults = Faults::default();
    let settled = run.is_ok() && net.settle(3_600_000).expect("settle");
    let reached: Vec<&str> = ["a", "b"]
        .into_iter()
        .filter(|m| {
            texts(&mut net, m, &group)
                .iter()
                .any(|(_, t)| t == "d while its rename is pending")
        })
        .collect();
    let epoch = if settled {
        assert_snapshots_equal(&mut net, &["a", "b"], &group)
    } else {
        0
    };
    report(&format!(
        "V9 d removed before the ACKs of its regenerated message: {removed_before_ack}; d's fanouts naming a queued intent then: {named}; run on: {:?}; settled {settled}; d's message reached {reached:?}; a and b at epoch {epoch}; posted {}…",
        run.as_ref().err().map(|e| format!("{e:?}")),
        &posted[..8.min(posted.len())],
    ));
    assert!(removed_before_ack, "the removal must reach d first");
    assert_eq!(named, 1, "d's regenerated message waits for its ACK");
    assert!(run.is_ok(), "the ACK failed the node: {run:?}");
    assert!(settled);
    assert_eq!(reached, vec!["a", "b"]);
    g0(&net, "v9");
}

/// V13 (p3-results finding 14; CI run 50075422766, V1 seed 1016: "e missing
/// s1016 m30 c"): a member that consents to a rejoin offer gets every message
/// sent to it while it held only the offer, also when each of its engine's
/// work budgets runs out at once (a slow or loaded machine). Those messages
/// arrive while the member's copy is on the branch that lost, so its engine
/// keeps them (`TransportDeferred`) and the member ACKs them. After the
/// consent the engine applies the commit that followed the re-issued invite
/// and opens the messages of the next epoch in budgeted slices; a slice that
/// runs out schedules its group again, and the host must keep waking that
/// group until the slices are done.
#[test]
fn v13_rejoined_member_gets_what_arrived_while_it_held_the_offer() {
    let names = ["alice", "bob", "carol", "dave", "erin"];
    let mut net = SimNet::new(&names, 12_001).expect("net");
    let group = found(
        &mut net,
        "alice",
        &["bob", "carol", "dave"],
        &["bob", "carol"],
    );
    let side: BTreeSet<usize> = ["alice", "carol", "erin"]
        .iter()
        .map(|n| net.idx(n))
        .collect();
    let t0 = net.now;
    net.partitions.push(Partition {
        from_ms: t0,
        until_ms: t0 + 180_000,
        side,
    });
    // Alice's branch: a rename and Erin's invite; Bob's branch: three
    // renames, deeper, so it wins when the partition heals and Alice
    // re-issues the invite on it (a rejoin offer at Erin).
    net.call("alice", |n, now| n.rename(&group, "from alice", now))
        .expect("rename");
    net.call("bob", |n, now| n.rename(&group, "from bob", now))
        .expect("rename");
    net.run_for(20_000).expect("run");
    let erin = net.npub("erin");
    net.call("alice", |n, now| n.invite(&group, &[erin], now))
        .expect("invite");
    net.run_for(30_000).expect("run");
    for i in 2..=3 {
        let name = format!("from bob {i}");
        net.call("bob", |n, now| n.rename(&group, &name, now))
            .expect("rename");
        net.run_for(20_000).expect("run");
    }
    net.run_until(t0 + 500_000).expect("run");
    let offers = net.n("erin").rejoin_offers(&group).expect("offers");
    assert_eq!(offers.len(), 1, "Erin holds Alice's re-issued invite");
    let w = offers[0].welcome_id.clone();
    // From here every budget of Erin's engine runs out after a few readings.
    net.slow_engine("erin", 60).expect("slow engine");
    let deferred_before = net.n("erin").stat("in_transport_deferred");
    // One more commit after the re-issued invite: the messages below are
    // sent in the epoch after the one Erin's new copy will start in, so
    // after the consent her engine must apply that commit and then open them
    // (in V1 seed 1016 the commit was Alice's removal of d).
    net.call("bob", |n, now| n.rename(&group, "from bob 4", now))
        .expect("rename");
    net.run_for(20_000).expect("run");
    let mut sent = Vec::new();
    for round in 0..3 {
        for who in ["alice", "bob", "carol", "dave"] {
            let text = format!("v13 {round} {who}");
            say_now(&mut net, who, &group, &text);
            sent.push(text);
            net.run_for(2_000).expect("run");
        }
    }
    assert!(net.settle(600_000).expect("settle"));
    let deferred = net.n("erin").stat("in_transport_deferred") - deferred_before;
    // The scenario holds: the messages reached Erin while she held only the
    // offer, and they were sent in an epoch of her future copy.
    assert!(
        deferred >= sent.len() as u64,
        "deferred at Erin: {deferred}"
    );
    net.call("erin", |n, now| n.confirm_rejoin(&group, &w, now))
        .expect("consent");
    let settled = net.settle(3_600_000).expect("settle");
    let joined = net
        .n("erin")
        .host()
        .engine
        .group_record(&inim_mls::cgka_traits::types::GroupId::new(group.clone()))
        .map(|g| g.local_copy_install_epoch.0)
        .expect("Erin's copy");
    let bob_rows = rows(&mut net, "bob", &group);
    let epoch_at_bob = |text: &str| {
        bob_rows.iter().find_map(|r| {
            let app = inim_mls::cgka_traits::app_event::MarmotAppEvent::decode(&r.payload).ok()?;
            (app.content == text).then_some(r.epoch).flatten()
        })
    };
    let erin_texts = texts(&mut net, "erin", &group);
    let missing: Vec<&String> = sent
        .iter()
        .filter(|t| !erin_texts.iter().any(|(_, x)| x == *t))
        .collect();
    report(&format!(
        "V13 {} messages deferred at Erin while she held the offer ({deferred} deferred ingests), \
         her copy installed at epoch {joined}, settled {settled}; missing at Erin after consent: {missing:?}",
        sent.len()
    ));
    for t in &sent {
        if t.ends_with("bob") {
            continue;
        }
        let e = epoch_at_bob(t).expect("Bob has it");
        assert!(
            e > joined,
            "{t} at epoch {e}, not after Erin's copy ({joined})"
        );
    }
    assert!(settled);
    assert!(missing.is_empty(), "missing at Erin: {missing:?}");
    for t in &sent {
        assert_eq!(
            erin_texts.iter().filter(|(_, x)| x == t).count(),
            1,
            "{t} once at Erin"
        );
    }
    g0(&net, "v13");
}

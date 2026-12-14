//! V4 (AC-P3-D07): partition forks over INIM's binding at engine level.
//! Four members, partition {alice, carol} | {bob, dave}; the two admins
//! (alice, bob) each rename in epoch 1; each commit is confirmed by the
//! member on its side and applied there. After the heal every member is on
//! one branch and every message of that branch reaches every member.
//!
//! These scenarios once failed (results finding 1) while the binding passed
//! raw MLS bytes: a message of a branch the receiver had not adopted failed
//! inside MLS for good, so (A) it never counted as a witness and was lost if
//! the receiver later moved to its branch, and (B) a child commit arriving
//! before its parent was lost. The group wrap of ADR-021 item 1 makes such
//! a message fail to peel instead; the engine keeps it and tries it against
//! its candidate branches. The `a_*` and `b_*` tests are those cases, the
//! `control_*` tests the ones that always merged.
//!
//! Engine-level: the E-0 harness drives `cgka-engine` through the thin H1–H5
//! host (`inim_mls::host`, with INIM's peeler) over an in-memory bus with a
//! `ManualConvergenceClock` — no INIM frames, no I2P, no INIM node. A commit
//! is confirmed on its first recipient's ACK.
mod support;

use inim_mls::cgka_traits::engine::SendIntent;
use inim_mls::cgka_traits::types::GroupId;
use support::*;

const NAMES: [&str; 4] = ["alice", "bob", "carol", "dave"];

fn side_a(net: &Net, name_of: &inim_mls::cgka_traits::types::MemberId) -> bool {
    [net.id("alice"), net.id("carol")].contains(name_of)
}

/// Delivers only frames whose sender and recipient are on the same side;
/// returns the others, held back by the partition.
fn deliver_within_sides(net: &mut Net) -> Vec<Frame> {
    let mut held = Vec::new();
    for _ in 0..50 {
        let frames = net.take();
        if frames.is_empty() {
            break;
        }
        for f in frames {
            if side_a(net, &f.from) == side_a(net, &f.to) {
                net.deliver(f);
            } else {
                held.push(f);
            }
        }
    }
    held
}

/// Runs every member's convergence scheduler until nobody asks for another
/// cutoff, delivering within the sides only.
fn settle_sides(net: &mut Net, gid: &GroupId, held: &mut Vec<Frame>) {
    for _ in 0..100 {
        held.extend(deliver_within_sides(net));
        let mut wait: Option<u64> = None;
        for n in NAMES {
            let d = net
                .with(n, |h, now, out| h.advance(gid, now, out))
                .expect("advance");
            net.p(n).project();
            if let Some(d) = d {
                wait = Some(wait.map_or(d, |w: u64| w.max(d)));
            }
        }
        match wait {
            Some(d) => net.clock.advance_ms(d.max(1)),
            None => {
                held.extend(deliver_within_sides(net));
                return;
            }
        }
    }
    panic!("sides did not settle");
}

fn who(net: &Net, id: &inim_mls::cgka_traits::types::MemberId) -> &'static str {
    NAMES.into_iter().find(|n| net.id(n) == *id).unwrap_or("?")
}

fn rename(net: &mut Net, who: &str, gid: &GroupId, name: &str) {
    net.with(who, |h, now, out| {
        let intent = SendIntent::UpdateGroupData {
            group_id: gid.clone(),
            name: Some(name.into()),
            description: None,
        };
        h.commit(gid, intent, now, out)
    })
    .expect("rename");
}

fn state(net: &mut Net, gid: &GroupId) -> Vec<(String, u64, String)> {
    NAMES
        .iter()
        .map(|n| {
            let name = net.group_name(n, gid);
            let epoch = net.epoch(n, gid);
            let x = hex::encode(&net.exporter(n, gid)[..4]);
            (format!("{n}: {name}"), epoch, x)
        })
        .collect()
}

/// `apply_before_heal`: each side settles (its commit is confirmed and
/// applied by every member on that side) before the partition heals.
/// `messages`: each member posts one app message on its branch first.
fn run(apply_before_heal: bool, messages: bool) -> bool {
    run_with(apply_before_heal, if messages { &NAMES } else { &[] })
}

fn run_with(apply_before_heal: bool, posters: &[&str]) -> bool {
    run_deeper(apply_before_heal, posters, 0)
}

/// `extra`: further commits by Bob on his side (his branch deeper).
fn run_deeper(apply_before_heal: bool, posters: &[&str], extra: usize) -> bool {
    run_full(apply_before_heal, posters, extra, false)
}

/// `reverse`: the held frames arrive in reverse order at the heal (a later
/// commit of the rival branch before its parent).
fn run_full(apply_before_heal: bool, posters: &[&str], extra: usize, reverse: bool) -> bool {
    run_all(apply_before_heal, posters, extra, reverse, false)
}

/// `staggered`: at the heal each held frame is delivered on its own and
/// every member converges before the next one (a slow redelivery).
fn run_all(
    apply_before_heal: bool,
    posters: &[&str],
    extra: usize,
    reverse: bool,
    staggered: bool,
) -> bool {
    let messages = !posters.is_empty();
    let mut net = Net::new(&NAMES);
    let gid = net.found("alice", &["bob", "carol", "dave"], &["bob"]);
    let mut held = Vec::new();
    rename(&mut net, "alice", &gid, "from alice");
    rename(&mut net, "bob", &gid, "from bob");
    if apply_before_heal {
        settle_sides(&mut net, &gid, &mut held);
        for i in 0..extra {
            rename(&mut net, "bob", &gid, &format!("from bob {}", i + 2));
            settle_sides(&mut net, &gid, &mut held);
        }
        if messages {
            let t = 1_765_000_100;
            for (i, n) in posters.iter().enumerate() {
                net.say(n, &gid, t + i as u64, &format!("{n} on its branch"));
            }
            settle_sides(&mut net, &gid, &mut held);
        }
    } else {
        held.extend(deliver_within_sides(&mut net));
    }
    let before = state(&mut net, &gid);
    // Heal: everything held back is delivered, then everyone converges.
    net.clock.advance_ms(60_000);
    let mut outcomes = Vec::new();
    if reverse {
        held.reverse();
    }
    for f in held {
        let kind = match &f.msg.envelope {
            inim_mls::cgka_traits::transport::TransportEnvelope::GroupMessage { .. } => "group",
            inim_mls::cgka_traits::transport::TransportEnvelope::Welcome { .. } => "welcome",
        };
        let (from, to) = (who(&net, &f.from), who(&net, &f.to));
        let r = net.deliver(f);
        outcomes.push(format!("{from}->{to} {kind}: {r:?}"));
        if staggered {
            net.settle(&gid);
            net.clock.advance_ms(5_000);
        }
    }
    net.settle(&gid);
    let after = state(&mut net, &gid);
    let merged = after.iter().all(|(n, e, x)| {
        n.split(": ").nth(1) == after[0].0.split(": ").nth(1)
            && *e == after[0].1
            && *x == after[0].2
    });
    let lifecycle: Vec<String> = NAMES
        .iter()
        .map(|n| {
            format!(
                "{:?}",
                net.p(n)
                    .h()
                    .engine
                    .group_authority(&gid)
                    .map(|a| a.lifecycle)
                    .ok()
            )
        })
        .collect();
    report(&format!(
        "fork apply_before_heal={apply_before_heal} posters={posters:?} extra={extra} reverse={reverse} staggered={staggered}: merged={merged}\n  before heal {before:?}\n  at heal     {outcomes:#?}\n  after heal  {after:?}\n  lifecycle   {lifecycle:?}"
    ));
    merged
}

/// One heal step: deliver the `nth` held frame `from`→`to`, let every member
/// converge, then let `gap_ms` pass (`settle` between steps mirrors a node
/// that keeps running its scheduler while the network is quiet).
struct Step(&'static str, &'static str, usize, u64);

/// The fork of [`run_deeper`] (`posters` = alice, Bob one commit deeper),
/// healed frame by frame in the order given.
/// Held frames per pair, in creation order: alice→x: [0] her commit,
/// [1] her app message; bob→x: [0] commit 1, [1] commit 2.
fn run_schedule(label: &str, steps: &[Step]) -> bool {
    let mut net = Net::new(&NAMES);
    let gid = net.found("alice", &["bob", "carol", "dave"], &["bob"]);
    let mut held = Vec::new();
    rename(&mut net, "alice", &gid, "from alice");
    rename(&mut net, "bob", &gid, "from bob");
    settle_sides(&mut net, &gid, &mut held);
    rename(&mut net, "bob", &gid, "from bob 2");
    settle_sides(&mut net, &gid, &mut held);
    net.say("alice", &gid, 1_765_000_100, "alice on its branch");
    settle_sides(&mut net, &gid, &mut held);
    let before = state(&mut net, &gid);
    net.clock.advance_ms(60_000);
    let mut outcomes = Vec::new();
    let pairs: Vec<(&str, &str)> = held
        .iter()
        .map(|x| (who(&net, &x.from), who(&net, &x.to)))
        .collect();
    let mut held: Vec<Option<Frame>> = held.into_iter().map(Some).collect();
    for Step(from, to, nth, gap) in steps {
        let pos = pairs
            .iter()
            .enumerate()
            .filter(|(_, p)| **p == (*from, *to))
            .nth(*nth)
            .map(|(i, _)| i)
            .unwrap_or_else(|| panic!("no held frame {from}->{to} #{nth}"));
        let frame = held[pos]
            .take()
            .unwrap_or_else(|| panic!("held frame {from}->{to} #{nth} already delivered"));
        let r = net.deliver(frame);
        outcomes.push(format!("{from}->{to} #{nth}: {r:?}"));
        net.settle(&gid);
        net.clock.advance_ms(*gap);
        net.settle(&gid);
    }
    for f in held.into_iter().flatten() {
        let (from, to) = (who(&net, &f.from), who(&net, &f.to));
        let r = net.deliver(f);
        outcomes.push(format!("{from}->{to} (rest): {r:?}"));
    }
    net.settle(&gid);
    let after = state(&mut net, &gid);
    let merged = after.iter().all(|(n, e, x)| {
        n.split(": ").nth(1) == after[0].0.split(": ").nth(1)
            && *e == after[0].1
            && *x == after[0].2
    });
    report(&format!(
        "fork {label}: merged={merged}\n  before heal {before:?}\n  at heal     {outcomes:#?}\n  after heal  {after:?}"
    ));
    merged
}

/// Like [`run_schedule`], but in real time the way a node runs: each held
/// frame is delivered at its own time (ms after the heal), and each member's
/// convergence scheduler runs only when the delay it asked for has passed
/// (H5), not right after every delivery.
fn run_timed(label: &str, steps: &[(&'static str, &'static str, usize, u64)]) -> bool {
    let mut net = Net::new(&NAMES);
    let gid = net.found("alice", &["bob", "carol", "dave"], &["bob"]);
    let mut held = Vec::new();
    rename(&mut net, "alice", &gid, "from alice");
    rename(&mut net, "bob", &gid, "from bob");
    settle_sides(&mut net, &gid, &mut held);
    rename(&mut net, "bob", &gid, "from bob 2");
    settle_sides(&mut net, &gid, &mut held);
    net.say("alice", &gid, 1_765_000_100, "alice on its branch");
    settle_sides(&mut net, &gid, &mut held);
    net.clock.advance_ms(60_000);
    let pairs: Vec<(&str, &str)> = held
        .iter()
        .map(|x| (who(&net, &x.from), who(&net, &x.to)))
        .collect();
    let mut held: Vec<Option<Frame>> = held.into_iter().map(Some).collect();
    let mut plan: Vec<(u64, usize)> = steps
        .iter()
        .map(|(from, to, nth, at)| {
            let pos = pairs
                .iter()
                .enumerate()
                .filter(|(_, p)| **p == (*from, *to))
                .nth(*nth)
                .map(|(i, _)| i)
                .unwrap_or_else(|| panic!("no held frame {from}->{to} #{nth}"));
            (*at, pos)
        })
        .collect();
    plan.sort();
    let mut wakes: std::collections::BTreeMap<&str, u64> = Default::default();
    let mut t = 0u64;
    let mut outcomes = Vec::new();
    let mut plan = plan.into_iter().peekable();
    loop {
        let next_wake = wakes.values().min().copied();
        let next_plan = plan.peek().map(|(at, _)| *at);
        let next = match (next_wake, next_plan) {
            (None, None) => break,
            (a, b) => a.unwrap_or(u64::MAX).min(b.unwrap_or(u64::MAX)),
        };
        net.clock.advance_ms(next - t);
        t = next;
        let mut due: Vec<&str> = wakes
            .iter()
            .filter(|(_, w)| **w <= t)
            .map(|(n, _)| *n)
            .collect();
        wakes.retain(|_, w| *w > t);
        while plan.peek().is_some_and(|(at, _)| *at <= t) {
            let (_, pos) = plan.next().expect("peeked");
            let f = held[pos].take().expect("frame");
            let to = who(&net, &f.to);
            let from = who(&net, &f.from);
            let r = net.deliver(f);
            outcomes.push(format!("t={t} {from}->{to}: {r:?}"));
            due.push(to);
        }
        for n in due {
            let d = net
                .with(n, |h, now, out| h.advance(&gid, now, out))
                .expect("advance");
            net.p(n).project();
            if let Some(d) = d {
                wakes.insert(n, t + d.max(1));
                outcomes.push(format!("t={t} {n} asks for a cutoff in {d} ms"));
            }
        }
        net.deliver_all();
    }
    let after = state(&mut net, &gid);
    let merged = after.iter().all(|(n, e, x)| {
        n.split(": ").nth(1) == after[0].0.split(": ").nth(1)
            && *e == after[0].1
            && *x == after[0].2
    });
    report(&format!(
        "fork {label}: merged={merged}\n  at heal     {outcomes:#?}\n  after heal  {after:?}"
    ));
    merged
}

// ---------------------------------------------------------------- A

/// A: everyone posts one message on its branch during the partition.
#[test]
fn a_messages_on_both_branches() {
    assert!(run(true, true));
}

/// A: one message, on the branch the tie-break does not pick (carol, on
/// alice's side). Bob and Dave cannot open it under their branch; with raw
/// MLS bytes it failed for good and the group stayed split, with the wrap
/// it is kept, counts as a witness for Alice's branch, and all merge.
#[test]
fn a_one_message_on_the_tie_break_losing_branch() {
    assert!(run_with(true, &["carol"]));
}

// ---------------------------------------------------------------- B

/// B: Bob's branch is one commit deeper; at the heal its second commit
/// reaches Alice and Carol before its first, each member converging in
/// between (as a node does while it waits for the rest). With raw MLS bytes
/// the child was dropped and the group stayed split.
#[test]
fn b_child_commit_before_its_parent() {
    assert!(run_schedule(
        "child first",
        &[
            Step("alice", "dave", 1, 0),
            Step("alice", "bob", 1, 0),
            Step("bob", "alice", 1, 0),
            Step("bob", "carol", 1, 0),
            Step("bob", "alice", 0, 0),
            Step("bob", "carol", 0, 0),
        ],
    ));
}

/// B, the arrival times of an INIM node run (child first, parent 40–53 s
/// later).
#[test]
fn b_child_first_node_timing() {
    assert!(run_timed(
        "child first, node timing",
        &[
            ("alice", "dave", 1, 0),
            ("bob", "alice", 1, 11_000),
            ("bob", "carol", 1, 11_015),
            ("alice", "bob", 1, 26_000),
            ("bob", "alice", 0, 51_500),
            ("bob", "carol", 0, 64_300),
            ("alice", "dave", 0, 73_000),
            ("alice", "bob", 0, 82_600),
        ],
    ));
}

/// A message on the branch that wins, delivered to members still on the
/// other branch before they switch. `deeper`: Bob's branch is one commit
/// deeper (the message is in a later epoch than theirs); otherwise the
/// branches have equal depth and Bob's wins the tie-break (the message is
/// in the same epoch number as theirs).
fn winning_branch_message(deeper: bool) -> bool {
    let mut net = Net::new(&NAMES);
    let gid = net.found("alice", &["bob", "carol", "dave"], &["bob"]);
    let mut held = Vec::new();
    rename(&mut net, "alice", &gid, "from alice");
    rename(&mut net, "bob", &gid, "from bob");
    settle_sides(&mut net, &gid, &mut held);
    let winner = if deeper {
        rename(&mut net, "bob", &gid, "from bob 2");
        settle_sides(&mut net, &gid, &mut held);
        "from bob 2"
    } else {
        "from bob"
    };
    net.say("dave", &gid, 1_765_000_100, "dave on the winning branch");
    settle_sides(&mut net, &gid, &mut held);
    net.clock.advance_ms(60_000);
    // Dave's message first, then the commits (parents first).
    held.sort_by_key(|f| who(&net, &f.from) != "dave");
    let mut outcomes = Vec::new();
    for f in held {
        let (from, to) = (who(&net, &f.from), who(&net, &f.to));
        let r = net.deliver(f);
        outcomes.push(format!("{from}->{to}: {r:?}"));
        net.settle(&gid);
    }
    let after = state(&mut net, &gid);
    let has: Vec<(&str, bool)> = ["alice", "carol"]
        .into_iter()
        .map(|n| (n, net.p(n).has("dave on the winning branch")))
        .collect();
    report(&format!(
        "winning-branch message, deeper={deeper}: after heal {after:?}; has Dave's message {has:?}\n  at heal {outcomes:#?}"
    ));
    assert!(
        after.iter().all(|(n, _, _)| n.ends_with(winner)),
        "{after:?}"
    );
    has.iter().all(|(_, h)| *h)
}

/// A, the other side of it: Dave posts on Bob's branch, which wins the
/// tie-break. His message reaches Alice and Carol while they are still on
/// Alice's branch (same epoch number). With raw MLS bytes it failed for
/// good (`Ignored{InvalidEncoding}`, a redelivery a `Duplicate`) and was
/// lost at both after they moved; with the wrap it is kept and processed
/// after the move.
#[test]
fn a_message_on_the_winning_branch_after_the_switch() {
    assert!(winning_branch_message(false));
}

// ---------------------------------------------------------- controls

/// Control: no application messages: merges (on Bob's branch).
#[test]
fn control_no_messages() {
    assert!(run(true, false));
}

/// Control: the partition heals before either side applies its commit.
#[test]
fn control_healed_before_apply() {
    assert!(run(false, false));
}

/// Control: one message, on the branch the tie-break picks (dave): merges.
#[test]
fn control_one_message_on_the_tie_break_winning_branch() {
    assert!(run_with(true, &["dave"]));
}

/// Control: Bob's branch one commit deeper, Alice posts on hers: merges on
/// Bob's (the depth wins; one witness is no quorum).
#[test]
fn control_deeper_rival() {
    assert!(run_deeper(true, &["alice"], 1));
}

/// Control: a message on the winning branch in a later epoch than the
/// receivers' is buffered (`Buffered{epoch}`) and processed after they
/// switch.
#[test]
fn control_message_on_the_deeper_winning_branch_kept() {
    assert!(winning_branch_message(true));
}

/// Control: child before parent, both delivered before any pass: merges.
#[test]
fn control_child_before_parent_in_one_pass() {
    assert!(run_full(true, &[], 1, true));
}

/// Control: parent first, then the child, each member converging in
/// between: the parent loses at first, the child brings its branch back.
#[test]
fn control_parent_first_one_at_a_time() {
    assert!(run_all(true, &["alice"], 1, false, true));
}

/// Control: the arrival times of an INIM node run with the parent first.
#[test]
fn control_parent_first_node_timing() {
    assert!(run_timed(
        "parent first, node timing",
        &[
            ("alice", "dave", 1, 0),
            ("alice", "bob", 1, 600),
            ("bob", "alice", 0, 44_400),
            ("bob", "carol", 0, 48_000),
            ("alice", "dave", 0, 56_500),
            ("bob", "alice", 1, 58_200),
            ("alice", "bob", 0, 60_300),
            ("bob", "carol", 1, 67_800),
        ],
    ));
}

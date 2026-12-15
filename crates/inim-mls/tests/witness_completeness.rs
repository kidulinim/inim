//! V8 (AC-P3-D07, results finding 9b): branch selection must depend on the
//! messages a member received, not on which of them it delivered before a
//! reorg. Partition {a, c} | {b, d}, a fork in epoch 1 with application
//! messages from two senders on each side (a witness quorum on both
//! branches); A goes one commit deeper. `d` alone hears side A and moves to
//! it, so it has delivered B's messages and a reorg withdrew them; `b`, not
//! hearing A, makes B two commits deeper and `d` hears that too. After the
//! heal every member holds the same messages and must select the same
//! branch. MDK v0.23.0 dropped a withdrawn message from the witnesses of the
//! member that had delivered it, so `d` weighed B differently from the
//! others and stayed apart for good; INIM's fork (ADR-022,
//! docs/patches/mdk/0001-witness-completeness.patch) keeps it a witness.
//!
//! Engine level: the E-0 harness drives `cgka-engine` through the H1–H5
//! host (`inim_mls::host`, with INIM's peeler) over an in-memory bus.
mod support;

use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::engine::SendIntent;
use inim_mls::cgka_traits::types::GroupId;
use support::*;

const NAMES: [&str; 4] = ["a", "b", "c", "d"];

fn name_of(net: &Net, id: &inim_mls::cgka_traits::types::MemberId) -> &'static str {
    NAMES.into_iter().find(|n| net.id(n) == *id).unwrap_or("?")
}

/// Delivers frames allowed by `ok(from, to)`, converging every member,
/// until quiet; frames not allowed are added to `held`.
fn run(net: &mut Net, gid: &GroupId, held: &mut Vec<Frame>, ok: &dyn Fn(&str, &str) -> bool) {
    // First the held frames that are now allowed.
    let mut keep = Vec::new();
    for f in std::mem::take(held) {
        let (from, to) = (name_of(net, &f.from), name_of(net, &f.to));
        if ok(from, to) {
            net.queue.push_back(f);
        } else {
            keep.push(f);
        }
    }
    *held = keep;
    for _ in 0..200 {
        for _ in 0..50 {
            let frames = net.take();
            if frames.is_empty() {
                break;
            }
            for f in frames {
                let (from, to) = (name_of(net, &f.from), name_of(net, &f.to));
                if ok(from, to) {
                    net.deliver(f);
                } else {
                    held.push(f);
                }
            }
        }
        let mut wait: Option<u64> = None;
        for n in NAMES {
            if net.p(n).h().engine.epoch(gid).is_err() {
                continue;
            }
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
                if net.queue.is_empty() {
                    return;
                }
            }
        }
    }
    panic!("did not settle");
}

fn rename(net: &mut Net, who: &str, gid: &GroupId, name: &str) {
    net.with(who, |h, now, out| {
        h.commit(
            gid,
            SendIntent::UpdateGroupData {
                group_id: gid.clone(),
                name: Some(name.into()),
                description: None,
            },
            now,
            out,
        )
    })
    .expect("rename");
}

fn state(net: &mut Net, gid: &GroupId) -> Vec<String> {
    NAMES
        .iter()
        .map(|n| {
            let name = net.group_name(n, gid);
            let epoch = net.epoch(n, gid);
            format!("{n}: {name}@{epoch}")
        })
        .collect()
}

#[test]
fn v8_same_messages_select_the_same_branch() {
    let mut net = Net::new(&NAMES);
    let gid = net.found("a", &["b", "c", "d"], &["b"]);
    let mut held = Vec::new();
    let sides = |x: &str| x == "a" || x == "c";
    let part = move |f: &str, t: &str| sides(f) == sides(t);
    // Fork in epoch 1, with app witnesses on both sides at epoch 2.
    rename(&mut net, "a", &gid, "A1");
    rename(&mut net, "b", &gid, "B1");
    run(&mut net, &gid, &mut held, &part);
    net.say("a", &gid, 1_765_000_101, "a@A2");
    net.say("c", &gid, 1_765_000_102, "c@A2");
    net.say("b", &gid, 1_765_000_103, "b@B2");
    net.say("d", &gid, 1_765_000_104, "d@B2");
    run(&mut net, &gid, &mut held, &part);
    // A one commit deeper.
    rename(&mut net, "a", &gid, "A2");
    run(&mut net, &gid, &mut held, &part);
    // d hears side A (and answers it); b still does not.
    let d_hears = move |f: &str, t: &str| part(f, t) || (t == "d") || (f == "d");
    run(&mut net, &gid, &mut held, &d_hears);
    // b, not hearing A, makes B two commits deeper (three in all); d hears them.
    let b_d =
        move |f: &str, t: &str| d_hears(f, t) && !(f == "d" && sides(t)) || (f == "b" && t == "d");
    rename(&mut net, "b", &gid, "B2");
    run(&mut net, &gid, &mut held, &b_d);
    rename(&mut net, "b", &gid, "B3");
    run(&mut net, &gid, &mut held, &b_d);
    let before = state(&mut net, &gid);
    // Heal.
    let all = |_: &str, _: &str| true;
    run(&mut net, &gid, &mut held, &all);
    net.clock.advance_ms(60_000);
    run(&mut net, &gid, &mut held, &all);
    let after = state(&mut net, &gid);
    report(&format!(
        "V8 before the heal {before:?}; after it {after:?}"
    ));
    assert!(
        after
            .iter()
            .all(|s| s.split_once(": ").map(|x| x.1) == after[0].split_once(": ").map(|x| x.1)),
        "members holding the same messages select the same branch: {after:?}"
    );
}

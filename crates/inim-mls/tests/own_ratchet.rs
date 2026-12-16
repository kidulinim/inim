//! V10 (AC-P3-D07, results finding 12): a member that sent in an epoch, left
//! that branch on witnesses and came back to the same epoch is heard again.
//! Partition {a, c} | {b, d}, a fork in epoch 1, both branches one commit
//! deep. `d` sends on B; side A alone has a witness quorum (a and c), so `d`
//! moves to A; then `b` writes on B, B reaches the quorum too (with `d`'s
//! withdrawn message, ADR-022 P-1), a full tie goes to B's smaller committer,
//! and `d` is back in the epoch it sent in. MDK rebuilt that epoch from its
//! epoch-entry snapshot, which restarted `d`'s sender ratchet: its next
//! message reused the first one's generation and `b` refused it
//! (`Ignored { InvalidEncoding }`, OpenMLS `SecretReuseError`); the message
//! after it arrived. INIM's fork patch 0002 (ADR-022 P-2) moves the ratchet
//! past what the member already sent in that epoch.
//!
//! Engine level: the E-0 harness drives `cgka-engine` through the H1–H5
//! host (`inim_mls::host`, with INIM's peeler) over an in-memory bus.
mod support;

use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::engine::SendIntent;
use inim_mls::cgka_traits::ingest::IngestOutcome;
use inim_mls::cgka_traits::types::GroupId;
use inim_mls::host::Received;
use support::*;

const NAMES: [&str; 4] = ["a", "b", "c", "d"];

fn name_of(net: &Net, id: &inim_mls::cgka_traits::types::MemberId) -> &'static str {
    NAMES.into_iter().find(|n| net.id(n) == *id).unwrap_or("?")
}

/// Delivers frames allowed by `ok(from, to)`, converging every member,
/// until quiet; frames not allowed are added to `held`. Returns the engine
/// outcomes other than `Processed` and `Buffered`, as `from->to: outcome`.
fn run(
    net: &mut Net,
    gid: &GroupId,
    held: &mut Vec<Frame>,
    ok: &dyn Fn(&str, &str) -> bool,
) -> Vec<String> {
    let mut refused = Vec::new();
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
                if !ok(from, to) {
                    held.push(f);
                    continue;
                }
                if let Some(Received::Ingested(o)) = net.deliver(f)
                    && !matches!(
                        o,
                        IngestOutcome::Processed
                            | IngestOutcome::Buffered { .. }
                            | IngestOutcome::TransportDeferred { .. }
                    )
                {
                    refused.push(format!("{from}->{to}: {o:?}"));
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
                    return refused;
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

#[test]
fn v10_a_member_back_in_an_epoch_it_sent_in_is_heard() {
    let mut net = Net::new(&NAMES);
    let gid = net.found("a", &["b", "c", "d"], &["b", "c"]);
    // A full tie goes to the smaller committer: A's must be larger than b's.
    let b = net.id("b");
    let a_committer = ["a", "c"]
        .into_iter()
        .find(|n| net.id(n).as_slice() > b.as_slice())
        .expect("a or c has a larger id than b");
    let mut held = Vec::new();
    let sides = |x: &str| x == "a" || x == "c";
    let part = move |f: &str, t: &str| sides(f) == sides(t);
    rename(&mut net, a_committer, &gid, "A1");
    rename(&mut net, "b", &gid, "B1");
    run(&mut net, &gid, &mut held, &part);
    net.say("d", &gid, 1_765_000_101, "d first on B");
    run(&mut net, &gid, &mut held, &part);
    net.say("a", &gid, 1_765_000_102, "a on A");
    net.say("c", &gid, 1_765_000_103, "c on A");
    run(&mut net, &gid, &mut held, &part);
    // d hears side A only: A alone has the quorum, d moves there.
    let d_hears_a = move |f: &str, t: &str| part(f, t) || (t == "d" && sides(f));
    run(&mut net, &gid, &mut held, &d_hears_a);
    let moved = net.group_name("d", &gid);
    // b writes on B: B has the quorum too, the tie goes to B.
    net.say("b", &gid, 1_765_000_104, "b on B");
    run(&mut net, &gid, &mut held, &d_hears_a);
    let back = (net.group_name("d", &gid), net.epoch("d", &gid));
    net.say("d", &gid, 1_765_000_105, "d again on B");
    net.say("d", &gid, 1_765_000_106, "d third on B");
    let refused = run(&mut net, &gid, &mut held, &d_hears_a);
    let heard: Vec<bool> = ["d first on B", "d again on B", "d third on B"]
        .iter()
        .map(|t| net.p("b").has(t))
        .collect();
    report(&format!(
        "V10 d moved to {moved}, came back to {} at epoch {}; b heard d's first, second and third: {heard:?}; refused {refused:?}",
        back.0, back.1
    ));
    assert_eq!(moved, "A1", "d moves to the branch with the quorum");
    assert_eq!(back.0, "B1", "d comes back to the same epoch of B");
    assert_eq!(heard, vec![true, true, true], "refused: {refused:?}");
    assert!(refused.is_empty(), "{refused:?}");
}

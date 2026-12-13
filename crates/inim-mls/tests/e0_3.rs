//! E0-3: concurrent commits converge with no INIM code beyond delivery and
//! `advance`. Criteria: docs/plans/e0-test-matrix.md.

mod support;

use inim_mls::cgka_traits::engine::{GroupEvent, SendIntent};
use inim_mls::cgka_traits::types::GroupId;
use support::{Frame, Net, assert_no_nostr_routing, assert_no_urls, bus_blobs};

fn rename(net: &mut Net, who: &str, gid: &GroupId, name: &str) {
    let staged = net
        .with(who, |h, now, out| {
            h.commit(
                gid,
                SendIntent::UpdateGroupData {
                    group_id: gid.clone(),
                    name: Some(name.to_owned()),
                    description: None,
                },
                now,
                out,
            )
        })
        .expect("rename");
    assert!(staged.is_some(), "{who}'s rename produced a commit");
}

#[test]
fn e0_3_concurrent_commits_converge() {
    let mut net = Net::new(&["alice", "bob", "carol"]);
    let gid = net.found("alice", &["bob", "carol"], &["bob"]);
    let start = net.epoch("alice", &gid);

    // Same epoch, neither has seen the other's commit.
    rename(&mut net, "alice", &gid, "from alice");
    rename(&mut net, "bob", &gid, "from bob");
    let frames = net.take();
    let (alice_id, bob_id, carol_id) = (net.id("alice"), net.id("bob"), net.id("carol"));
    let pick = |from: &_, to: &_| -> Frame {
        frames
            .iter()
            .find(|f| &f.from == from && &f.to == to)
            .expect("frame")
            .clone()
    };
    // Carol: Bob's first, then Alice's. Bob and Alice: each other's.
    net.deliver(pick(&bob_id, &carol_id));
    net.deliver(pick(&alice_id, &carol_id));
    net.deliver(pick(&alice_id, &bob_id));
    net.deliver(pick(&bob_id, &alice_id));
    net.settle(&gid);

    let names: Vec<String> = ["alice", "bob", "carol"]
        .iter()
        .map(|p| net.group_name(p, &gid))
        .collect();
    let epochs: Vec<u64> = ["alice", "bob", "carol"]
        .iter()
        .map(|p| net.epoch(p, &gid))
        .collect();
    let exporters: Vec<Vec<u8>> = ["alice", "bob", "carol"]
        .iter()
        .map(|p| net.exporter(p, &gid))
        .collect();
    support::report(&format!(
        "E0-3 names {names:?}, epochs {epochs:?} (start {start}), wakeups the engine asked for (ms): {:?}",
        net.delays
    ));
    assert!(names.iter().all(|n| n == &names[0]), "same name everywhere");
    assert!(names[0] == "from alice" || names[0] == "from bob");
    assert!(
        epochs.iter().all(|e| *e == epochs[0]) && epochs[0] > start,
        "same, advanced epoch"
    );
    assert!(
        exporters.iter().all(|e| e == &exporters[0]),
        "equal exporter secrets"
    );
    for p in ["alice", "bob", "carol"] {
        assert!(
            !net.p(p)
                .events
                .iter()
                .any(|e| matches!(e, GroupEvent::GroupUnrecoverable { .. })),
            "{p}: no unrecoverable group"
        );
    }

    for (i, p) in ["alice", "bob", "carol"].iter().enumerate() {
        net.say(p, &gid, 500 + i as u64, &format!("after merge from {p}"));
    }
    net.settle(&gid);
    for p in ["alice", "bob", "carol"] {
        for q in ["alice", "bob", "carol"] {
            if p != q {
                assert!(
                    net.p(p).has(&format!("after merge from {q}")),
                    "{p} reads {q}"
                );
            }
        }
    }
    for p in ["alice", "bob", "carol"] {
        assert_no_nostr_routing(&mut net, p, &gid);
    }
    assert_no_urls(&bus_blobs(&net));
}

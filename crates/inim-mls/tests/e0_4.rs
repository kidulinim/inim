//! E0-4a–d: restart at each boundary of the host contract (H1–H4) on
//! encrypted file-backed engine databases. A "crash" drops every handle
//! without finishing anything; E0-4e (SIGKILL) is in e0_4_kill.rs.
//! Criteria: docs/plans/e0-test-matrix.md.

mod support;

use inim_mls::cgka_traits::engine::{CgkaEngine, GroupEvent, SendIntent};
use inim_mls::cgka_traits::types::GroupId;
use support::{Net, assert_no_nostr_routing, assert_no_urls, bus_blobs};

fn rename_intent(gid: &GroupId, name: &str) -> SendIntent {
    SendIntent::UpdateGroupData {
        group_id: gid.clone(),
        name: Some(name.to_owned()),
        description: None,
    }
}

fn chat_both_ways(net: &mut Net, gid: &GroupId, tag: &str, at: u64) {
    net.say("alice", gid, at, &format!("{tag} from alice"));
    net.say("bob", gid, at + 1, &format!("{tag} from bob"));
    net.settle(gid);
    assert!(
        net.p("bob").has(&format!("{tag} from alice")),
        "bob reads alice ({tag})"
    );
    assert!(
        net.p("alice").has(&format!("{tag} from bob")),
        "alice reads bob ({tag})"
    );
}

fn assert_in_sync(net: &mut Net, gid: &GroupId) {
    assert_eq!(net.epoch("alice", gid), net.epoch("bob", gid), "epochs");
    assert_eq!(
        net.exporter("alice", gid),
        net.exporter("bob", gid),
        "exporter secrets"
    );
    assert_eq!(
        net.group_name("alice", gid),
        net.group_name("bob", gid),
        "names"
    );
    for p in ["alice", "bob"] {
        assert!(
            !net.p(p)
                .events
                .iter()
                .any(|e| matches!(e, GroupEvent::GroupUnrecoverable { .. })),
            "{p}: no unrecoverable group"
        );
        assert!(
            net.p(p).sink_calls.values().all(|n| *n == 1),
            "{p}: each message projected once"
        );
    }
}

#[test]
fn e0_4a_restart_after_ingest_before_projection() {
    let mut net = Net::new(&["alice", "bob"]);
    let gid = net.found("alice", &["bob"], &[]);
    let app_id = net.say("alice", &gid, 10, "m1");
    let frame = net.take().pop().expect("frame to bob");

    // Bob ingests (engine commits), then stops before projecting and ACKing.
    let r = net
        .p("bob")
        .h()
        .receive(frame.msg.clone())
        .expect("receive");
    assert!(r.ackable());
    net.crash("bob");
    assert!(!net.p("bob").has("m1"));
    net.start("bob"); // H4 projects the engine's pending events
    assert!(net.p("bob").has("m1"), "projected after restart");
    // The same frame again (the sender never got an ACK and retries).
    let again = net.deliver(frame).expect("delivered");
    support::report(&format!("E0-4a duplicate frame outcome: {again:?}"));
    net.settle(&gid);
    assert_eq!(
        net.p("bob").sink_calls.get(&app_id),
        Some(&1),
        "projected exactly once"
    );

    // A commit delivered again after a restart does not change the epoch.
    net.with("alice", |h, now, out| {
        h.commit(&gid, rename_intent(&gid, "r1"), now, out)
    })
    .expect("rename");
    let commit = net.queue.front().expect("commit frame").clone();
    net.settle(&gid);
    let epoch = net.epoch("bob", &gid);
    net.restart("bob");
    net.deliver(commit);
    net.settle(&gid);
    assert_eq!(
        net.epoch("bob", &gid),
        epoch,
        "re-delivered commit not applied twice"
    );
    assert_in_sync(&mut net, &gid);
    chat_both_ways(&mut net, &gid, "4a", 20);
}

#[test]
fn e0_4b_crash_after_send_before_freeze() {
    let mut net = Net::new(&["alice", "bob"]);
    let gid = net.found("alice", &["bob"], &[]);
    let start = net.epoch("alice", &gid);
    let sent_before = net.log.len();

    // The engine made the commit; the process stops before H1.
    let r = net
        .p("alice")
        .h()
        .engine
        .send(rename_intent(&gid, "lost"))
        .expect("send");
    assert!(format!("{r:?}").starts_with("GroupEvolution"), "{r:?}");
    net.crash("alice");
    net.start("alice");
    let recovered = net
        .p("alice")
        .events
        .iter()
        .any(|e| matches!(e, GroupEvent::PendingCommitRecovered { .. }));
    assert!(
        recovered,
        "PendingCommitRecovered: {:?}",
        net.p("alice").events
    );
    assert_eq!(net.epoch("alice", &gid), start, "epoch back");
    assert_eq!(net.log.len(), sent_before, "nothing was transmitted");
    assert!(
        net.p("alice")
            .h()
            .engine
            .outbound_fanouts()
            .expect("fanouts")
            .is_empty()
    );

    net.with("alice", |h, now, out| {
        h.commit(&gid, rename_intent(&gid, "second try"), now, out)
    })
    .expect("rename");
    net.settle(&gid);
    assert_eq!(net.group_name("bob", &gid), "second try");
    assert_in_sync(&mut net, &gid);
    chat_both_ways(&mut net, &gid, "4b", 30);
}

#[test]
fn e0_4c_crash_after_freeze_and_send_before_confirm() {
    let mut net = Net::new(&["alice", "bob"]);
    let gid = net.found("alice", &["bob"], &[]);
    let start = net.epoch("alice", &gid);

    net.with("alice", |h, now, out| {
        h.commit(&gid, rename_intent(&gid, "kept"), now, out)
    })
    .expect("rename");
    let first = net.take().pop().expect("commit frame");
    net.crash("alice"); // before any ACK
    net.deliver(first.clone()); // Bob takes it; the ACK is lost
    net.settle(&gid); // only Bob runs: he applies it
    assert_eq!(net.group_name("bob", &gid), "kept");
    assert_eq!(net.epoch("bob", &gid), start + 1);

    net.start("alice"); // H4
    assert!(
        !net.p("alice")
            .events
            .iter()
            .any(|e| matches!(e, GroupEvent::PendingCommitRecovered { .. })),
        "the frozen commit is kept, not rolled back"
    );
    let resent: Vec<_> = net.queue.iter().cloned().collect();
    assert_eq!(resent.len(), 1, "one re-send");
    assert_eq!(resent[0].msg.id, first.msg.id, "same transport id");
    assert_eq!(resent[0].msg.payload, first.msg.payload, "identical bytes");
    net.settle(&gid); // Bob: duplicate; ACK → Alice confirms
    assert_eq!(net.epoch("alice", &gid), start + 1);
    assert!(
        net.p("alice")
            .h()
            .engine
            .outbound_fanouts()
            .expect("fanouts")
            .is_empty(),
        "fanout finished"
    );
    assert_in_sync(&mut net, &gid);
    chat_both_ways(&mut net, &gid, "4c", 40);
    assert_no_nostr_routing(&mut net, "alice", &gid);
    assert_no_urls(&bus_blobs(&net));
}

#[test]
fn e0_4d_app_message_frozen_not_sent() {
    let mut net = Net::new(&["alice", "bob"]);
    let gid = net.found("alice", &["bob"], &[]);
    let now = net.now();
    let (fanout, app_id) = net
        .p("alice")
        .h()
        .stage_app(&gid, 50, "frozen", now)
        .expect("stage");
    assert!(fanout.is_some(), "frozen, not queued");
    assert!(net.queue.is_empty());
    net.crash("alice");
    net.start("alice"); // H4 sends the frozen bytes
    assert_eq!(net.queue.len(), 1, "frozen message sent on resume");
    net.settle(&gid);
    assert_eq!(
        net.p("bob").sink_calls.get(&app_id),
        Some(&1),
        "projected exactly once"
    );
    assert!(
        net.p("alice")
            .h()
            .engine
            .outbound_fanouts()
            .expect("fanouts")
            .is_empty()
    );
    assert_in_sync(&mut net, &gid);
    chat_both_ways(&mut net, &gid, "4d", 60);
}

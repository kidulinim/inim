//! A divergence that cannot converge (AC-T-17): `FORKED`, sending halts,
//! recovery works. Rows V11 and V12 of docs/plans/p3-test-matrix.md; design
//! ADR-021 item 10, p3-binding §13.
mod support;

use std::cell::Cell;
use std::rc::Rc;

use inim_mls::cgka_traits::MessageStorage;
use inim_mls::cgka_traits::engine::{CgkaEngine, SendIntent};
use inim_mls::cgka_traits::error::EngineError;
use inim_mls::cgka_traits::group_recovery::{
    GroupRecoveryBody, GroupRecoveryMessage, GroupRecoverySource,
};
use inim_mls::cgka_traits::types::{EpochId, GroupId, MemberId};
use inim_node::sim::{Partition, Sent, SimNet};
use inim_node::{GroupStatus, NodeError, NodeEvent, Npub, RecoveryStatus};
use inim_wire::{Frame, FrameType, RecoveryBody, RecoverySource, RecoveryStep};
use support::*;

fn recovery_frame(f: &Sent) -> bool {
    Frame::decode(&f.bytes).is_ok_and(|fr| fr.t == FrameType::Recovery)
}

fn committed(net: &mut SimNet, names: &[&str]) -> u64 {
    names
        .iter()
        .map(|n| net.n(n).stat("recovery_committed"))
        .sum()
}

/// V11. Four members, admins Alice and Bob. A 2|2 partition {Alice, Carol}
/// | {Bob, Dave}: both admins rename in the same epoch. After the heal
/// Carol takes in Bob's rival commit; then she loses the retained anchor of
/// the fork epoch (Marmot `conformance.md`, crash and restart scenarios,
/// item 8: material inside the rollback horizon removed), so she cannot
/// evaluate the fork and her engine reaches `Unrecoverable`. Her node shows
/// `FORKED` and reports it once; while the halt lasts nothing she sends is
/// staged or sent, her epoch does not move while the others go on, and a
/// restart does not lift the halt (her recovery frames are held until
/// then). Then one admin's `RecoverMembers` commit and its Welcome recover
/// her copy; she sends and receives again, every message reaches every
/// other member once, her stored history stays, and all four snapshots are
/// equal.
#[test]
fn v11_forked_member_halts_and_recovers() {
    let names = ["alice", "bob", "carol", "dave"];
    let mut net = SimNet::new(&names, 17001).expect("net");
    let group = found(&mut net, "alice", &["bob", "carol", "dave"], &["bob"]);
    let gid = GroupId::new(group.clone());
    let fork_epoch = epoch(&mut net, "carol", &group);
    let ic = net.idx("carol");
    say_now(&mut net, "carol", &group, "carol before the fork");
    assert!(net.settle(60_000).expect("settle"));
    let rows_before = rows(&mut net, "carol", &group).len();

    let t0 = net.now;
    net.partitions.push(Partition {
        from_ms: t0,
        until_ms: t0 + 60_000,
        side: [net.idx("alice"), ic].into_iter().collect(),
    });
    net.call("alice", |n, now| n.rename(&group, "A", now))
        .expect("rename A");
    net.call("bob", |n, now| n.rename(&group, "B", now))
        .expect("rename B");
    // Carol's recovery frames are held until her restart below.
    let hold = Rc::new(Cell::new(true));
    let held = hold.clone();
    net.drop_filter = Some(Box::new(move |s: &Sent| {
        held.get() && s.from == ic && recovery_frame(s)
    }));
    net.run_for(30_000).expect("run");
    assert_eq!(epoch(&mut net, "carol", &group), fork_epoch + 1, "on A");

    // Step until Carol has taken in Bob's rival commit, then lose her anchor.
    let ingested = |net: &mut SimNet| -> u64 {
        ["in_processed", "in_buffered", "in_group_recovery"]
            .iter()
            .map(|k| net.n("carol").stat(k))
            .sum()
    };
    let before = ingested(&mut net);
    while ingested(&mut net) == before {
        assert!(
            net.step().expect("step"),
            "Bob's commit never reached Carol"
        );
    }
    let anchor = format!("openmls-retained-anchor-{fork_epoch}");
    net.n("carol")
        .host()
        .storage
        .release_group_snapshot(&gid, &anchor)
        .expect("remove the anchor");

    // FORKED.
    let mut steps = 0;
    while net.n("carol").group_status(&group).expect("status") != GroupStatus::Forked {
        assert!(net.step().expect("step"), "Carol never halted");
        steps += 1;
    }
    let halted_at = epoch(&mut net, "carol", &group);
    let forked_events = net
        .events("carol")
        .iter()
        .filter(|e| matches!(e, NodeEvent::GroupForked { group: g } if *g == group))
        .count();
    assert_eq!(forked_events, 1, "GroupForked once");
    assert!(matches!(
        net.n("carol").recovery_status(&group),
        RecoveryStatus::Pending { .. }
    ));

    // Sending halts: refused before the engine, and the engine refuses too.
    let fanouts = net
        .n("carol")
        .host()
        .engine
        .outbound_fanouts()
        .expect("fanouts")
        .len();
    let sent = net.call("carol", |n, now| {
        n.send_text(&group, "while forked", 1, now)
    });
    assert!(
        matches!(sent, Err(NodeError::Refused("group_forked"))),
        "{sent:?}"
    );
    let renamed = net.call("carol", |n, now| n.rename(&group, "C", now));
    assert!(matches!(renamed, Err(NodeError::Refused("group_forked"))));
    let direct = net
        .n("carol")
        .host_mut()
        .engine
        .send(SendIntent::UpdateGroupData {
            group_id: gid.clone(),
            name: Some("C".into()),
            description: None,
        });
    assert!(
        matches!(
            direct,
            Err(EngineError::GroupUnrecoverableRepairRequired { .. })
        ),
        "{direct:?}"
    );
    let staged = net
        .n("carol")
        .host()
        .engine
        .outbound_fanouts()
        .expect("fanouts")
        .len();
    assert_eq!(staged, fanouts, "nothing staged");

    // The others go on while Carol is halted; her epoch does not move, and
    // a restart does not lift the halt.
    say_now(&mut net, "dave", &group, "dave while carol is forked");
    net.call("alice", |n, now| n.rename(&group, "during the halt", now))
        .expect("rename");
    net.run_for(20_000).expect("run");
    assert_eq!(committed(&mut net, &names), 0, "recovery frames held");
    assert_eq!(
        epoch(&mut net, "carol", &group),
        halted_at,
        "nothing applied"
    );
    assert_eq!(
        net.n("carol").group_status(&group).expect("status"),
        GroupStatus::Forked
    );
    net.restart(ic).expect("restart");
    assert_eq!(
        net.n("carol").group_status(&group).expect("status"),
        GroupStatus::Forked,
        "the halt survives a restart"
    );
    assert!(
        net.events("carol")
            .iter()
            .any(|e| matches!(e, NodeEvent::GroupForked { group: g } if *g == group)),
        "reported again after the restart"
    );

    // Recovery.
    hold.set(false);
    assert!(net.settle(1_800_000).expect("settle"), "did not settle");
    let coordinator = net
        .events("carol")
        .iter()
        .find_map(|e| match e {
            NodeEvent::GroupRecovered {
                group: g,
                coordinator,
            } if *g == group => Some(*coordinator),
            _ => None,
        })
        .expect("GroupRecovered");
    let admins = [net.npub("alice"), net.npub("bob")];
    assert!(coordinator.is_some_and(|c| admins.contains(&c)), "an admin");
    assert_eq!(
        net.n("carol").group_status(&group).expect("status"),
        GroupStatus::Ok
    );
    assert_eq!(
        net.n("carol").recovery_status(&group),
        RecoveryStatus::Inactive
    );
    assert_eq!(committed(&mut net, &names), 1, "one RecoverMembers commit");
    let carol = net.npub("carol");
    let mut reported = 0;
    for n in names {
        if net.events(n).iter().any(|e| {
            matches!(e, NodeEvent::MemberRecovered { group: g, member } if *g == group && *member == carol)
        }) {
            reported += 1;
        }
    }
    assert_eq!(reported, 1, "the coordinator reports it");
    assert!(
        rows(&mut net, "carol", &group).len() >= rows_before,
        "history kept"
    );

    // Everyone sends and receives again.
    let mut said = Vec::new();
    for n in names {
        let text = format!("{n} after the recovery");
        say_now(&mut net, n, &group, &text);
        said.push((net.npub(n), text));
    }
    assert!(net.settle(600_000).expect("settle"));
    for n in names {
        let me = net.npub(n);
        let got = texts(&mut net, n, &group);
        for (author, text) in &said {
            if *author == me {
                continue;
            }
            let k = got.iter().filter(|(a, t)| a == author && t == text).count();
            assert_eq!(k, 1, "{n} got {text:?} {k} times");
        }
    }
    let final_epoch = assert_snapshots_equal(&mut net, &names, &group);
    let by = if coordinator == Some(admins[0]) {
        "alice"
    } else {
        "bob"
    };
    report(&format!(
        "V11 Carol FORKED {steps} steps after losing the anchor of epoch {fork_epoch} (halted at epoch {halted_at}): send and rename refused (group_forked), the engine refuses (repair required), no fanout staged, epoch unchanged while the others went on, halt kept across a restart; recovered by {by} with 1 RecoverMembers commit; 4 messages each reached the 3 others once; snapshots equal at epoch {final_epoch}; Carol: {} recovery sends, {} grants",
        net.n("carol").stat("recovery_sent"),
        net.n("carol").stat("recovery_granted"),
    ));
    g0(&net, "v11");
}

fn recovery_bytes(group: &[u8], request: [u8; 32], expires_at: u64, step: RecoveryStep) -> Vec<u8> {
    let b = RecoveryBody {
        group: group.to_vec(),
        request,
        expires_at,
        step,
    }
    .encode()
    .expect("body");
    Frame::new(FrameType::Recovery, [0x5c; 16], b)
        .encode()
        .expect("frame")
}

fn last_challenge(net: &SimNet, from: &str, to: &str, since: usize) -> Option<RecoverySource> {
    frames(net, from, to, since)
        .into_iter()
        .rev()
        .filter(|(_, f)| f.t == FrameType::Recovery)
        .filter_map(|(_, f)| RecoveryBody::decode(&f.body).ok())
        .filter_map(|b| match b.step {
            RecoveryStep::Challenge { source } => Some(source),
            _ => None,
        })
        .next()
}

/// V12. Recovery cannot be turned against a healthy group. Dave, a member
/// whose copy is healthy, sends Alice (an admin) a request naming Carol's
/// device key (refused: not his leaf), a request with his own key (Alice
/// challenges it) followed by a grant with a forged signature (refused by
/// her engine), and a request to Carol, who is no admin (refused); Dave's
/// own engine signs no grant for a usable copy. No recovery commit is
/// made, no epoch moves, and the snapshots stay equal.
#[test]
fn v12_recovery_refused_for_a_healthy_copy() {
    let names = ["alice", "bob", "carol", "dave"];
    let mut net = SimNet::new(&names, 17002).expect("net");
    let group = found(&mut net, "alice", &["bob", "carol", "dave"], &["bob"]);
    let gid = GroupId::new(group.clone());
    let e = epoch(&mut net, "alice", &group);
    let (ia, ic, id) = (net.idx("alice"), net.idx("carol"), net.idx("dave"));
    let dave_dest = net.nodes[id].dest;
    let carol_key = net
        .n("carol")
        .host()
        .engine
        .own_recovery_key_hash(&gid)
        .expect("key hash");
    let dave_key = net
        .n("dave")
        .host()
        .engine
        .own_recovery_key_hash(&gid)
        .expect("key hash");
    let x = net.now / 1000 + 300;

    // Another member's leaf.
    let f = recovery_bytes(
        &group,
        [1; 32],
        x,
        RecoveryStep::Request {
            device_key_hash: carol_key,
        },
    );
    net.inject(dave_dest, ia, &f).expect("inject");
    assert_eq!(net.n("alice").stat("recovery_refused_member"), 1);
    assert_eq!(net.n("alice").stat("recovery_challenged"), 0);

    // His own leaf: challenged; a forged grant is refused.
    let since = net.log.len();
    let f = recovery_bytes(
        &group,
        [2; 32],
        x,
        RecoveryStep::Request {
            device_key_hash: dave_key,
        },
    );
    net.inject(dave_dest, ia, &f).expect("inject");
    assert!(net.settle(60_000).expect("settle"));
    let source = last_challenge(&net, "alice", "dave", since).expect("challenge");
    assert_eq!(source.device_key_hash, dave_key);
    assert_eq!(net.n("dave").stat("recovery_challenge_unexpected"), 1);
    let kp = net
        .n("dave")
        .host_mut()
        .engine
        .fresh_key_package()
        .expect("kp");
    let f = recovery_bytes(
        &group,
        [2; 32],
        x,
        RecoveryStep::Grant {
            source: source.clone(),
            key_package: kp.bytes.clone(),
            device_signature: vec![0; 64],
        },
    );
    net.inject(dave_dest, ia, &f).expect("inject");
    assert_eq!(net.n("alice").stat("recovery_refused_source"), 1);

    // Dave's engine signs no grant for his usable copy.
    let message = GroupRecoveryMessage {
        group_id: gid.clone(),
        request_id: [2; 32],
        expires_at: x,
        body: GroupRecoveryBody::Grant {
            source: GroupRecoverySource {
                epoch: EpochId(source.epoch),
                epoch_authenticator_hash: source.epoch_authenticator_hash,
                leaf_index: source.leaf_index,
                leaf_hash: source.leaf_hash,
                device_key_hash: source.device_key_hash,
                coordinator_key_hash: source.coordinator_key_hash,
            },
            key_package: kp,
            device_signature: vec![],
        },
    };
    let alice: Npub = net.npub("alice");
    let signed = net.n("dave").host().engine.sign_group_recovery(
        &gid,
        &MemberId::new(alice.to_vec()),
        &message,
    );
    assert!(
        matches!(signed, Err(EngineError::GroupRecoverySourceMismatch { .. })),
        "{signed:?}"
    );

    // Carol is no admin.
    let f = recovery_bytes(
        &group,
        [3; 32],
        x,
        RecoveryStep::Request {
            device_key_hash: dave_key,
        },
    );
    net.inject(dave_dest, ic, &f).expect("inject");
    assert_eq!(net.n("carol").stat("recovery_refused_not_admin"), 1);

    assert!(net.settle(60_000).expect("settle"));
    assert_eq!(committed(&mut net, &names), 0);
    for n in names {
        assert_eq!(epoch(&mut net, n, &group), e, "{n}");
        assert_eq!(
            net.n(n).group_status(&group).expect("status"),
            GroupStatus::Ok
        );
    }
    assert_snapshots_equal(&mut net, &names, &group);
    report(&format!(
        "V12 healthy copy: a request for another member's leaf refused, a forged grant refused, a request to a non-admin refused, the member's engine signs no grant for a usable copy; 0 recovery commits, epoch {e} everywhere, snapshots equal"
    ));
    g0(&net, "v12");
}

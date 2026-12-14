//! Shared helpers of the Phase 3 tests (docs/plans/p3-test-matrix.md).
#![allow(dead_code, reason = "each test binary uses part of the support")]

use inim_mls::cgka_engine::conformance_snapshot::ConformanceGroupSnapshot;
use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::types::GroupId;
use inim_node::db::{Direction, MessageRow};
use inim_node::sim::SimNet;
use inim_node::{NodeEvent, Npub};
use inim_wire::FRAME_SIZE;

/// Prints a measurement and, when `INIM_P3_REPORT` names a file, appends it
/// there (CI keeps it as evidence).
pub fn report(line: &str) {
    println!("{line}");
    if let Some(path) = std::env::var_os("INIM_P3_REPORT") {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .expect("P3 report file");
        writeln!(f, "{line}").expect("write P3 report");
    }
}

/// G0: no datagram above the frame size was handed to the network.
pub fn g0(net: &SimNet, test: &str) {
    report(&format!(
        "G0 {test}: largest datagram {} B of {} handed to the network (limit {FRAME_SIZE})",
        net.max_unit,
        net.log.len()
    ));
    assert!(net.max_unit <= FRAME_SIZE, "G0 violated in {test}");
    assert_eq!(net.silent_drops + net.refused, 0);
    // X4 / AC-T-23: no frame carries a URL scheme.
    for s in &net.log {
        for scheme in [&b"wss://"[..], b"ws://", b"https://", b"http://"] {
            assert!(
                !s.bytes.windows(scheme.len()).any(|w| w == scheme),
                "{test}: a frame carries {}",
                String::from_utf8_lossy(scheme)
            );
        }
    }
}

pub fn snapshot(net: &mut SimNet, name: &str, group: &[u8]) -> ConformanceGroupSnapshot {
    net.n(name)
        .host()
        .engine
        .conformance_group_snapshot(&GroupId::new(group.to_vec()))
        .unwrap_or_else(|e| panic!("snapshot of {name}: {e}"))
}

/// The oracle "snapshots equal" (Marmot conformance.md).
pub fn assert_snapshots_equal(net: &mut SimNet, names: &[&str], group: &[u8]) -> u64 {
    let first = snapshot(net, names[0], group);
    for n in &names[1..] {
        let s = snapshot(net, n, group);
        assert_eq!(first, s, "snapshot of {n} differs from {}", names[0]);
    }
    first.epoch
}

pub fn epoch(net: &mut SimNet, name: &str, group: &[u8]) -> u64 {
    net.n(name)
        .host()
        .engine
        .epoch(&GroupId::new(group.to_vec()))
        .expect("epoch")
        .0
}

/// Founds a group from `founder` and settles; returns its id.
pub fn found(net: &mut SimNet, founder: &str, members: &[&str], admins: &[&str]) -> Vec<u8> {
    let m: Vec<Npub> = members.iter().map(|x| net.npub(x)).collect();
    let a: Vec<Npub> = admins.iter().map(|x| net.npub(x)).collect();
    let op = net
        .call(founder, |n, now| n.create_group("p3", &m, &a, now))
        .expect("create_group");
    assert!(
        net.settle(600_000).expect("settle"),
        "network did not settle"
    );
    let evs = net.events(founder);
    let g = evs
        .iter()
        .find_map(|e| match e {
            NodeEvent::GroupCreated { op: o, group } if *o == op => Some(group.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no GroupCreated in {evs:?}"));
    // Put the other events back for the test.
    let i = net.idx(founder);
    net.nodes[i].events = evs;
    g
}

/// Chat texts delivered to `name` in `group`: (author, text), in order.
pub fn texts(net: &mut SimNet, name: &str, group: &[u8]) -> Vec<(Npub, String)> {
    rows(net, name, group)
        .into_iter()
        .filter(|r| r.direction == Direction::In && r.kind == 9)
        .map(|r| {
            let app = inim_mls::cgka_traits::app_event::MarmotAppEvent::decode(&r.payload)
                .expect("app event");
            (r.author, app.content)
        })
        .collect()
}

pub fn rows(net: &mut SimNet, name: &str, group: &[u8]) -> Vec<MessageRow> {
    net.n(name).db().messages(group).expect("messages")
}

pub fn say(net: &mut SimNet, who: &str, group: &[u8], text: &str, created_at: u64) -> String {
    net.call(who, |n, now| n.send_text(group, text, created_at, now))
        .expect("send_text")
}

/// KeyPackages of `n` accounts that are not nodes (in-memory engines).
pub fn dummy_kps(n: usize, label: &str) -> Vec<Vec<u8>> {
    (0..n)
        .map(|i| {
            let storage =
                inim_mls::storage_sqlite::SqliteAccountStorage::in_memory().expect("storage");
            let mut engine = inim_mls::build_engine(
                storage,
                &inim_node::sim::key_of(&format!("nostr/{label}{i}")),
                None,
            )
            .expect("engine");
            engine.fresh_key_package().expect("kp").bytes
        })
        .collect()
}

/// Frames in the network log from `from` to `to`, from log index `since`.
pub fn frames(
    net: &SimNet,
    from: &str,
    to: &str,
    since: usize,
) -> Vec<(inim_node::sim::Sent, inim_wire::Frame)> {
    let (f, t) = (net.idx(from), net.idx(to));
    net.log[since..]
        .iter()
        .filter(|s| s.from == f && s.to == Some(t))
        .filter_map(|s| {
            inim_wire::Frame::decode(&s.bytes)
                .ok()
                .map(|fr| (s.clone(), fr))
        })
        .collect()
}

/// ACK bodies among `frames`.
pub fn acks(fs: &[(inim_node::sim::Sent, inim_wire::Frame)]) -> Vec<(u64, inim_wire::AckBody)> {
    fs.iter()
        .filter(|(_, f)| f.t == inim_wire::FrameType::Ack)
        .filter_map(|(s, f)| inim_wire::AckBody::decode(&f.body).ok().map(|a| (s.at, a)))
        .collect()
}

/// [`say`] with `created_at` = the network's current second.
pub fn say_now(net: &mut SimNet, who: &str, group: &[u8], text: &str) -> String {
    let t = net.now / 1000;
    say(net, who, group, text, t)
}

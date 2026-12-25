//! Shared helpers of the Phase 3 tests (docs/plans/p3-test-matrix.md).
#![allow(dead_code, reason = "each test binary uses part of the support")]

use std::collections::BTreeSet;

use inim_mls::cgka_engine::conformance_snapshot::ConformanceGroupSnapshot;
use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_mls::cgka_traits::types::GroupId;
use inim_node::db::{Direction, MessageRow};
use inim_node::sim::SimNet;
use inim_node::{NodeEvent, Npub};
use inim_transport_api::{ActionKind, LocalId};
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
    // EV1: the kept events say what the messages are
    assert_eq!(net.check_events(), Vec::<String>::new(), "{test}");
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

/// A credential rotation (WP4 patch C1) seen in a run: `holder` read
/// `owner`'s lane with a key `owner` replaced on its list.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    pub holder: usize,
    pub holder_lane: LocalId,
    pub owner: usize,
    pub owner_lane: LocalId,
    /// `owner`'s E3 of the first client-list version holding the new key.
    pub e3_at: u64,
    /// `holder`'s first A5 with the new key at or after it that the router
    /// took (no E8 for it).
    pub a5_at: Option<u64>,
}

/// The rotation of `holder`'s credential on `owner`'s lane: `None` when
/// `owner` holds no rotation row for it with a client-list version.
pub fn rotation_window(net: &mut SimNet, holder: &str, owner: &str) -> Option<Window> {
    let (hn, on) = (net.npub(holder), net.npub(owner));
    let (hi, oi) = (net.idx(holder), net.idx(owner));
    let owner_lane = net.n(owner).lane_of(&hn)?;
    let holder_lane = net.n(holder).lane_of(&on)?;
    let v = net
        .n(owner)
        .db()
        .rotation(&hn, "in")
        .expect("rotation row")?
        .wait_version?;
    let new_key = net
        .n(owner)
        .db()
        .peer_lanes()
        .expect("peer lanes")
        .into_iter()
        .find(|p| p.npub == hn)?
        .client_key;
    let e3_at = net
        .publications
        .iter()
        .find(|p| p.node == oi && p.id == owner_lane && p.version >= v)?
        .at;
    let owner_hash = net.nodes[oi].sessions.get(&owner_lane)?.hash;
    // An A5 the router refused (E8 at the same instant) does not count.
    let refused = |a: &inim_node::sim::ActionRecord| {
        net.refusals
            .iter()
            .any(|r| r.at == a.at && r.node == a.node && r.id == a.id && r.action == a.kind)
    };
    let a5_at = net
        .actions
        .iter()
        .find(|a| {
            a.node == hi
                && a.kind == ActionKind::A5
                && a.id == holder_lane
                && a.remote == Some(owner_hash)
                && a.cred == Some(new_key)
                && a.at >= e3_at
                && !refused(a)
        })
        .map(|a| a.at);
    Some(Window {
        holder: hi,
        holder_lane,
        owner: oi,
        owner_lane,
        e3_at,
        a5_at,
    })
}

/// A restarted node's Destination before its first E3 after the start:
/// `(node, id, start, that E3)`. A lookup of it then fails whatever the key
/// (its list is not published again yet): the restart's, not a rotation's.
pub type Gap = (usize, LocalId, u64, u64);

/// The gap of `who`'s Destination `id` after a start at `at`.
pub fn restart_gap(net: &SimNet, who: &str, id: LocalId, at: u64) -> Gap {
    let i = net.idx(who);
    let e3 = net
        .publications
        .iter()
        .find(|p| p.node == i && p.id == id && p.at >= at)
        .expect("published again after the start")
        .at;
    (i, id, at, e3)
}

/// Every lookup with a key off a list in the run was a window's holder's,
/// from its lane for the owner's lane, between the owner's E3 and the
/// holder's A5 of that window; every window closed (A5 seen) within
/// `limit_ms`. Returns the longest window and the number of such lookups.
pub fn off_list_only_in_windows(net: &SimNet, windows: &[Window], limit_ms: u64) -> (u64, usize) {
    off_list_only_in_windows_or_gaps(net, windows, &[], limit_ms)
}

/// [`off_list_only_in_windows`], a lookup of a Destination in its restart
/// gap excepted.
pub fn off_list_only_in_windows_or_gaps(
    net: &SimNet,
    windows: &[Window],
    gaps: &[Gap],
    limit_ms: u64,
) -> (u64, usize) {
    let mut longest = 0;
    for w in windows {
        let a5 = w.a5_at.expect("the holder switched (A5 with the new key)");
        let len = a5 - w.e3_at;
        assert!(
            len <= limit_ms,
            "rotation window {len} ms, limit {limit_ms}"
        );
        longest = longest.max(len);
    }
    for l in &net.off_list {
        if gaps.iter().any(|&(n, id, from, until)| {
            l.to_node == n && l.to_id == id && from <= l.at && l.at <= until
        }) {
            continue;
        }
        assert!(
            windows.iter().any(|w| l.node == w.holder
                && l.id == w.holder_lane
                && l.to_node == w.owner
                && l.to_id == w.owner_lane
                && w.e3_at <= l.at
                && w.a5_at.is_some_and(|a| l.at <= a)),
            "a lookup with a key off a list outside a rotation window: {l:?} {windows:?}"
        );
    }
    (longest, net.off_list.len())
}

/// `holder`'s rotation of its credential on `owner`'s lane is complete:
/// `holder`'s row `done`, `owner`'s `confirmed`.
pub fn rotated(net: &mut SimNet, holder: &str, owner: &str) -> bool {
    let (hn, on) = (net.npub(holder), net.npub(owner));
    let out = net.n(holder).db().rotation(&on, "out").expect("row");
    let inn = net.n(owner).db().rotation(&hn, "in").expect("row");
    out.is_some_and(|r| r.state == "done") && inn.is_some_and(|r| r.state == "confirmed")
}

// ---------------------------------------------- two people, one contact

/// Steps until `pred` holds or `max_ms` of virtual time passed.
pub fn run_until(net: &mut SimNet, max_ms: u64, mut pred: impl FnMut(&mut SimNet) -> bool) -> bool {
    let until = net.now + max_ms;
    loop {
        if pred(net) {
            return true;
        }
        match net.next_event() {
            Some(t) if t <= until => {
                net.step().expect("step");
            }
            _ => {
                net.run_until(until).expect("run");
                return pred(net);
            }
        }
    }
}

pub fn groups_with(net: &mut SimNet, a: &str, b: &str) -> Vec<Vec<u8>> {
    let want: BTreeSet<Vec<u8>> = [net.npub(a).to_vec(), net.npub(b).to_vec()].into();
    let n = net.n(a);
    let mut out = Vec::new();
    for g in n.host().storage.list_groups().expect("groups") {
        let ms: BTreeSet<Vec<u8>> = n
            .host()
            .engine
            .members(&g)
            .map(|ms| ms.iter().map(|m| m.id.as_slice().to_vec()).collect())
            .unwrap_or_default();
        if ms == want {
            out.push(g.as_slice().to_vec());
        }
    }
    out
}

/// `who`'s open requests, claims waiting or accepted, and live contact with
/// `peer`: what is left of an enrollment not finished.
pub fn loose_ends(net: &mut SimNet, who: &str, peer: &str) -> Vec<String> {
    let p = net.npub(peer);
    let db = net.n(who).db();
    let mut out: Vec<String> = db
        .invite_ins()
        .expect("invite_ins")
        .into_iter()
        .filter(|r| r.inviter == p && r.state != "established")
        .map(|r| format!("{who}: my request {}", r.state))
        .collect();
    out.extend(
        db.claims()
            .expect("claims")
            .into_iter()
            .filter(|c| c.claimant == p && !["established", "failed"].contains(&c.state.as_str()))
            .map(|c| format!("{who}: request of {peer} {}", c.state)),
    );
    if !db.is_active_peer(&p).expect("peer") {
        out.push(format!("{who}: {peer} is no contact"));
    }
    out
}

/// One contact each way, one 1:1 group, the same at both, the same SAS,
/// nothing left open.
pub fn one_contact(net: &mut SimNet, a: &str, b: &str) -> bool {
    if !net.is_up(net.idx(a)) || !net.is_up(net.idx(b)) {
        return false;
    }
    let (na, nb) = (net.npub(a), net.npub(b));
    loose_ends(net, a, b).is_empty() && loose_ends(net, b, a).is_empty() && {
        let (ga, gb) = (groups_with(net, a, b), groups_with(net, b, a));
        ga.len() == 1
            && ga == gb
            && net.n(a).enrollment_sas(&nb).expect("sas").is_some()
            && net.n(a).enrollment_sas(&nb).expect("sas")
                == net.n(b).enrollment_sas(&na).expect("sas")
    }
}

/// [`one_contact`] within `max_ms` of virtual time, looked at every second.
pub fn meet(net: &mut SimNet, max_ms: u64, a: &str, b: &str) -> bool {
    let until = net.now + max_ms;
    while net.now < until {
        net.run_for(1_000).expect("run");
        if one_contact(net, a, b) {
            return true;
        }
    }
    false
}

pub fn say_why(net: &mut SimNet, what: &str, a: &str, b: &str) -> String {
    let mut v = loose_ends(net, a, b);
    v.extend(loose_ends(net, b, a));
    format!(
        "{what}: {v:?}, groups {} / {}",
        groups_with(net, a, b).len(),
        groups_with(net, b, a).len()
    )
}

pub fn talk(net: &mut SimNet, a: &str, b: &str, tag: &str) {
    let g = groups_with(net, a, b)[0].clone();
    let (ta, tb) = (format!("{tag}: {a}"), format!("{tag}: {b}"));
    say_now(net, a, &g, &ta);
    say_now(net, b, &g, &tb);
    assert!(
        run_until(net, 300_000, |n| {
            texts(n, b, &g).iter().any(|(_, t)| *t == ta)
                && texts(n, a, &g).iter().any(|(_, t)| *t == tb)
        }),
        "{tag}: messages not delivered"
    );
}

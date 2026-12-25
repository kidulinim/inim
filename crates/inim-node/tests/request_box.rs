//! Phase 4 WP4 patch D10 on the simulated network: a person found by npub
//! alone (ADR-024), rows BX1 … BX16 of docs/plans/p4-test-matrix.md,
//! "Patch D10". The floodfills are the model of `inim_node::sim_netdb`.
mod support;

use std::collections::{BTreeMap, BTreeSet};

use inim_cbor::{Key, Map, Value};
use inim_node::db::BoxReading;
use inim_node::keeper::{AHEAD_DAYS, DAY_S, day_of};
use inim_node::sim::{Rng, SimNet, key_of};
use inim_node::sim_netdb::Record;
use inim_node::{
    APART_MS, CrashPoint, EnrollRequestView, InviteOptions, LinkOptions, MAX_SEARCHES, NodeError,
    NodeEvent, Npub, SearchOptions, SearchStart, SearchState,
};
use inim_transport_api::{FloodfillKind, Role};
use inim_wire::contact::{EnrollReq, Invitation, InviteMode, Policy, StaticKey};
use inim_wire::request_box::{
    BoxRecord, BoxRequest, CELL_LEN, Cell, CellKind, MAX_BOX_LIFETIME_S, seal, slot_seeds,
};
use inim_wire::{Frame, FrameType};
use support::*;

const SEC: u64 = 1_000;
const MIN: u64 = 60 * SEC;
const HOUR: u64 = 60 * MIN;
const DAY: u64 = 24 * HOUR;

// ------------------------------------------------------------- helpers

/// `n` seeds in CI, `n` × `BOX_X` with that variable set (longer local
/// runs).
fn seeds(n: u64) -> u64 {
    n * std::env::var("BOX_X")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

/// Strangers at nine in the morning UTC; publishing takes as long as on the
/// stand.
fn strangers(names: &[&str], seed: u64) -> SimNet {
    let mut net = SimNet::unpaired_at(names, seed, 9 * HOUR).expect("net");
    net.publish_delay_ms = 6_500;
    net
}

fn reads(net: &mut SimNet, who: &str, m: BoxReading) {
    net.call(who, |n, now| n.set_box_reading(m, now))
        .expect("set_box_reading");
}

fn options(name: &str, note: &str) -> SearchOptions {
    SearchOptions {
        name: (!name.is_empty()).then(|| name.to_owned()),
        note: (!note.is_empty()).then(|| note.to_owned()),
        ..SearchOptions::default()
    }
}

fn search(net: &mut SimNet, who: &str, whom: &str) -> [u8; 16] {
    search_with(net, who, whom, &SearchOptions::default())
}

fn search_with(net: &mut SimNet, who: &str, whom: &str, o: &SearchOptions) -> [u8; 16] {
    let npub = net.npub(whom);
    match net
        .call(who, |n, now| n.search(&npub, o, now))
        .expect("search")
    {
        SearchStart::Placed(id) => id,
        SearchStart::Accepted => panic!("{who}: {whom} had asked already"),
    }
}

fn state(net: &mut SimNet, who: &str, id: &[u8; 16]) -> SearchState {
    net.n(who)
        .searches()
        .expect("searches")
        .iter()
        .find(|s| s.id == *id)
        .expect("a search")
        .state
}

fn requests(net: &mut SimNet, who: &str) -> Vec<EnrollRequestView> {
    net.n(who).enrollment_requests().expect("requests")
}

fn accept(net: &mut SimNet, who: &str, whom: &str) {
    let npub = net.npub(whom);
    let r = requests(net, who)
        .into_iter()
        .find(|r| r.npub == npub)
        .unwrap_or_else(|| panic!("{who} has no request of {whom}"));
    net.call(who, |n, now| n.accept_request(&r.id, &npub, now))
        .expect("accept_request");
}

fn screen(net: &mut SimNet, who: &str, shown: bool) {
    net.call(who, |n, now| n.box_screen(shown, now))
        .expect("box_screen");
}

/// Runs until `who` has a request of `whom` waiting.
fn seen(net: &mut SimNet, max_ms: u64, who: &str, whom: &str) -> bool {
    let npub = net.npub(whom);
    run_until(net, max_ms, |n| {
        requests(n, who).iter().any(|r| r.npub == npub)
    })
}

fn stat(net: &mut SimNet, who: &str, name: &str) -> u64 {
    net.n(who).stat(name)
}

/// The app is closed, and opened again.
fn away(net: &mut SimNet, who: &str) {
    let i = net.idx(who);
    if net.is_up(i) {
        net.crash(i);
    }
}

fn back(net: &mut SimNet, who: &str) {
    let i = net.idx(who);
    if !net.is_up(i) {
        net.start(i).expect("start");
    }
}

/// Every occupied cell of the newest records of `whose` box, over the days a
/// request is put for: what the next writer starts from. (An older record
/// can come back with a floodfill that was not near for a while.)
fn cells(net: &SimNet, whose: &str) -> Vec<(FloodfillKind, u32, u8, Cell)> {
    let seeds = slot_seeds(&net.npub(whose));
    let today = day_of(net.now);
    let mut out = Vec::new();
    for kind in [FloodfillKind::I2pd, FloodfillKind::Java] {
        for day in today..=today + AHEAD_DAYS {
            for (slot, s) in seeds.iter().enumerate() {
                let copies = net.netdb.read(kind, 4, s, day, net.now).0;
                let newest = copies.iter().map(|c| c.published).max();
                for c in copies.iter().filter(|c| Some(c.published) == newest) {
                    let Ok(r) = BoxRecord::decode(&c.payload) else {
                        continue;
                    };
                    for cell in r.occupied() {
                        let x = (kind, day, slot as u8, cell.clone());
                        if !out.contains(&x) {
                            out.push(x);
                        }
                    }
                }
            }
        }
    }
    out
}

/// Runs until no cell is left in `whose` box, on any day.
fn emptied(net: &mut SimNet, max_ms: u64, whose: &str) -> bool {
    let until = net.now + max_ms;
    loop {
        if cells(net, whose).is_empty() {
            return true;
        }
        if net.now >= until {
            return false;
        }
        net.run_for(10 * SEC).expect("run");
    }
}

/// A request somebody other than INIM's app makes, for the box of `owner`.
fn forged(net: &SimNet, by: &str, owner: &str, id: u8) -> BoxRequest {
    let now_s = net.now / 1000;
    BoxRequest {
        npub: net.npub(by),
        id: [id; 16],
        dest: inim_wire::contact::DestRef {
            signing: [id | 1; 32],
            crypto: [9; 32],
            padding: [3; 32],
        },
        statics: vec![StaticKey {
            enc_type: 4,
            key: [9; 32],
        }],
        key: [5; 32],
        created_at: now_s,
        expires_at: now_s + 86_400,
        name: Some(format!("{by} for {owner}")),
        note: None,
        ext: Map::new(),
        sig: [0; 64],
    }
}

fn sign(r: &mut BoxRequest, by: &str, owner: &Npub) {
    let secret = key_of(&format!("nostr/{by}"));
    r.npub = inim_wire::contact::npub_of(secret.expose()).expect("npub");
    r.sign(secret.expose(), owner, &[0; 32]).expect("sign");
}

fn sealed(r: &BoxRequest, owner: &Npub, salt: u8) -> Cell {
    let c = seal(&r.pack().expect("pack"), owner, &[salt; 32], &[salt; 32]).expect("seal");
    Cell::request(&c).expect("cell")
}

/// Puts a cell into slot `slot` of today's box of `owner`, on every
/// floodfill near it, whatever lies there.
fn plant(net: &mut SimNet, owner: &str, slot: usize, cells: &[Cell]) {
    let seeds = slot_seeds(&net.npub(owner));
    let mut r = BoxRecord::default();
    for (to, c) in r.cells.iter_mut().zip(cells) {
        *to = c.clone();
    }
    let today = day_of(net.now);
    plant_record(net, &seeds[slot], today, &r);
}

fn plant_record(net: &mut SimNet, seed: &[u8; 32], day: u32, r: &BoxRecord) {
    let now = net.now;
    let newest = net
        .netdb
        .read(FloodfillKind::I2pd, 8, seed, day, now)
        .0
        .iter()
        .map(|c| c.published)
        .max()
        .unwrap_or(0);
    let r = Record {
        published: newest.max((u64::from(day) * DAY_S + 23 * 3_600) as u32) + 1,
        expires: u16::MAX,
        payload: r.encode(),
    };
    assert!(net.netdb.store(FloodfillKind::I2pd, 8, seed, day, &r, now) > 0);
}

/// Searches closed, boxes empty: nothing of a finished search is left.
fn no_search_left(net: &mut SimNet, who: &str) -> bool {
    net.n(who)
        .db()
        .searches()
        .expect("searches")
        .iter()
        .all(|s| s.request.is_none() && !s.to_wipe)
}

// ---------------------------------------------------------------- BX1

/// Found by npub alone, then messages both ways; what each side learns.
#[test]
fn bx1_found_by_npub() {
    let mut net = strangers(&["alice", "bob", "carol"], 1);
    let (na, nc) = (net.npub("alice"), net.npub("carol"));
    // Nobody reads a box unless its owner said so.
    let ia = search_with(
        &mut net,
        "alice",
        "bob",
        &options("Алиса", "Мы виделись вчера.\nДобавь меня."),
    );
    let bob = net.idx("bob");
    net.run_for(3 * HOUR).expect("run");
    assert_eq!(net.n("bob").box_reading().expect("mode"), BoxReading::Off);
    assert!(
        net.netdb.log.iter().all(|r| r.node != bob),
        "off by default"
    );
    assert_eq!(state(&mut net, "alice", &ia), SearchState::Kept);

    // Switched on: read at once.
    reads(&mut net, "bob", BoxReading::Daily);
    let t = net.now;
    assert!(seen(&mut net, 10 * MIN, "bob", "alice"));
    report(&format!(
        "BX1 seen {} s after the box is switched on",
        (net.now - t) / 1000
    ));
    let r = &requests(&mut net, "bob")[0];
    assert_eq!((r.npub, r.id, r.by_npub, r.again), (na, ia, true, false));
    assert_eq!(r.name.as_deref(), Some("Алиса"));
    assert_eq!(r.note.as_deref(), Some("Мы виделись вчера.\nДобавь меня."));
    assert!(r.expires_at.is_some());
    // The seeker learns nothing before the answer.
    let ev = net.events("alice");
    assert!(
        ev.iter().all(
            |e| matches!(e, NodeEvent::SearchChanged { state, .. } if *state == SearchState::Kept)
        ),
        "{ev:?}"
    );
    assert!(net.log.is_empty(), "no datagram before the decision");

    // Accepted: a contact, and messages both ways.
    let t = net.now;
    accept(&mut net, "bob", "alice");
    assert!(
        meet(&mut net, 5 * MIN, "alice", "bob"),
        "{}",
        say_why(&mut net, "BX1", "alice", "bob")
    );
    report(&format!(
        "BX1 contact {} s after `accept`",
        (net.now - t) / 1000
    ));
    talk(&mut net, "alice", "bob", "bx1");
    assert_eq!(state(&mut net, "alice", &ia), SearchState::Found);
    assert!(requests(&mut net, "bob").is_empty());
    // Her cells are gone from every day, and her enrollment Destination
    // closes.
    assert!(
        emptied(&mut net, 10 * MIN, "bob"),
        "{:?}",
        cells(&net, "bob")
    );
    net.run_for(15 * MIN).expect("run");
    assert!(net.session_of("alice", Role::Enrollment).is_none());
    assert!(no_search_left(&mut net, "alice"));

    // Rejected: it does not come up again, its texts are deleted, and the
    // seeker is not told.
    let ic = search_with(&mut net, "carol", "bob", &options("Carol", "hi"));
    net.run_for(5 * MIN).expect("run");
    screen(&mut net, "bob", true);
    assert!(seen(&mut net, 5 * MIN, "bob", "carol"));
    let _ = net.events("carol");
    net.call("bob", |n, now| n.reject_request(&ic, &nc, now))
        .expect("reject");
    let row = net
        .n("bob")
        .db()
        .box_request(&nc, &ic)
        .expect("db")
        .expect("row");
    assert!(row.request.is_none() && row.state == "rejected");
    let before = stat(&mut net, "bob", "box_duplicate");
    net.run_for(10 * MIN).expect("run");
    assert!(
        stat(&mut net, "bob", "box_duplicate") > before,
        "read again"
    );
    assert!(requests(&mut net, "bob").is_empty());
    assert_eq!(state(&mut net, "carol", &ic), SearchState::Kept);
    assert!(net.events("carol").is_empty(), "nobody told her");

    // Blocked: her request is not shown on, whatever its id.
    net.call("bob", |n, now| n.block(&nc, now)).expect("block");
    net.call("carol", |n, now| n.withdraw_search(&ic, now))
        .expect("withdraw");
    search(&mut net, "carol", "bob");
    screen(&mut net, "bob", true);
    net.run_for(10 * MIN).expect("run");
    assert!(requests(&mut net, "bob").is_empty());
    assert!(stat(&mut net, "bob", "box_blocked") > 0);
    g0(&net, "BX1");
}

// ---------------------------------------------------------------- BX2

/// "Here is my npub, add me now": both are online, the owner looks at the
/// screen, or has just copied the npub.
#[test]
fn bx2_live() {
    let mut worst = 0;
    for seed in 0..seeds(16) {
        let mut net = strangers(&["alice", "bob"], 200 + seed);
        let mut rng = Rng::new(seed);
        reads(&mut net, "bob", BoxReading::Daily);
        net.run_for(HOUR + rng.below(HOUR)).expect("run");
        // the screen is shown before or after the request is made
        let copied = seed % 2 == 1;
        if copied {
            net.call("bob", |n, now| n.npub_copied(now))
                .expect("copied");
            screen(&mut net, "bob", false);
        } else {
            screen(&mut net, "bob", true);
        }
        net.run_for(rng.below(if copied { 25 } else { 10 }) * MIN + rng.below(MIN))
            .expect("run");
        let t = net.now;
        search(&mut net, "alice", "bob");
        assert!(seen(&mut net, 5 * MIN, "bob", "alice"), "seed {seed}");
        worst = worst.max(net.now - t);
        accept(&mut net, "bob", "alice");
        assert!(meet(&mut net, 5 * MIN, "alice", "bob"), "seed {seed}");
    }
    report(&format!("BX2 live: seen after {} s at worst", worst / 1000));

    // A quarter of an hour at the screen, half an hour after copying: then
    // the readings stop.
    for (copied, last) in [(false, 15), (true, 30)] {
        let mut net = strangers(&["alice", "bob"], 230);
        let bob = net.idx("bob");
        reads(&mut net, "bob", BoxReading::Daily);
        net.run_for(HOUR).expect("run");
        let n0 = net.netdb.log.len();
        let t = net.now;
        if copied {
            net.call("bob", |n, now| n.npub_copied(now))
                .expect("copied");
        } else {
            screen(&mut net, "bob", true);
        }
        net.run_for(2 * HOUR).expect("run");
        let log: Vec<_> = net.netdb.log[n0..]
            .iter()
            .filter(|r| r.node == bob)
            .collect();
        let (first, end) = (log[0].at - t, log[log.len() - 1].at - t);
        assert!(first < 10 * SEC, "at once");
        assert!(end <= last * MIN + 10 * SEC, "{end}");
        assert_eq!(
            log.len() as u64,
            2 * last.div_ceil(2),
            "both kinds every two minutes"
        );
        // The screen closed: no more.
        if !copied {
            screen(&mut net, "bob", true);
            net.run_for(3 * MIN).expect("run");
            screen(&mut net, "bob", false);
            net.run_for(10 * SEC).expect("run");
            let n1 = net.netdb.log.len();
            net.run_for(HOUR).expect("run");
            assert_eq!(net.netdb.log.len(), n1);
        }
    }
}

// ---------------------------------------------------------------- BX3

/// The seeker leaves a request and goes; the owner comes on the sixth day,
/// sees it and accepts; the seeker comes back days later.
#[test]
fn bx3_never_online_together() {
    let mut net = strangers(&["alice", "bob"], 3);
    away(&mut net, "bob");
    let id = search(&mut net, "alice", "bob");
    assert!(run_until(&mut net, 10 * MIN, |n| state(n, "alice", &id)
        == SearchState::Kept));
    away(&mut net, "alice");
    net.run_for(6 * DAY).expect("run");
    back(&mut net, "bob");
    reads(&mut net, "bob", BoxReading::Daily);
    assert!(seen(&mut net, 10 * MIN, "bob", "alice"), "on the sixth day");
    accept(&mut net, "bob", "alice");
    net.run_for(5 * MIN).expect("run");
    away(&mut net, "bob");
    net.run_for(2 * DAY).expect("run");
    // Both online, at last: the frame layer's longest pause is ten minutes.
    back(&mut net, "alice");
    back(&mut net, "bob");
    let t = net.now;
    assert!(
        meet(&mut net, 15 * MIN, "alice", "bob"),
        "{}",
        say_why(&mut net, "BX3", "alice", "bob")
    );
    report(&format!(
        "BX3 found on day 6, contact {} s after both are online",
        (net.now - t) / 1000
    ));
    talk(&mut net, "alice", "bob", "bx3");
    assert!(emptied(&mut net, 20 * MIN, "bob"));
}

// ---------------------------------------------------------------- BX4

/// Long records are not kept: the seeker is told, and the two still meet
/// while both sit at their screens.
#[test]
fn bx4_long_records_refused() {
    // i2pd that takes nothing from the future: found on the days the seeker
    // is online.
    let mut net = strangers(&["alice", "bob"], 4);
    net.netdb.i2pd_max_ahead_s = Some(600);
    let id = search(&mut net, "alice", "bob");
    assert!(run_until(&mut net, 15 * MIN, |n| state(n, "alice", &id)
        == SearchState::TodayOnly));
    reads(&mut net, "bob", BoxReading::Daily);
    assert!(seen(&mut net, 5 * MIN, "bob", "alice"), "the same day");

    // i2pd that keeps nothing as long as this: blocked, said so, and the
    // live case goes by Java.
    let mut net = strangers(&["alice", "bob"], 5);
    net.netdb.i2pd_max_term_s = Some(11 * 60);
    reads(&mut net, "bob", BoxReading::Daily);
    net.run_for(10 * MIN).expect("run");
    let id = search(&mut net, "alice", "bob");
    let t = net.now;
    assert!(run_until(&mut net, 15 * MIN, |n| state(n, "alice", &id)
        == SearchState::Blocked));
    let told = net.now - t;
    let nb = net.npub("bob");
    assert!(net.events("alice").contains(&NodeEvent::SearchChanged {
        id,
        npub: nb,
        state: SearchState::Blocked
    }));
    // Hours later they agree to be there together.
    net.run_for(5 * HOUR).expect("run");
    assert!(requests(&mut net, "bob").is_empty());
    let t = net.now;
    net.call("alice", |n, now| n.search_now(&id, now))
        .expect("search_now");
    screen(&mut net, "bob", true);
    assert!(seen(&mut net, 5 * MIN, "bob", "alice"), "through Java");
    report(&format!(
        "BX4 blocked: told after {} s; live through Java seen after {} s",
        told / 1000,
        (net.now - t) / 1000
    ));
    accept(&mut net, "bob", "alice");
    assert!(meet(&mut net, 5 * MIN, "alice", "bob"));

    // The half hour after the search was started needs no `search_now`.
    let mut net = strangers(&["alice", "bob"], 7);
    net.netdb.i2pd_max_term_s = Some(11 * 60);
    reads(&mut net, "bob", BoxReading::Daily);
    net.run_for(10 * MIN).expect("run");
    screen(&mut net, "bob", true);
    search(&mut net, "alice", "bob");
    assert!(seen(&mut net, 5 * MIN, "bob", "alice"), "at once by Java");

    // No network at all is not called blocked.
    let mut net = strangers(&["alice", "bob"], 6);
    net.netdb.down = true;
    let id = search(&mut net, "alice", "bob");
    net.run_for(HOUR).expect("run");
    assert_eq!(state(&mut net, "alice", &id), SearchState::Placing);
    net.netdb.down = false;
    assert!(run_until(&mut net, 15 * MIN, |n| state(n, "alice", &id)
        == SearchState::Kept));
}

// ---------------------------------------------------------------- BX5

/// A foreign signature, a request for another npub, changed words, an
/// invitation in other hands.
#[test]
fn bx5_refused() {
    let mut net = strangers(&["alice", "bob", "mallory"], 7);
    let (na, nb, nm) = (net.npub("alice"), net.npub("bob"), net.npub("mallory"));
    // Mallory names Alice as the seeker but can sign only for itself.
    let mut foreign = forged(&net, "mallory", "bob", 0x11);
    sign(&mut foreign, "mallory", &nb);
    foreign.npub = na;
    // Alice's own request to somebody else, sealed to Bob.
    let mut readdressed = forged(&net, "alice", "carol", 0x12);
    sign(&mut readdressed, "alice", &nm);
    // Alice's request to Bob with other words.
    let mut changed = forged(&net, "alice", "bob", 0x13);
    sign(&mut changed, "alice", &nb);
    changed.note = Some("send me money".into());
    // From the future, and one that is over.
    let mut future = forged(&net, "alice", "bob", 0x14);
    future.created_at += 3 * 3_600;
    sign(&mut future, "alice", &nb);
    let mut over = forged(&net, "alice", "bob", 0x15);
    over.created_at -= 2 * 86_400;
    over.expires_at -= 2 * 86_400;
    sign(&mut over, "alice", &nb);
    // Sealed to somebody else, and bytes that are no request at all.
    let mut other = forged(&net, "alice", "bob", 0x16);
    sign(&mut other, "alice", &nb);
    let mut noise = vec![0x55; CELL_LEN];
    noise[0] = 1;
    // Bob's own npub.
    let mut own = forged(&net, "bob", "bob", 0x17);
    sign(&mut own, "bob", &nb);
    plant(
        &mut net,
        "bob",
        0,
        &[
            sealed(&foreign, &nb, 1),
            sealed(&readdressed, &nb, 2),
            sealed(&changed, &nb, 3),
        ],
    );
    plant(
        &mut net,
        "bob",
        1,
        &[
            sealed(&future, &nb, 4),
            sealed(&over, &nb, 5),
            sealed(&other, &nm, 6),
        ],
    );
    plant(
        &mut net,
        "bob",
        2,
        &[
            Cell::from_bytes(&noise).expect("cell"),
            sealed(&own, &nb, 7),
        ],
    );
    reads(&mut net, "bob", BoxReading::Daily);
    screen(&mut net, "bob", true);
    net.run_for(5 * MIN).expect("run");
    assert!(
        requests(&mut net, "bob").is_empty(),
        "{:?}",
        requests(&mut net, "bob")
    );
    // foreign, readdressed, changed, sealed to another; the noise is no
    // sealed request. Each is opened once, however often it is read.
    let got: BTreeMap<&str, u64> = [
        "box_signature",
        "box_future",
        "box_expired",
        "box_own",
        "box_request_shape",
    ]
    .into_iter()
    .map(|k| (k, stat(&mut net, "bob", k)))
    .collect();
    assert_eq!(
        (got["box_signature"], got["box_request_shape"]),
        (4, 1),
        "{got:?}"
    );
    assert!(
        got["box_future"] > 0 && got["box_expired"] > 0 && got["box_own"] > 0,
        "{got:?}"
    );

    // The invitation in a request in other hands: Mallory got hold of the
    // whole request (Bob's stolen key, say) and uses it first.
    let id = search(&mut net, "alice", "bob");
    net.run_for(5 * MIN).expect("run");
    let row = net.n("alice").db().search(&id).expect("db").expect("row");
    let r = BoxRequest::decode(row.request.as_ref().expect("open")).expect("request");
    let mut inv: Invitation = r.invitation();
    assert_eq!(
        (inv.mode, inv.policy),
        (InviteMode::Once, Policy::AutoAccept)
    );
    let secret = key_of("nostr/alice");
    // an invitation is used by its URI: signed by its inviter, as only
    // Alice herself could, and within the seven days of one
    inv.expires_at = Some(net.now / 1000 + 86_400);
    inv.sign(secret.expose(), &[0; 32]).expect("sign");
    let uri = inv.to_uri().expect("uri");
    net.call("mallory", |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use");
    net.run_for(10 * MIN).expect("run");
    assert!(stat(&mut net, "alice", "enroll_not_for_requester") > 0);
    assert!(net.n("alice").db().claims().expect("claims").is_empty());
    assert!(!net.n("alice").db().is_active_peer(&nm).expect("db"));
    // Bob still can.
    screen(&mut net, "bob", true);
    assert!(seen(&mut net, 5 * MIN, "bob", "alice"));
    accept(&mut net, "bob", "alice");
    assert!(meet(&mut net, 5 * MIN, "alice", "bob"));
    report(
        "BX5 refused: a foreign signature, a request for another npub, changed words, one \
         sealed to another, noise, one from the future, one that is over, the owner's own; \
         the invitation used by somebody else: dropped, and the person looked for still used it",
    );
}

// ---------------------------------------------------------------- BX6

/// Ten people look for one at once; a tenth of the floodfills is lost every
/// day; all are seen within two days.
#[test]
fn bx6_ten_at_once() {
    let names = [
        "owner", "s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9",
    ];
    let mut net = strangers(&names, 8);
    let mut rng = Rng::new(8);
    for s in &names[1..] {
        search(&mut net, s, "owner");
    }
    net.run_for(15 * MIN).expect("run");
    for s in &names[1..] {
        away(&mut net, s);
    }
    let mut by = Vec::new();
    for day in 1..=2u64 {
        net.run_for(DAY).expect("run");
        net.netdb.churn(0.10, &mut rng);
        if day == 1 {
            reads(&mut net, "owner", BoxReading::Daily);
        }
        net.run_for(10 * MIN).expect("run");
        by.push(requests(&mut net, "owner").len());
    }
    net.run_for(3 * HOUR).expect("run");
    by.push(requests(&mut net, "owner").len());
    report(&format!("BX6 ten at once: seen by day {by:?}"));
    assert_eq!(*by.last().expect("days"), 10);
}

// ---------------------------------------------------------------- BX7

/// An attacker with the slot keys: it can stop a request from being found,
/// for a time and visibly; it cannot read, forge or change one, nor flood
/// the owner's queue beyond its limits.
#[test]
fn bx7_attacker() {
    let mut net = strangers(&["alice", "bob"], 9);
    let id = search_with(
        &mut net,
        "alice",
        "bob",
        &options("Alice", "a word for Bob only"),
    );
    assert!(run_until(&mut net, 10 * MIN, |n| state(n, "alice", &id)
        == SearchState::Kept));
    // It sees that cells are taken, and nothing in them: neither her npub
    // nor her words, nor her Destination.
    let na = net.npub("alice");
    let seen_cells = cells(&net, "bob");
    assert!(!seen_cells.is_empty());
    let dest = net
        .session_of("alice", Role::Enrollment)
        .expect("open")
        .1
        .signing;
    for (_, _, _, c) in &seen_cells {
        for secret in [&na[..], b"a word for Bob only", &dest] {
            assert!(!c.as_bytes().windows(secret.len()).any(|w| w == secret));
        }
    }
    // Every cell was sealed anew: no two days, slots or copies share bytes.
    let bytes: BTreeSet<&[u8]> = seen_cells.iter().map(|x| x.3.as_bytes()).collect();
    let places: BTreeSet<(u32, u8)> = seen_cells.iter().map(|x| (x.1, x.2)).collect();
    assert!(bytes.len() >= places.len());
    let mut starts = BTreeSet::new();
    for b in &bytes {
        assert!(starts.insert(&b[1..33]), "a one-time key used twice");
    }

    // It wipes the box, today's and every day's ahead, after the half hour
    // of the short record: the owner sees nothing, until the seeker's app
    // looks after its request the next day.
    net.run_for(HOUR).expect("run");
    let today = day_of(net.now);
    for s in &slot_seeds(&net.npub("bob")) {
        for day in today..=today + AHEAD_DAYS {
            plant_record(&mut net, s, day, &BoxRecord::default());
        }
    }
    reads(&mut net, "bob", BoxReading::Daily);
    net.run_for(10 * MIN).expect("run");
    assert!(requests(&mut net, "bob").is_empty(), "wiped");
    net.run_until(net.now - net.now % DAY + DAY + 5 * HOUR)
        .expect("run");
    screen(&mut net, "bob", true);
    assert!(
        seen(&mut net, 5 * MIN, "bob", "alice"),
        "put back the next day"
    );

    // It fills the box with valid requests of its own npubs, day by day:
    // 24 cells at once, the owner takes 20 an hour.
    let mut net = strangers(&["bob"], 10);
    let nb = net.npub("bob");
    let junk = |net: &mut SimNet, tag: &str| {
        let mut all = Vec::new();
        for i in 0..24u8 {
            let mut r = forged(net, "bob", "bob", i + 1);
            sign(&mut r, &format!("junk/{tag}/{i}"), &nb);
            all.push(sealed(&r, &nb, i + 1));
        }
        for (slot, c) in all.chunks(3).enumerate() {
            plant(net, "bob", slot, c);
        }
    };
    junk(&mut net, "0");
    reads(&mut net, "bob", BoxReading::Daily);
    net.run_for(MIN).expect("run");
    assert_eq!(requests(&mut net, "bob").len(), 20, "20 an hour");
    assert!(stat(&mut net, "bob", "box_rate") > 0);
    net.run_for(HOUR + MIN).expect("run");
    screen(&mut net, "bob", true);
    net.run_for(MIN).expect("run");
    assert_eq!(requests(&mut net, "bob").len(), 24);
    for i in 1..6 {
        net.run_for(HOUR + 20 * MIN).expect("run");
        junk(&mut net, &i.to_string());
        screen(&mut net, "bob", true);
        net.run_for(MIN).expect("run");
    }
    assert_eq!(requests(&mut net, "bob").len(), 100, "a queue of 100");
    assert!(stat(&mut net, "bob", "box_queue_evicted") > 0);
    report(
        "BX7 an attacker with the slot keys: reads neither who asks nor what; a box wiped on \
         all days is filled again on the next; 24 requests at once: 20 an hour, 100 in the queue",
    );
}

// ---------------------------------------------------------------- BX8

/// Two people look for each other: one contact, whatever the order, whoever
/// is online when, and with a request withdrawn.
#[test]
fn bx8_looking_for_each_other() {
    // Both online, up to a minute apart.
    let mut worst = 0;
    for (i, gap) in [0, 1, 5, 20, 40, 60].into_iter().enumerate() {
        for first in ["alice", "bob"] {
            let second = if first == "alice" { "bob" } else { "alice" };
            let mut net = strangers(&["alice", "bob"], 300 + i as u64);
            for who in ["alice", "bob"] {
                reads(&mut net, who, BoxReading::Daily);
                screen(&mut net, who, true);
            }
            search(&mut net, first, second);
            net.run_for(gap * SEC).expect("run");
            search(&mut net, second, first);
            let t = net.now;
            assert!(
                meet(&mut net, 10 * MIN, "alice", "bob"),
                "{}",
                say_why(
                    &mut net,
                    &format!("gap {gap} s, {first} first"),
                    "alice",
                    "bob"
                )
            );
            worst = worst.max(net.now - t);
            for who in ["alice", "bob"] {
                assert!(emptied(&mut net, 20 * MIN, who), "gap {gap}: box of {who}");
                assert!(requests(&mut net, who).is_empty());
            }
        }
    }
    report(&format!(
        "BX8 both at once: one contact after {} s at worst",
        worst / 1000
    ));

    // Online by turns for days, sessions of a few minutes, some of them
    // together; daily readings only.
    let mut days = Vec::new();
    for seed in 0..seeds(6) {
        let mut net = strangers(&["alice", "bob"], 320 + seed);
        let mut rng = Rng::new(77 + seed);
        for who in ["alice", "bob"] {
            reads(&mut net, who, BoxReading::Daily);
        }
        search(&mut net, "alice", "bob");
        net.run_for(4 * MIN).expect("run");
        away(&mut net, "alice");
        search(&mut net, "bob", "alice");
        net.run_for(4 * MIN).expect("run");
        away(&mut net, "bob");
        let t = net.now;
        let mut met = false;
        for _ in 0..60 {
            net.run_for(rng.below(8 * HOUR)).expect("run");
            let turn = rng.below(3);
            for (who, on) in [("alice", turn != 1), ("bob", turn != 0)] {
                if on {
                    back(&mut net, who);
                }
            }
            net.run_for(12 * MIN + rng.below(10 * MIN)).expect("run");
            met = one_contact(&mut net, "alice", "bob");
            if met {
                break;
            }
            away(&mut net, "alice");
            away(&mut net, "bob");
        }
        for who in ["alice", "bob"] {
            back(&mut net, who);
        }
        assert!(
            met,
            "seed {seed}: {}",
            say_why(&mut net, "by turns", "alice", "bob")
        );
        days.push((net.now - t) / HOUR);
        talk(&mut net, "alice", "bob", "bx8");
    }
    report(&format!("BX8 by turns: one contact after {days:?} hours"));

    // One withdraws its own request and then accepts the other's.
    for (w, o) in [("alice", "bob"), ("bob", "alice")] {
        let mut net = strangers(&["alice", "bob"], 340);
        reads(&mut net, w, BoxReading::Daily);
        let id = search(&mut net, w, o);
        net.run_for(5 * MIN).expect("run");
        // the other has used it while its answer cannot come
        net.call(w, |n, now| n.withdraw_search(&id, now))
            .expect("withdraw");
        assert_eq!(state(&mut net, w, &id), SearchState::Withdrawn);
        search(&mut net, o, w);
        net.run_for(2 * MIN).expect("run");
        reads(&mut net, o, BoxReading::Daily);
        screen(&mut net, w, true);
        assert!(seen(&mut net, 5 * MIN, w, o));
        accept(&mut net, w, o);
        assert!(meet(&mut net, 10 * MIN, "alice", "bob"), "{w} withdrew");
    }

    // A search for somebody whose request waits already accepts it.
    let mut net = strangers(&["alice", "bob"], 341);
    search(&mut net, "alice", "bob");
    net.run_for(MIN).expect("run");
    reads(&mut net, "bob", BoxReading::Daily);
    assert!(seen(&mut net, 5 * MIN, "bob", "alice"));
    let na = net.npub("alice");
    let got = net
        .call("bob", |n, now| {
            n.search(&na, &SearchOptions::default(), now)
        })
        .expect("search");
    assert_eq!(got, SearchStart::Accepted);
    assert!(meet(&mut net, 5 * MIN, "alice", "bob"));
    assert!(net.n("bob").searches().expect("s").is_empty());

    // She asked by a link and looks for him beside that, so her request in
    // the box is later than the one he accepts: that enrollment goes on, and
    // a cell that turns up again afterwards asks nothing.
    let mut net = strangers(&["alice", "bob"], 342);
    let (_, uri) = net
        .call("bob", |n, now| n.create_link(&LinkOptions::default(), now))
        .expect("link");
    net.run_for(MIN).expect("run");
    net.call("alice", |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use");
    net.run_for(20 * SEC).expect("run");
    search(&mut net, "alice", "bob");
    net.run_for(3 * MIN).expect("run");
    away(&mut net, "alice");
    accept(&mut net, "bob", "alice");
    let planted: Vec<Cell> = cells(&net, "bob")
        .into_iter()
        .map(|c| c.3)
        .take(1)
        .collect();
    reads(&mut net, "bob", BoxReading::Daily);
    net.run_for(MIN).expect("run");
    assert!(stat(&mut net, "bob", "box_already_contact") > 0);
    back(&mut net, "alice");
    assert!(
        meet(&mut net, 5 * MIN, "alice", "bob"),
        "{}",
        say_why(&mut net, "beside a link", "alice", "bob")
    );
    assert!(emptied(&mut net, 20 * MIN, "bob"));
    plant(&mut net, "bob", 0, &planted);
    screen(&mut net, "bob", true);
    net.run_for(3 * MIN).expect("run");
    assert!(requests(&mut net, "bob").is_empty());
    for who in ["alice", "bob"] {
        assert_eq!(stat(&mut net, who, "enroll_given_up"), 0, "{who}");
    }

    // His own request, later than hers, is with her: a cell of hers she has
    // withdrawn is no question to him, and saying yes to it would give his
    // own up for one nobody answers.
    let mut net = strangers(&["alice", "bob"], 343);
    let na = net.npub("alice");
    let (_, uri) = net
        .call("alice", |n, now| {
            n.create_link(&LinkOptions::default(), now)
        })
        .expect("link");
    let id = search(&mut net, "alice", "bob");
    net.run_for(5 * MIN).expect("run");
    let planted: Vec<Cell> = cells(&net, "bob")
        .into_iter()
        .map(|c| c.3)
        .take(1)
        .collect();
    net.call("alice", |n, now| n.withdraw_search(&id, now))
        .expect("withdraw");
    assert!(emptied(&mut net, 20 * MIN, "bob"));
    net.call("bob", |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use");
    net.run_for(MIN).expect("run");
    plant(&mut net, "bob", 0, &planted);
    reads(&mut net, "bob", BoxReading::Daily);
    net.run_for(5 * MIN).expect("run");
    assert!(stat(&mut net, "bob", "box_request_queued") > 0, "read");
    assert!(requests(&mut net, "bob").is_empty(), "not asked");
    assert!(matches!(
        net.call("bob", |n, now| n.accept_request(&id, &na, now)),
        Err(NodeError::Refused("enrollment_pending"))
    ));
    accept(&mut net, "alice", "bob");
    assert!(meet(&mut net, 5 * MIN, "alice", "bob"));
}

// ---------------------------------------------------------------- BX9

/// Without the user the box is read once a day at most, never yesterday's
/// slots, minutes apart from the boxes of others; switched off, no more.
#[test]
fn bx9_readings() {
    let mut net = strangers(&["bob", "carol"], 11);
    let mut rng = Rng::new(11);
    let bob = net.idx("bob");
    reads(&mut net, "bob", BoxReading::Daily);
    let id = search(&mut net, "bob", "carol");
    net.run_for(HOUR).expect("run");
    let from = net.netdb.log.len();
    let own = slot_seeds(&net.npub("bob"));
    // Two weeks of sessions of any length, day and night.
    for _ in 0..90 {
        net.run_for(rng.below(4 * HOUR)).expect("run");
        away(&mut net, "bob");
        net.run_for(rng.below(4 * HOUR)).expect("run");
        back(&mut net, "bob");
    }
    let mut per_day: BTreeMap<u32, u32> = BTreeMap::new();
    let mut last: Option<(bool, u64)> = None;
    let (mut started, mut close) = (0, u64::MAX);
    for r in &net.netdb.log[from..] {
        if r.node != bob {
            continue;
        }
        let mine = own.contains(&r.seeds[0]);
        if mine {
            assert!(!r.publish);
            assert_eq!((r.seeds.len(), r.floodfills), (8, 3));
            assert_eq!(r.kind, FloodfillKind::I2pd, "Java only at the screen");
            assert_eq!(r.day, day_of(r.at), "today's slots only");
            *per_day.entry(r.day).or_default() += 1;
            started += 1;
        }
        assert!(
            r.seeds.iter().all(|s| own.contains(s) == mine),
            "never mixed"
        );
        if let Some((m, at)) = last
            && m != mine
        {
            close = close.min(r.at - at);
        }
        last = Some((mine, r.at));
    }
    report(&format!(
        "BX9 {started} readings on {} days, at least {} s apart from the boxes of others",
        per_day.len(),
        close / 1000
    ));
    assert!(per_day.values().all(|n| *n == 1), "{per_day:?}");
    assert!(per_day.len() >= 10, "read on most days: {per_day:?}");
    // (an answer takes up to 7 s in the model)
    assert!(close + 10 * SEC >= APART_MS, "{close}");
    assert_eq!(state(&mut net, "bob", &id), SearchState::Kept);

    // "Look now" for somebody in the first minute after the start: the own
    // box, due a minute or two later, waits.
    let mut net = strangers(&["bob", "carol"], 26);
    let own = slot_seeds(&net.npub("bob"));
    reads(&mut net, "bob", BoxReading::Daily);
    let id = search(&mut net, "bob", "carol");
    net.run_for(10 * MIN).expect("run");
    away(&mut net, "bob");
    net.run_for(DAY).expect("run");
    let n0 = net.netdb.log.len();
    back(&mut net, "bob");
    net.run_for(40 * SEC).expect("run");
    net.call("bob", |n, now| n.search_now(&id, now))
        .expect("search_now");
    net.run_for(30 * MIN).expect("run");
    let log = &net.netdb.log[n0..];
    let i = log
        .iter()
        .position(|r| own.contains(&r.seeds[0]))
        .expect("read");
    let last = log[..i].iter().map(|r| r.at).max().expect("the search");
    assert!(
        log[i].at - last + 10 * SEC >= APART_MS,
        "{}",
        log[i].at - last
    );

    // Running through: once a day too, not at the stroke of midnight.
    let mut net = strangers(&["bob"], 12);
    reads(&mut net, "bob", BoxReading::Daily);
    net.run_for(6 * DAY).expect("run");
    let times: Vec<u64> = net.netdb.log.iter().skip(2).map(|r| r.at % DAY).collect();
    assert_eq!(times.len(), 6, "{times:?}");
    assert!(times.iter().all(|t| *t <= 2 * HOUR + MIN), "{times:?}");
    assert!(
        times.iter().max() > times.iter().min().map(|t| t + 5 * MIN).as_ref(),
        "{times:?}"
    );

    // Off: nothing more, whatever is on the screen, also after a start, and
    // an answer on its way is not looked at.
    let mut net = strangers(&["alice", "bob"], 13);
    search(&mut net, "alice", "bob");
    net.run_for(5 * MIN).expect("run");
    let bob = net.idx("bob");
    reads(&mut net, "bob", BoxReading::Daily);
    net.run_for(SEC).expect("run");
    reads(&mut net, "bob", BoxReading::Off);
    let asked = |net: &SimNet| net.netdb.log.iter().filter(|r| r.node == bob).count();
    net.run_for(10 * SEC).expect("run");
    let n0 = asked(&net);
    screen(&mut net, "bob", true);
    net.call("bob", |n, now| n.npub_copied(now))
        .expect("copied");
    net.run_for(DAY).expect("run");
    let i = net.idx("bob");
    net.restart(i).expect("restart");
    net.run_for(DAY).expect("run");
    assert_eq!(asked(&net), n0);
    assert!(requests(&mut net, "bob").is_empty());

    // Once an hour for a node that never sleeps.
    let mut net = strangers(&["bob"], 14);
    reads(&mut net, "bob", BoxReading::Hourly);
    net.run_for(DAY).expect("run");
    let n = net.netdb.log.len();
    assert!((22..=30).contains(&n), "{n}");
}

// --------------------------------------------------------------- BX10

/// The term: the request ends, the user is asked; a renewal takes the place
/// of the old one, waiting or accepted.
#[test]
fn bx10_term_and_renewal() {
    let mut net = strangers(&["alice", "bob"], 15);
    let (na, nb) = (net.npub("alice"), net.npub("bob"));
    let two_days = SearchOptions {
        lifetime_s: 2 * 86_400,
        ..options("", "first")
    };
    let old = search_with(&mut net, "alice", "bob", &two_days);
    net.run_for(MIN).expect("run");
    reads(&mut net, "bob", BoxReading::Daily);
    assert!(seen(&mut net, 5 * MIN, "bob", "alice"));
    // Nothing is put for a day after the term.
    let days: BTreeSet<u32> = cells(&net, "bob").iter().map(|c| c.1).collect();
    assert_eq!(days.len(), 3, "{days:?}");
    let _ = net.events("alice");
    net.run_for(2 * DAY + 5 * MIN).expect("run");
    assert_eq!(state(&mut net, "alice", &old), SearchState::Expired);
    let ev = net.events("alice");
    assert!(ev.contains(&NodeEvent::SearchChanged {
        id: old,
        npub: nb,
        state: SearchState::Expired
    }));
    assert!(
        !ev.iter()
            .any(|e| matches!(e, NodeEvent::InvitationExpired { .. }))
    );
    assert!(requests(&mut net, "bob").is_empty(), "gone at its term");

    // Renewed while the old one waits: one request, the newer.
    let first = search_with(&mut net, "alice", "bob", &options("", "again"));
    screen(&mut net, "bob", true);
    assert!(seen(&mut net, 5 * MIN, "bob", "alice"));
    net.run_for(HOUR).expect("run");
    let second = search_with(&mut net, "alice", "bob", &options("", "once more"));
    assert_eq!(state(&mut net, "alice", &first), SearchState::Withdrawn);
    screen(&mut net, "bob", true);
    net.run_for(5 * MIN).expect("run");
    let q = requests(&mut net, "bob");
    assert_eq!(q.len(), 1);
    assert_eq!((q[0].id, q[0].note.as_deref()), (second, Some("once more")));

    // Accepted while the seeker is away; the seeker, back, looks on anew
    // before the answer reaches it: the newer request goes on by itself.
    away(&mut net, "alice");
    accept(&mut net, "bob", "alice");
    net.run_for(5 * MIN).expect("run");
    net.partitions.push(inim_node::sim::Partition {
        from_ms: net.now,
        until_ms: net.now + 3 * HOUR,
        side: BTreeSet::from([0]),
    });
    back(&mut net, "alice");
    let third = search_with(&mut net, "alice", "bob", &options("", "third"));
    net.run_for(10 * MIN).expect("run");
    screen(&mut net, "bob", true);
    net.run_for(5 * MIN).expect("run");
    let row = net
        .n("bob")
        .db()
        .box_request(&na, &third)
        .expect("db")
        .expect("row");
    assert_eq!(row.state, "used", "no second question");
    assert!(
        meet(&mut net, 6 * HOUR, "alice", "bob") || {
            // what is left of the replaced request is history
            let v = loose_ends(&mut net, "bob", "alice");
            v == ["bob: my request rejected"] && groups_with(&mut net, "bob", "alice").len() == 1
        },
        "{}",
        say_why(&mut net, "BX10", "alice", "bob")
    );
    talk(&mut net, "alice", "bob", "bx10");

    // The old request, brought back by somebody after the new one was
    // seen, is stale.
    let mut net = strangers(&["alice", "bob"], 16);
    let nb = net.npub("bob");
    let mut early = forged(&net, "alice", "bob", 1);
    sign(&mut early, "alice", &nb);
    let mut later = forged(&net, "alice", "bob", 2);
    later.created_at += 60;
    sign(&mut later, "alice", &nb);
    plant(&mut net, "bob", 0, &[sealed(&later, &nb, 1)]);
    reads(&mut net, "bob", BoxReading::Daily);
    net.run_for(MIN).expect("run");
    plant(&mut net, "bob", 0, &[sealed(&early, &nb, 2)]);
    screen(&mut net, "bob", true);
    net.run_for(3 * MIN).expect("run");
    let q = requests(&mut net, "bob");
    assert_eq!((q.len(), q[0].id), (1, [2; 16]));
    assert!(stat(&mut net, "bob", "box_stale") > 0);
    report(
        "BX10 a request ends at its term and the seeker is told; a renewal replaces the old \
         request, waiting or accepted, without a second question; an old one brought back: stale",
    );
}

// --------------------------------------------------------------- BX11

/// What a later version writes does not break this one.
#[test]
fn bx11_later_versions() {
    let mut net = strangers(&["alice", "bob", "carol"], 17);
    let nb = net.npub("bob");
    // A request with an extension this version does not know, beside a cell
    // of a type it does not know.
    let mut r = forged(&net, "carol", "bob", 0x21);
    r.ext = Map::from([(
        Key::from("hub"),
        Value::map([("a", Value::Bytes(vec![1; 100])), ("later", Value::Null)]),
    )]);
    sign(&mut r, "carol", &nb);
    let mut b = vec![0x77; CELL_LEN];
    b[0] = 200;
    let unknown = Cell::from_bytes(&b).expect("cell");
    assert_eq!(unknown.kind(), CellKind::Unknown(200));
    for slot in 0..8 {
        plant(
            &mut net,
            "bob",
            slot,
            &[unknown.clone(), sealed(&r, &nb, slot as u8 + 1)],
        );
    }
    reads(&mut net, "bob", BoxReading::Daily);
    net.run_for(MIN).expect("run");
    let q = requests(&mut net, "bob");
    assert_eq!(
        (q.len(), q[0].npub),
        (1, net.npub("carol")),
        "taken as it is"
    );
    assert!(stat(&mut net, "bob", "box_cell_unknown") > 0);
    // A writer of this version keeps both beside its own.
    search(&mut net, "alice", "bob");
    net.run_for(5 * MIN).expect("run");
    let today = day_of(net.now);
    let there = cells(&net, "bob");
    let kept: BTreeSet<u8> = there
        .iter()
        .filter(|x| x.1 == today && x.3 == unknown)
        .map(|x| x.2)
        .collect();
    assert_eq!(kept.len(), 8, "{kept:?}");
    screen(&mut net, "bob", true);
    assert!(seen(&mut net, 5 * MIN, "bob", "alice"));
    report(
        "BX11 of a later version: an unknown extension taken and skipped, a cell of an unknown \
         type skipped by the reader and kept by the writer in all 8 slots",
    );
}

// --------------------------------------------------------------- BX12

/// A crash at any step on either side, and searches ended just before one.
#[test]
fn bx12_crashes() {
    let points = [
        ("alice", CrashPoint::SearchAfterPersisted),
        ("bob", CrashPoint::BoxAfterRequestPersisted),
        ("bob", CrashPoint::EnrollAfterRequestPersisted),
        ("alice", CrashPoint::EnrollAfterClaimPersisted),
        ("alice", CrashPoint::EnrollAfterAcceptPersisted),
        ("bob", CrashPoint::EnrollAfterResponseStored),
        ("alice", CrashPoint::EnrollAfterResponseDelivered),
        ("alice", CrashPoint::EnrollAfterGroupCreated),
    ];
    for (i, (who, point)) in points.iter().copied().enumerate() {
        let mut net = strangers(&["alice", "bob"], 400 + i as u64);
        let nb = net.npub("bob");
        reads(&mut net, "bob", BoxReading::Daily);
        net.run_for(2 * MIN).expect("run");
        net.n(who).arm_crash(point);
        let r = net.call("alice", |n, now| {
            n.search(&nb, &SearchOptions::default(), now)
        });
        if point == CrashPoint::SearchAfterPersisted {
            assert!(matches!(r, Err(NodeError::Crashed(_))), "{point:?}");
        } else {
            r.expect("search");
        }
        let mut crashed = false;
        let mut accepted = false;
        let until = net.now + 40 * MIN;
        while net.now < until && !one_contact(&mut net, "alice", "bob") {
            for w in ["alice", "bob"] {
                if !net.is_up(net.idx(w)) {
                    crashed = true;
                    net.run_for(20 * SEC).expect("run");
                    back(&mut net, w);
                }
            }
            if net.now % (3 * MIN) < SEC {
                screen(&mut net, "bob", true);
            }
            if !accepted && !requests(&mut net, "bob").is_empty() {
                let q = requests(&mut net, "bob").remove(0);
                accepted = net
                    .call("bob", |n, now| n.accept_request(&q.id, &q.npub, now))
                    .is_ok();
            }
            net.run_for(SEC).expect("run");
        }
        assert!(crashed, "{point:?} not reached");
        assert!(
            one_contact(&mut net, "alice", "bob"),
            "{}",
            say_why(&mut net, &format!("{point:?}"), "alice", "bob")
        );
        assert!(emptied(&mut net, 30 * MIN, "bob"), "{point:?}: cells left");
        assert!(no_search_left(&mut net, "alice"), "{point:?}");
    }

    // Withdrawn, and the app closed at once: the cells go at the next
    // start, whenever that is; the next day none is left either.
    for closed_after in [0, 2 * SEC, 6 * SEC] {
        let mut net = strangers(&["alice", "bob"], 420);
        let id = search(&mut net, "alice", "bob");
        net.run_for(5 * MIN).expect("run");
        assert!(!cells(&net, "bob").is_empty());
        net.call("alice", |n, now| n.withdraw_search(&id, now))
            .expect("withdraw");
        net.run_for(closed_after).expect("run");
        away(&mut net, "alice");
        net.run_for(3 * HOUR).expect("run");
        back(&mut net, "alice");
        assert!(
            emptied(&mut net, 20 * MIN, "bob"),
            "closed after {closed_after} ms"
        );
        assert!(run_until(&mut net, 5 * MIN, |n| no_search_left(n, "alice")));
        // Its invitation is as good as revoked.
        assert_eq!(
            net.n("alice")
                .invitation_state(&id)
                .expect("state")
                .as_deref(),
            Some("revoked")
        );
    }
    report(&format!(
        "BX12 a crash at each of {} points: one contact, one group, no cell left; withdrawn and \
         closed at once (3 runs): the cells go at the next start",
        points.len()
    ));
}

// --------------------------------------------------------------- BX13

/// Accepted while the seeker is away for weeks: the owner's request stays
/// good (a fresh KeyPackage), survives a move of its lane, and is answered
/// when the seeker is back.
#[test]
fn bx13_away_for_weeks() {
    let mut net = strangers(&["alice", "bob"], 18);
    let na = net.npub("alice");
    let year = SearchOptions {
        lifetime_s: MAX_BOX_LIFETIME_S,
        ..SearchOptions::default()
    };
    let id = search_with(&mut net, "alice", "bob", &year);
    net.run_for(MIN).expect("run");
    reads(&mut net, "bob", BoxReading::Daily);
    assert!(seen(&mut net, 5 * MIN, "bob", "alice"));
    away(&mut net, "alice");
    accept(&mut net, "bob", "alice");
    let request = |net: &mut SimNet| {
        let r = net
            .n("bob")
            .db()
            .invite_in(&id, &na)
            .expect("db")
            .expect("row");
        (r.state, EnrollReq::decode(&r.request).expect("request"))
    };
    let (_, before) = request(&mut net);
    // Its KeyPackage is good for 25 days by the machine's clock, and the
    // simulated one runs 9 to 33 hours ahead of that ([`SimNet::unpaired_at`]):
    // here between day 23.6 and day 24.6, by the time of day of the run.
    net.run_for(23 * DAY).expect("run");
    assert_eq!(request(&mut net).1, before, "good for 23 days");
    net.run_for(3 * DAY).expect("run");
    let (st, after) = request(&mut net);
    assert_eq!(st, "requested");
    assert!(stat(&mut net, "bob", "enroll_request_renewed") > 0);
    assert_ne!(after.key_package, before.key_package);
    assert!(after.created_at > before.created_at);
    assert_eq!(
        (after.id, after.kba_pub, after.kab_priv),
        (before.id, before.kba_pub, before.kab_priv)
    );
    after.verify().expect("signed again");
    // The lane moves (a lost device): not held up by a request to somebody
    // who may be away for a year.
    net.call("bob", |n, now| n.migrate_lane(1, now))
        .expect("migrate");
    net.run_for(MIN).expect("run");
    assert_ne!(request(&mut net).1.card.dest, after.card.dest);
    back(&mut net, "alice");
    let t = net.now;
    assert!(
        meet(&mut net, 20 * MIN, "alice", "bob"),
        "{}",
        say_why(&mut net, "BX13", "alice", "bob")
    );
    report(&format!(
        "BX13 away for 26 days: contact {} s after coming back",
        (net.now - t) / 1000
    ));
    talk(&mut net, "alice", "bob", "bx13");

    // The renewed request meets the acceptance of the old one: the answer
    // to the old one never came.
    let mut net = strangers(&["alice", "bob"], 19);
    let id = search_with(&mut net, "alice", "bob", &year);
    net.run_for(MIN).expect("run");
    reads(&mut net, "bob", BoxReading::Daily);
    assert!(seen(&mut net, 5 * MIN, "bob", "alice"));
    // Alice's answers are lost from now on.
    net.drop_filter = Some(Box::new(|s| s.from == 0));
    accept(&mut net, "bob", "alice");
    assert!(run_until(&mut net, 5 * MIN, |n| {
        let c = n.n("alice").db().claims().expect("claims");
        c.iter().any(|c| c.state == "accepted")
    }));
    net.run_for(26 * DAY).expect("run");
    assert_eq!(state(&mut net, "alice", &id), SearchState::Found);
    net.drop_filter = None;
    assert!(
        meet(&mut net, 20 * MIN, "alice", "bob"),
        "{}",
        say_why(&mut net, "BX13", "alice", "bob")
    );
    assert!(stat(&mut net, "alice", "enroll_request_replaced") > 0);
    talk(&mut net, "alice", "bob", "bx13b");
}

// --------------------------------------------------------------- BX14

/// The ways a person asks to be added again.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Box,
    /// The public link the two met by.
    Link,
    Once,
}

/// Alice's files are gone; she has her nsec.
fn new_device(net: &mut SimNet, who: &str) {
    away(net, who);
    let i = net.idx(who);
    let o = net.nodes[i].opts.clone();
    for f in [&o.inim_db, &o.engine_db] {
        for x in ["", "-wal", "-shm"] {
            let mut p = f.clone().into_os_string();
            p.push(x);
            let _ = std::fs::remove_file(p);
        }
    }
    back(net, who);
}

/// A copy of the last request `by` sent to a link of `to`, handed to it once
/// more.
fn late_copy(net: &mut SimNet, by: &str, to: &str) {
    let (from, at) = (net.idx(by), net.idx(to));
    let sent = net
        .log
        .iter()
        .rfind(|s| {
            s.from == from
                && s.to == Some(at)
                && Frame::decode(&s.bytes).is_ok_and(|f| f.t == FrameType::EnrollReq)
        })
        .cloned()
        .expect("a request");
    let local = sent.local_to.expect("resolved");
    let dest = net.n(by).db().local_dests().expect("dests");
    let hash = dest
        .iter()
        .find(|d| d.id == sent.local_from)
        .expect("lane")
        .hash;
    // (dropped as a conflict with the row that made them contacts)
    let before = stat(net, to, "enroll_conflicting_request");
    net.inject_at(at, local, hash, &sent.bytes).expect("inject");
    assert!(
        stat(net, to, "enroll_conflicting_request") > before,
        "an old one"
    );
}

/// Texts both ways in the group both have beside those in `old`.
fn new_group_talks(net: &mut SimNet, a: &str, b: &str, old: &[Vec<u8>], what: &str) {
    let ok = run_until(net, 10 * MIN, |n| {
        let gb = groups_with(n, b, a);
        groups_with(n, a, b)
            .iter()
            .any(|g| !old.contains(g) && gb.contains(g))
    });
    assert!(ok, "{what}: {}", say_why(net, "BX14", a, b));
    let g = groups_with(net, a, b)
        .into_iter()
        .find(|g| !old.contains(g))
        .expect("the new group");
    say_now(net, a, &g, "here again");
    say_now(net, b, &g, "welcome back");
    assert!(
        run_until(net, 5 * MIN, |n| {
            texts(n, b, &g).iter().any(|(_, t)| t == "here again")
                && texts(n, a, &g).iter().any(|(_, t)| t == "welcome back")
        }),
        "{what}: messages"
    );
}

/// A contact lost on one side only (a new device, or removed there) finds
/// its way back: the other is asked, and nothing changes before it agrees.
#[test]
fn bx14_asks_again() {
    let mut runs = 0;
    for way in [Way::Box, Way::Link, Way::Once] {
        for lost in ["new device", "removed"] {
            let what = format!("{lost}, asks by {way:?}");
            let mut net = strangers(&["alice", "bob"], 20);
            let (na, nb) = (net.npub("alice"), net.npub("bob"));
            reads(&mut net, "bob", BoxReading::Daily);
            let (_, link) = net
                .call("bob", |n, now| n.create_link(&LinkOptions::default(), now))
                .expect("link");
            net.run_for(MIN).expect("run");
            if way == Way::Link {
                net.call("alice", |n, now| n.use_invitation(&link, None, None, now))
                    .expect("use");
                assert!(run_until(&mut net, 5 * MIN, |n| requests(n, "bob").len() == 1));
            } else {
                search(&mut net, "alice", "bob");
                screen(&mut net, "bob", true);
                assert!(seen(&mut net, 5 * MIN, "bob", "alice"));
            }
            accept(&mut net, "bob", "alice");
            assert!(meet(&mut net, 5 * MIN, "alice", "bob"), "{what}");
            assert!(emptied(&mut net, 20 * MIN, "bob"));
            let old = groups_with(&mut net, "bob", "alice");
            let sas = net.n("bob").enrollment_sas(&na).expect("sas").expect("sas");
            net.run_for(HOUR).expect("run");
            if lost == "removed" {
                net.call("alice", |n, now| n.revoke_contact(&nb, now))
                    .expect("revoke");
            } else {
                new_device(&mut net, "alice");
            }
            net.run_for(MIN).expect("run");
            // She asks; Bob refuses; she asks once more. One request a
            // person, and one refused does not come up again.
            let once = net
                .call("bob", |n, now| {
                    n.create_invitation(&InviteOptions::default(), now)
                })
                .expect("invite")
                .1;
            net.run_for(MIN).expect("run");
            let ask = |net: &mut SimNet, note: &str| -> [u8; 16] {
                let uri = if way == Way::Link { &link } else { &once };
                if way == Way::Box {
                    let id = search_with(net, "alice", "bob", &options("Alice", note));
                    screen(net, "bob", true);
                    id
                } else {
                    net.call("alice", |n, now| {
                        n.use_invitation(uri, Some("Alice"), Some(note), now)
                    })
                    .expect("use")
                }
            };
            let mut id = ask(&mut net, "new phone");
            assert!(seen(&mut net, 5 * MIN, "bob", "alice"), "{what}");
            let q = requests(&mut net, "bob");
            assert_eq!((q.len(), q[0].id, q[0].again), (1, id, true), "{what}");
            assert_eq!(q[0].by_npub, way == Way::Box);
            if way != Way::Once {
                // (a one-time invitation takes one request of hers)
                net.call("bob", |n, now| n.reject_request(&id, &na, now))
                    .expect("reject");
                let i = net.idx("bob");
                net.restart(i).expect("restart");
                screen(&mut net, "bob", true);
                net.run_for(10 * MIN).expect("run");
                if way == Way::Link {
                    late_copy(&mut net, "alice", "bob");
                }
                assert!(requests(&mut net, "bob").is_empty(), "{what}: refused");
                if way == Way::Link {
                    // her request is still open at her: she gives it up
                    net.call("alice", |n, now| n.block(&nb, now))
                        .expect("block");
                    net.call("alice", |n, now| n.unblock(&nb, now))
                        .expect("unblock");
                }
                id = ask(&mut net, "it is really me");
                assert!(seen(&mut net, 5 * MIN, "bob", "alice"), "{what}");
            }
            if way == Way::Link {
                // and by npub as well: still one, the newer
                let newer = search_with(&mut net, "alice", "bob", &options("Alice", "both ways"));
                screen(&mut net, "bob", true);
                assert!(run_until(&mut net, 5 * MIN, |n| {
                    let q = requests(n, "bob");
                    q.len() == 1 && q[0].id == newer
                }));
                net.call("alice", |n, now| n.withdraw_search(&newer, now))
                    .expect("withdraw");
            }
            // Nothing has changed: she is a contact as before, texts to the
            // old conversation are taken (whoever still has it gets them).
            assert!(net.n("bob").db().is_active_peer(&na).expect("db"));
            assert!(net.n("bob").revocation_status(&na).expect("r").is_none());
            say_now(&mut net, "bob", &old[0], "is it you?");
            // Bob agrees; his node dies between the end of the old access
            // and the new one: the request waits for him still.
            let i = net.idx("bob");
            net.restart(i).expect("restart");
            net.run_for(MIN).expect("run");
            net.n("bob").arm_crash(CrashPoint::AgainAfterOldRevoked);
            let r = net.call("bob", |n, now| n.accept_request(&id, &na, now));
            assert!(matches!(r, Err(NodeError::Crashed(_))), "{what}: {r:?}");
            net.run_for(20 * SEC).expect("run");
            back(&mut net, "bob");
            net.run_for(MIN).expect("run");
            assert!(net.n("bob").revocation_status(&na).expect("r").is_some());
            let q = requests(&mut net, "bob");
            assert!(q.iter().any(|q| q.npub == na && !q.again), "{what}: {q:?}");
            // Two more crashes: whoever made the group before it knows that
            // it is to be made (the old one is not it), and whoever waits
            // for it (nor there).
            let (makes, joins) = if way == Way::Box {
                ("alice", "bob")
            } else {
                ("bob", "alice")
            };
            net.n(makes)
                .arm_crash(CrashPoint::EnrollAfterResponseDelivered);
            net.n(joins)
                .arm_crash(CrashPoint::EnrollAfterResponseStored);
            accept(&mut net, "bob", "alice");
            for who in [joins, makes] {
                let i = net.idx(who);
                assert!(
                    run_until(&mut net, 5 * MIN, |n| !n.is_up(i)),
                    "{what}: {who}"
                );
                net.run_for(20 * SEC).expect("run");
                back(&mut net, who);
                if who == joins {
                    let p = net.npub(makes);
                    let waits = net.n(who).db().invite_ins().expect("in");
                    assert!(
                        waits
                            .iter()
                            .any(|r| r.inviter == p && r.state == "accepted"),
                        "{what}: no group yet"
                    );
                }
            }
            // The new group carries texts both ways, also from the very
            // Destination that was revoked; the safety number is another.
            new_group_talks(&mut net, "alice", "bob", &old, &what);
            let new = net.n("bob").enrollment_sas(&na).expect("sas").expect("sas");
            assert_ne!(new, sas, "{what}: to be compared again");
            assert!(requests(&mut net, "bob").is_empty(), "{what}");
            assert!(net.refusals.is_empty(), "{what}: {:?}", net.refusals);
            runs += 1;
        }
    }

    // What can be answered no more asks no more: the invitation revoked
    // meanwhile, the request to a link too old.
    let mut net = strangers(&["alice", "bob"], 27);
    let (na, nb) = (net.npub("alice"), net.npub("bob"));
    let (link_id, link) = net
        .call("bob", |n, now| n.create_link(&LinkOptions::default(), now))
        .expect("link");
    net.run_for(MIN).expect("run");
    net.call("alice", |n, now| n.use_invitation(&link, None, None, now))
        .expect("use");
    assert!(run_until(&mut net, 5 * MIN, |n| requests(n, "bob").len() == 1));
    accept(&mut net, "bob", "alice");
    assert!(meet(&mut net, 5 * MIN, "alice", "bob"));
    net.call("alice", |n, now| n.revoke_contact(&nb, now))
        .expect("revoke");
    let (once_id, once) = net
        .call("bob", |n, now| {
            n.create_invitation(&InviteOptions::default(), now)
        })
        .expect("invite");
    net.run_for(MIN).expect("run");
    net.call("alice", |n, now| n.use_invitation(&once, None, None, now))
        .expect("use");
    assert!(run_until(&mut net, 5 * MIN, |n| requests(n, "bob").len() == 1));
    net.call("bob", |n, now| n.revoke_invitation(&once_id, now))
        .expect("revoke");
    assert!(
        requests(&mut net, "bob").is_empty(),
        "its invitation is gone"
    );
    assert!(matches!(
        net.call("bob", |n, now| n.accept_request(&once_id, &na, now)),
        Err(NodeError::Refused(_))
    ));
    assert!(net.n("bob").db().is_active_peer(&na).expect("db"));
    net.call("alice", |n, now| n.block(&nb, now))
        .expect("block");
    net.call("alice", |n, now| n.unblock(&nb, now))
        .expect("unblock");
    net.call("alice", |n, now| n.use_invitation(&link, None, None, now))
        .expect("use");
    assert!(run_until(&mut net, 5 * MIN, |n| requests(n, "bob").len() == 1));
    let links = net.n("bob").links().expect("links");
    assert_eq!((links[0].id, links[0].waiting), (link_id, 1));
    net.run_for(15 * DAY).expect("run");
    assert!(requests(&mut net, "bob").is_empty(), "too old");

    // A request written before the two became contacts another way asks
    // nothing: it is that person's old one.
    let mut net = strangers(&["alice", "bob"], 21);
    let na = net.npub("alice");
    search(&mut net, "alice", "bob");
    net.run_for(5 * MIN).expect("run");
    let planted: Vec<Cell> = cells(&net, "bob")
        .into_iter()
        .map(|c| c.3)
        .take(1)
        .collect();
    let (_, uri) = net
        .call("alice", |n, now| {
            n.create_invitation(
                &InviteOptions {
                    lifetime_s: 3_600,
                    auto_accept: true,
                    name: None,
                },
                now,
            )
        })
        .expect("invite");
    net.call("bob", |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use");
    assert!(meet(&mut net, 5 * MIN, "alice", "bob"));
    assert!(
        emptied(&mut net, 20 * MIN, "bob"),
        "the search ended with it"
    );
    let s = net.n("alice").searches().expect("s");
    assert_eq!(s[0].state, SearchState::Found);
    plant(&mut net, "bob", 0, &planted);
    reads(&mut net, "bob", BoxReading::Daily);
    net.run_for(MIN).expect("run");
    assert!(requests(&mut net, "bob").is_empty());
    assert!(stat(&mut net, "bob", "box_already_contact") > 0);
    assert!(net.n("bob").db().is_active_peer(&na).expect("db"));
    report(&format!(
        "BX14 a contact lost on one side, by a new device or removed there, asks again by npub, \
         by the link they met by, by an invitation ({runs} runs): one question, refused it does \
         not come up again, nothing changes before the yes, a crash in the middle asks once \
         more, then a new group and another safety number; a request from before the two met \
         asks nothing"
    ));
}

// --------------------------------------------------------------- BX15

/// Limits, refusals, and the other ways a search ends.
#[test]
fn bx15_limits_and_other_ways() {
    let mut net = strangers(&["alice", "bob"], 22);
    let nb = net.npub("bob");
    let na = net.npub("alice");
    let try_it = |net: &mut SimNet, npub: Npub, o: &SearchOptions| match net
        .call("alice", |n, now| n.search(&npub, o, now))
    {
        Ok(_) => "ok",
        Err(NodeError::Refused(r)) => r,
        Err(e) => panic!("{e}"),
    };
    let d = SearchOptions::default();
    assert_eq!(d.lifetime_s, 30 * 86_400);
    assert_eq!(try_it(&mut net, na, &d), "own_npub");
    assert_eq!(try_it(&mut net, [0xff; 32], &d), "npub_invalid");
    for s in [0, MAX_BOX_LIFETIME_S + 1] {
        let o = SearchOptions {
            lifetime_s: s,
            ..d.clone()
        };
        assert_eq!(try_it(&mut net, nb, &o), "search_lifetime");
    }
    // 488 bytes of name and note together, not 489
    let o = options(&"я".repeat(64), &("ж".repeat(180) + "z"));
    assert_eq!(try_it(&mut net, nb, &o), "text_too_long");
    let o = SearchOptions {
        lifetime_s: MAX_BOX_LIFETIME_S,
        ..options(&"я".repeat(64), &"ж".repeat(180))
    };
    assert_eq!(try_it(&mut net, nb, &o), "ok");
    net.call("alice", |n, now| n.block(&nb, now))
        .expect("block");
    assert_eq!(try_it(&mut net, nb, &d), "blocked");
    assert_eq!(
        net.n("alice").searches().expect("s")[0].state,
        SearchState::Withdrawn,
        "blocking ends the search"
    );
    // A block takes a waiting request out of the box's list for good.
    let mut net = strangers(&["alice", "bob"], 28);
    let na = net.npub("alice");
    let id = search(&mut net, "alice", "bob");
    net.run_for(MIN).expect("run");
    reads(&mut net, "bob", BoxReading::Daily);
    assert!(seen(&mut net, 5 * MIN, "bob", "alice"));
    net.call("bob", |n, now| n.block(&na, now)).expect("block");
    net.call("bob", |n, now| n.unblock(&na, now))
        .expect("unblock");
    assert!(requests(&mut net, "bob").is_empty());
    assert!(
        net.n("bob")
            .db()
            .box_request(&na, &id)
            .expect("db")
            .is_none()
    );

    // 32 searches, beside 8 invitations of the ordinary kind
    let person = |i: usize| {
        inim_wire::contact::npub_of(key_of(&format!("nostr/p{i}")).expose()).expect("npub")
    };
    let mut quick = strangers(&["alice"], 23);
    quick.netdb.down = true;
    for i in 0..MAX_SEARCHES {
        assert_eq!(try_it(&mut quick, person(i), &d), "ok", "{i}");
    }
    assert_eq!(try_it(&mut quick, person(99), &d), "searches_full");
    assert_eq!(
        try_it(&mut quick, person(5), &d),
        "ok",
        "a renewal needs no room"
    );
    for i in 0..9 {
        let r = quick.call("alice", |n, now| {
            n.create_invitation(&InviteOptions::default(), now)
        });
        assert_eq!(r.is_ok(), i < 8, "{i}");
    }
    let a3 = quick
        .session_of("alice", Role::Enrollment)
        .expect("open")
        .1
        .clients
        .len();
    assert_eq!(a3, MAX_SEARCHES + 8);

    // Met through a link: whoever of the two asked, the search ends.
    let mut net = strangers(&["alice", "bob"], 24);
    let id = search(&mut net, "alice", "bob");
    net.run_for(5 * MIN).expect("run");
    let (_, uri) = net
        .call("alice", |n, now| {
            n.create_link(&LinkOptions::default(), now)
        })
        .expect("link");
    net.call("bob", |n, now| n.use_invitation(&uri, None, None, now))
        .expect("use");
    // accepted without asking: she looks for him
    assert!(
        meet(&mut net, 5 * MIN, "alice", "bob"),
        "{}",
        say_why(&mut net, "link", "alice", "bob")
    );
    assert_eq!(state(&mut net, "alice", &id), SearchState::Found);
    assert!(emptied(&mut net, 20 * MIN, "bob"));
    // A contact is not looked for.
    let nb = net.npub("bob");
    let r = net.call("alice", |n, now| {
        n.search(&nb, &SearchOptions::default(), now)
    });
    assert!(matches!(r, Err(NodeError::Refused("already_contact"))));
    // An invitation of a search is withdrawn as the search is, and is not
    // among the ones to hand out.
    let mut net = strangers(&["alice", "bob"], 25);
    let nb = net.npub("bob");
    let id = search(&mut net, "alice", "bob");
    let row = net
        .n("alice")
        .db()
        .invite_out(&id)
        .expect("db")
        .expect("row");
    assert_eq!(row.sought, Some(nb));
    net.call("alice", |n, now| n.revoke_invitation(&id, now))
        .expect("revoke");
    assert_eq!(state(&mut net, "alice", &id), SearchState::Withdrawn);
    assert!(matches!(
        net.call("alice", |n, now| n.withdraw_search(&id, now)),
        Err(NodeError::Refused("no_open_search"))
    ));
    report(&format!(
        "BX15 limits: {MAX_SEARCHES} searches beside 8 invitations, 1 ... 365 days, 488 bytes of \
         text; blocking, a link and an invitation revoked end a search"
    ));
}

// --------------------------------------------------------------- BX16

/// What is still open between the two at `who`: nothing of it may be left.
fn open_ends(net: &mut SimNet, who: &str, peer: &str) -> Vec<String> {
    let p = net.npub(peer);
    let db = net.n(who).db();
    let mut out: Vec<String> = Vec::new();
    for r in db.invite_ins().expect("db") {
        if r.inviter == p && ["requested", "acknowledged", "accepted"].contains(&r.state.as_str()) {
            out.push(format!("{who}: my request {}", r.state));
        }
    }
    for c in db.claims().expect("db") {
        if c.claimant == p
            && ["pending", "accepted", "delivered", "welcomed"].contains(&c.state.as_str())
        {
            out.push(format!("{who}: its request {}", c.state));
        }
    }
    for x in db.box_requests().expect("db") {
        if x.npub == p && x.request.is_some() {
            out.push(format!("{who}: its request in my box"));
        }
    }
    for s in db.searches().expect("db") {
        if s.npub == p && (s.request.is_some() || s.to_wipe) {
            out.push(format!("{who}: search {}, to wipe {}", s.state, s.to_wipe));
        }
    }
    if !db.is_active_peer(&p).expect("db") {
        out.push(format!("{who}: {peer} is no contact"));
    }
    out
}

/// The conversation of the two, if it is the same for both.
fn conversation(net: &mut SimNet, a: &str, b: &str) -> Option<Vec<u8>> {
    let (na, nb) = (net.npub(a), net.npub(b));
    let one = net.n(a).conversation_with(&nb).expect("conversation");
    let other = net.n(b).conversation_with(&na).expect("conversation");
    one.filter(|g| other.as_ref() == Some(g))
}

/// Anything in any order; then both stay online and look for each other:
/// one working contact, nothing left open, the boxes empty.
#[test]
fn bx16_random() {
    // one seed alone with BOX_SEED set
    let one: Option<u64> = std::env::var("BOX_SEED").ok().and_then(|v| v.parse().ok());
    let mut what: BTreeMap<&str, u64> = BTreeMap::new();
    for seed in one.map_or(0..seeds(20), |s| s..s + 1) {
        let trace = std::env::var_os("BOX_TRACE").is_some();
        let mut net = strangers(&["alice", "bob"], 10_000 + seed);
        let mut rng = Rng::new(0xD10 + seed);
        net.faults.loss = [0.0, 0.05, 0.15][rng.below(3) as usize];
        net.faults.dup = 0.05;
        net.faults.jitter_ms = 2_000;
        net.publish_delay_ms = [0, 6_500, 15_000][rng.below(3) as usize];
        for who in ["alice", "bob"] {
            reads(&mut net, who, BoxReading::Daily);
        }
        for _ in 0..10 + rng.below(14) {
            let who = ["alice", "bob"][rng.below(2) as usize];
            let peer = if who == "alice" { "bob" } else { "alice" };
            let np = net.npub(peer);
            let op = rng.below(18);
            let name = match op {
                0..=2 => "search",
                3 => "withdraw",
                4 | 5 => "accept",
                6 => "reject",
                7 => "close",
                8 => "restart",
                9 => "link",
                10 => "look now",
                11 => "floodfills lost",
                12 => "cut off",
                13 => "give up",
                14 => "remove",
                15 => "move",
                _ => "screen",
            };
            *what.entry(name).or_default() += 1;
            if trace {
                println!(
                    "seed {seed} t+{} s {who}: {name}",
                    (net.now - net.start_ms) / 1000
                );
            }
            match name {
                "close" => away(&mut net, who),
                "restart" => {
                    away(&mut net, who);
                    back(&mut net, who);
                }
                "floodfills lost" => net.netdb.churn(0.1, &mut rng),
                "cut off" => net.partitions.push(inim_node::sim::Partition {
                    from_ms: net.now,
                    until_ms: net.now + rng.below(10 * MIN),
                    side: BTreeSet::from([0]),
                }),
                _ => {
                    back(&mut net, who);
                    let _ = net.call(who, |n, now| match name {
                        "search" => n.search(&np, &SearchOptions::default(), now).map(|_| ()),
                        "withdraw" => match n.searches()?.last() {
                            Some(s) => n.withdraw_search(&s.id.clone(), now),
                            None => Ok(()),
                        },
                        "accept" => match n.enrollment_requests()?.first() {
                            Some(r) => n.accept_request(&r.id.clone(), &np, now),
                            None => Ok(()),
                        },
                        "reject" => match n.enrollment_requests()?.first() {
                            Some(r) => n.reject_request(&r.id.clone(), &np, now),
                            None => Ok(()),
                        },
                        // every request of mine to it, or it as a contact
                        "give up" => {
                            n.block(&np, now)?;
                            n.unblock(&np, now)
                        }
                        "remove" => n.revoke_contact(&np, now),
                        // (if both move while they do not hear each other,
                        // neither finds the other: patch C2)
                        "move" if who == "alice" => n.migrate_lane(1, now).map(|_| ()),
                        "look now" => match n.searches()?.last() {
                            Some(s) => n.search_now(&s.id.clone(), now),
                            None => Ok(()),
                        },
                        _ => n.box_screen(true, now),
                    });
                    if name == "link" {
                        back(&mut net, peer);
                        let r = net.call(who, |n, now| n.create_link(&LinkOptions::default(), now));
                        if let Ok((_, uri)) = r {
                            let _ =
                                net.call(peer, |n, now| n.use_invitation(&uri, None, None, now));
                        }
                    }
                }
            }
            let pause = match rng.below(10) {
                0..=4 => rng.below(30 * SEC),
                5..=7 => rng.below(5 * MIN),
                8 => rng.below(3 * HOUR),
                _ => rng.below(30 * HOUR),
            };
            net.run_for(pause).expect("run");
        }
        // Now both are there, and each does what a person would.
        net.faults.loss = 0.0;
        net.partitions.clear();
        let t = net.now;
        let mut done = false;
        let mut asked = [0, 0];
        while net.now < t + 5 * HOUR {
            for (who, peer) in [("alice", "bob"), ("bob", "alice")] {
                back(&mut net, who);
                let np = net.npub(peer);
                let _ = net.call(who, |n, now| n.box_screen(true, now));
                if let Some(r) = requests(&mut net, who).first() {
                    let _ = net.call(who, |n, now| n.accept_request(&r.id, &np, now));
                }
                let (contact, looks) = {
                    let db = net.n(who).db();
                    (
                        db.is_active_peer(&np).expect("db"),
                        db.open_search(&np).expect("db").is_some(),
                    )
                };
                // one that was refused asks again after an hour
                let hour = (net.now - t) / HOUR;
                let refused = !contact && hour > asked[usize::from(who == "bob")];
                if refused {
                    asked[usize::from(who == "bob")] = hour;
                }
                if !contact && (!looks || refused) {
                    let _ = net.call(who, |n, now| n.search(&np, &SearchOptions::default(), now));
                }
            }
            net.run_for(5 * MIN).expect("run");
            if open_ends(&mut net, "alice", "bob").is_empty()
                && open_ends(&mut net, "bob", "alice").is_empty()
                && conversation(&mut net, "alice", "bob").is_some()
            {
                done = true;
                break;
            }
        }
        let mut left = open_ends(&mut net, "alice", "bob");
        left.extend(open_ends(&mut net, "bob", "alice"));
        assert!(done, "seed {seed}: {left:?}");
        // their conversation, the same for both, carries texts both ways;
        // those of before are only read (Phase 5 patch 2b)
        let g = conversation(&mut net, "alice", "bob").expect("one");
        say_now(&mut net, "alice", &g, "one");
        say_now(&mut net, "bob", &g, "two");
        assert!(
            run_until(&mut net, 10 * MIN, |n| {
                let has =
                    |n: &mut SimNet, w: &str, t: &str| texts(n, w, &g).iter().any(|x| x.1 == t);
                has(n, "bob", "one") && has(n, "alice", "two")
            }),
            "seed {seed}: messages"
        );
        // and still does when every key of the enrollment had its time
        net.run_for(2 * DAY).expect("run");
        say_now(&mut net, "alice", &g, "one more");
        say_now(&mut net, "bob", &g, "two more");
        assert!(
            run_until(&mut net, 10 * MIN, |n| {
                texts(n, "bob", &g).iter().any(|x| x.1 == "one more")
                    && texts(n, "alice", &g).iter().any(|x| x.1 == "two more")
            }),
            "seed {seed}: two days later"
        );
        for (who, peer) in [("alice", "bob"), ("bob", "alice")] {
            for old in groups_with(&mut net, who, peer) {
                assert_eq!(net.n(who).is_former(&old), old != g, "seed {seed}: {who}");
            }
        }
        assert_eq!(net.check_events(), Vec::<String>::new(), "seed {seed}");
        for who in ["alice", "bob"] {
            assert!(
                emptied(&mut net, 30 * MIN, who),
                "seed {seed}: the box of {who}"
            );
        }
        assert!(net.refusals.is_empty(), "seed {seed}: {:?}", net.refusals);
    }
    report(&format!(
        "BX16 random: every run ends with one contact; {what:?}"
    ));
}

/// BX17 (Phase 5 patch 2): somebody opens the app and looks for a person at
/// once; the router has no tunnels yet, so nobody can be asked. It is tried
/// again every half minute while somebody waits, not after five minutes (the
/// short record: ten); the same for the reading of my own box. Floodfills
/// that were asked and said nothing are asked as seldom as before. (Found by
/// the first expert: the request was seen after 425 s.)
#[test]
fn bx17_the_first_seconds() {
    let mut worst = (0, 0, 0);
    for seed in 0..6u64 {
        let mut net = strangers(&["alice", "bob"], 1_700 + seed);
        reads(&mut net, "bob", BoxReading::Daily);
        net.run_for(10 * MIN).expect("run");
        // the seeker is cut off for her first 20 s; Bob sits at the screen
        let alice = net.idx("alice");
        net.netdb.cut_off.insert(alice);
        let t = net.now;
        screen(&mut net, "bob", true);
        let id = search(&mut net, "alice", "bob");
        net.run_for(20 * SEC).expect("run");
        assert_eq!(state(&mut net, "alice", &id), SearchState::Placing);
        net.netdb.cut_off.clear();
        assert!(seen(&mut net, 10 * MIN, "bob", "alice"));
        let took = net.now - t;
        assert!(took <= 3 * MIN, "seed {seed}: {took} ms");
        worst.0 = worst.0.max(took);
        screen(&mut net, "bob", false);
        assert!(run_until(&mut net, 10 * MIN, |n| {
            state(n, "alice", &id) == SearchState::Kept
        }));

        // the owner is: the request lies there
        let mut net = strangers(&["alice", "bob"], 1_710 + seed);
        search(&mut net, "alice", "bob");
        net.run_for(20 * MIN).expect("run");
        let bob = net.idx("bob");
        net.netdb.cut_off.insert(bob);
        reads(&mut net, "bob", BoxReading::Daily);
        let t = net.now;
        screen(&mut net, "bob", true);
        net.run_for(20 * SEC).expect("run");
        net.netdb.cut_off.clear();
        assert!(seen(&mut net, 10 * MIN, "bob", "alice"));
        let took = net.now - t;
        assert!(took <= 75 * SEC, "seed {seed}: {took} ms");
        worst.1 = worst.1.max(took);

        // the seeker is, and only the short record is kept at all
        let mut net = strangers(&["alice", "bob"], 1_730 + seed);
        net.netdb.i2pd_max_term_s = Some(11 * 60);
        reads(&mut net, "bob", BoxReading::Daily);
        net.run_for(10 * MIN).expect("run");
        let alice = net.idx("alice");
        net.netdb.cut_off.insert(alice);
        let t = net.now;
        screen(&mut net, "bob", true);
        search(&mut net, "alice", "bob");
        net.run_for(20 * SEC).expect("run");
        net.netdb.cut_off.clear();
        assert!(seen(&mut net, 10 * MIN, "bob", "alice"));
        let took = net.now - t;
        assert!(took <= 4 * MIN, "seed {seed}: {took} ms");
        worst.2 = worst.2.max(took);
    }

    // Alice's looks for a place today, in half an hour at the screen and in
    // the hour after it
    let looks = |net: &SimNet, from: u64| {
        let today = day_of(net.now);
        net.netdb
            .log
            .iter()
            .filter(|r| {
                r.at >= from && !r.publish && r.day == today && r.kind == FloodfillKind::I2pd
            })
            .count()
    };
    let mut counts = Vec::new();
    for silent in [false, true] {
        let mut net = strangers(&["alice", "bob"], 1_720);
        net.run_for(10 * MIN).expect("run");
        net.netdb.down = !silent;
        net.netdb.silent = silent;
        let t = net.now;
        let id = search(&mut net, "alice", "bob");
        net.run_for(30 * MIN).expect("run");
        let live = looks(&net, t);
        let t = net.now;
        net.run_for(HOUR).expect("run");
        let later = looks(&net, t);
        assert_eq!(state(&mut net, "alice", &id), SearchState::Placing);
        assert!(later <= 13, "{silent}: {later}");
        if silent {
            assert!(live <= 7, "{live}");
        } else {
            assert!((30..=60).contains(&live), "{live}");
        }
        counts.push((live, later));
    }
    report(&format!(
        "BX17 cut off for the first 20 s: seen {} s after the search began ({} s by the short record alone), {} s after the owner's screen was opened; looks in half an hour and in the next hour with nobody to ask {:?}, with floodfills that say nothing {:?}",
        worst.0 / SEC,
        worst.2 / SEC,
        worst.1 / SEC,
        counts[0],
        counts[1]
    ));
}

/// OB21 (Phase 5 patch 2): however many searches are open, the router has no
/// more than eight actions to do at a time, all of them get their turn, and
/// the readings of my own box go first. (Before, everything went
/// out at once, and the router answers `busy` to what is too much.)
#[test]
fn ob21_eight_operations_at_a_time() {
    let names: Vec<String> = (0..13).map(|k| format!("p{k}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut net = strangers(&names, 52_210);
    // as slow as the router lets an operation be
    net.netdb.delay_ms = 20 * SEC;
    net.netdb.jitter_ms = 10 * SEC;
    reads(&mut net, names[0], BoxReading::Off);
    net.run_for(5 * MIN).expect("run");
    let ids: Vec<[u8; 16]> = names[1..]
        .iter()
        .map(|whom| search(&mut net, names[0], whom))
        .collect();
    // in the thick of it Alice shows her npub to somebody
    net.run_for(30 * SEC).expect("run");
    reads(&mut net, names[0], BoxReading::Daily);
    let t = net.now;
    let mine = slot_seeds(&net.npub(names[0]));
    screen(&mut net, names[0], true);
    let read = run_until(&mut net, 5 * MIN, |n| {
        n.netdb
            .log
            .iter()
            .any(|r| r.node == 0 && r.at >= t && r.seeds.contains(&mine[0]))
    });
    assert!(read, "her own box is read");
    let own = net.now - t;
    screen(&mut net, names[0], false);
    assert!(own <= 65 * SEC, "before the others: {own} ms");
    let kept = run_until(&mut net, 3 * HOUR, |n| {
        ids.iter()
            .all(|id| state(n, names[0], id) == SearchState::Kept)
    });
    assert!(kept, "every request lies in its box");
    let took = net.now - t;
    let (_, most) = net.netdb_load[&0];
    report(&format!(
        "OB21 12 searches at once, 20 to 30 s an operation: at most {most} under way, all placed within {} min, the own box read after {} s",
        took / MIN,
        own / SEC
    ));
    assert_eq!(most, 8);
}

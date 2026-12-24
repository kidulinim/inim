//! Phase 4 WP4 patch D10.2 on the fork stand (four loopback routers,
//! `e1-stand.sh`, started by `crates/ci/p4-stand.sh` on a fresh stand of its
//! own): discovery by npub (ADR-024) with real nodes, real transports and
//! real routers — rows SB1 … SB10 of docs/plans/p4-test-matrix.md, the stand
//! evidence of AC-P4-D10 and AC-T-32. The person looked for is on `srv`, who
//! looks for it on `cli`; every row has people of its own. Ignored by
//! default; needs the variables of `stand.rs`.
//!
//! **Another day** is the nodes' clock set on (`Profile::go_ahead`), never
//! back: i2pd's floodfills keep a record put for a day to come and give it
//! out under that day's key, and the transport takes the day from A8 and A9.
//! The routers and the LeaseSets of the Destinations stay in today.
//! rows: SB1 SB2 SB3 SB4 SB5 SB6 SB7 SB8 SB9 SB10

#[path = "../../inim-els/tests/common/mod.rs"]
mod els_common;
mod stand_support;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use inim_i2cp::LocalKeys;
use inim_i2cp::keys::x25519_public;
use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_node::db::{BoxReading, Direction};
use inim_node::keeper::{AHEAD_DAYS, Health, Keeper, KeeperEnv, KeeperOut};
use inim_node::{
    EnrollRequestView, LinkOptions, NodeEvent, Npub, RevocationState, SearchOptions, SearchStart,
    SearchState,
};
use inim_transport::Transport;
use inim_transport_api::{ActionKind, FloodfillKind, NetdbAction, NetdbCopy, NetdbEvent, Role};
use inim_wire::contact::{DestRef, StaticKey, npub_of};
use inim_wire::request_box::{
    BoxRecord, BoxRequest, CELL_LEN, Cell, CellKind, PLAIN_LEN, seal, slot_seeds,
};

use stand_support::*;

const ROWS: [&str; 10] = [
    "SB1", "SB2", "SB3", "SB4", "SB5", "SB6", "SB7", "SB8", "SB9", "SB10",
];
const STAND_CTL_LOG: &str = "box-stand-ctl.log";
const SEC: u64 = 1_000;
const HOUR: u64 = 3_600 * SEC;
const DAY: u64 = 24 * HOUR;
const I2PD: FloodfillKind = FloodfillKind::I2pd;
/// Who is looked for, and who looks, in the profiles of a row.
const A: usize = 0;
const B: usize = 1;
/// ADR-024, AC-T-32: two who sit at their screens.
const LIVE_S: u64 = 300;
/// A contact once both are online (BX3: the frame layer's longest pause is
/// ten minutes).
const MEET_S: u64 = 900;
/// A Destination's first E5 up.
const UP_S: u64 = 240;
/// A reading by itself, or the look after the searches, after a start: one
/// or two minutes, and once more ten minutes later where nobody answered.
const BY_ITSELF_S: u64 = 900;
/// A box empty again.
const EMPTY_S: u64 = 600;
/// No LeaseSet of a Destination that is gone is held any more (ten minutes,
/// and one for the clocks): so it is with somebody who has been away for
/// days, and the routers' clocks do not go ahead with the nodes'.
const LEASESET_GONE_S: u64 = 660;

type Row = Result<(bool, String), String>;

/// What every row needs of the stand.
struct Env {
    dir: String,
    extra: BTreeMap<String, String>,
    tmp: PathBuf,
    script: String,
}

impl Env {
    fn profile(&self, name: &'static str, router: &str) -> Profile {
        Profile::new(name, &self.tmp, config(&self.dir, router, &self.extra))
    }

    /// Anybody's hand on the floodfills: a transport without a node.
    fn stranger(&self) -> Transport {
        Transport::spawn(config(&self.dir, "srv", &BTreeMap::new()))
    }
}

// ------------------------------------------------------------------- test

#[tokio::test(flavor = "current_thread")]
#[ignore = "needs the fork stand: crates/ci/p4-stand.sh"]
async fn stand_box() {
    let wdir = PathBuf::from(env("INIM_STAND_WDIR"));
    let tmp = std::env::temp_dir().join(format!("inim-p4-box-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).expect("tmp");
    let e = Env {
        dir: env("INIM_STAND_SOCKDIR"),
        extra: stand_options(&wdir),
        tmp: tmp.clone(),
        script: env("INIM_STAND_SCRIPT"),
    };
    // a part of the rows only (local runs)
    let only = std::env::var("SB_ONLY").unwrap_or_default();
    let want = |id: &str| only.is_empty() || only.split(',').any(|x| x == id);
    let out: RefCell<BTreeMap<&str, (bool, String)>> = RefCell::default();
    let put = |id: &'static str, from: Instant, r: Row| {
        let (ok, d) = r.unwrap_or_else(|e| (false, format!("not completed: {e}")));
        let d = format!("{d} [{} s]", from.elapsed().as_secs());
        println!("WP4 {id} {} {d}", if ok { "pass" } else { "fail" });
        out.borrow_mut().insert(id, (ok, d));
    };
    macro_rules! row {
        ($id:literal, $f:expr) => {
            async {
                if want($id) {
                    let t = Instant::now();
                    let r = $f.await;
                    put($id, t, r);
                }
            }
        };
    }
    // Rows side by side where most of the time is waiting; a handful of
    // Destinations at a time (a router drops tunnel build messages of one
    // neighbour beyond six in half a second).
    tokio::join!(row!("SB1", sb1(&e)), async {
        row!("SB6", sb6(&e)).await;
        if want("SB2") || want("SB8") {
            let t = Instant::now();
            let (r2, r8) = sb2_sb8(&e).await;
            put("SB2", t, r2);
            put("SB8", t, r8);
        }
        row!("SB5", sb5(&e)).await;
    });
    tokio::join!(row!("SB3", sb3(&e)), row!("SB9", sb9(&e)));
    tokio::join!(row!("SB4", sb4(&e)), row!("SB7", sb7(&e)));
    // alone: it starts `cli` anew
    row!("SB10", sb10(&e)).await;

    let mut out = out.into_inner();
    let mut rows = Rows::new("WP4");
    for id in ROWS.iter().filter(|id| want(id)) {
        let (ok, d) = out.remove(id).unwrap_or((false, "not reached".to_owned()));
        rows.row(id, ok, d);
    }
    rows.write("p4-box.txt");
    let _ = std::fs::remove_dir_all(&tmp);
    let failed = rows.failed();
    assert!(failed.is_empty(), "failed rows: {failed:?}");
}

// ---------------------------------------------------------------- people

fn err<T: std::fmt::Debug>(what: &str) -> impl FnOnce(T) -> String + '_ {
    move |e| format!("{what}: {e:?}")
}

fn day_of(ms: u64) -> u32 {
    (ms / DAY) as u32
}

/// Starts a node and waits until its lane is up.
async fn start(ps: &mut [Profile], who: usize) -> Result<f64, String> {
    let (t, from) = (now_ms(), Instant::now());
    ps[who].start();
    let id = ps[who].n().lane1();
    let up = |ps: &mut [Profile]| ps[who].events_since(t).any(|e| e5(e, id, true));
    if run_until(ps, UP_S, || {}, up).await {
        Ok(from.elapsed().as_secs_f64())
    } else {
        Err(format!("{}: not up in {UP_S} s", ps[who].name))
    }
}

fn reads(p: &mut Profile, m: BoxReading) -> Result<(), String> {
    let now = p.now();
    p.n().set_box_reading(m, now).map_err(err("box reading"))?;
    p.flush();
    Ok(())
}

fn screen(p: &mut Profile) -> Result<(), String> {
    let now = p.now();
    p.n().box_screen(true, now).map_err(err("box screen"))?;
    p.flush();
    Ok(())
}

fn search(p: &mut Profile, npub: &Npub, note: &str) -> Result<[u8; 16], String> {
    let o = SearchOptions {
        name: Some(p.name.to_owned()),
        note: Some(note.to_owned()),
        ..SearchOptions::default()
    };
    let now = p.now();
    let r = p.n().search(npub, &o, now).map_err(err("search"))?;
    p.flush();
    match r {
        SearchStart::Placed(id) => Ok(id),
        SearchStart::Accepted => Err("they had asked already".into()),
    }
}

fn state(p: &mut Profile, id: &[u8; 16]) -> Option<SearchState> {
    let all = p.n().searches().ok()?;
    all.iter().find(|s| s.id == *id).map(|s| s.state)
}

async fn until_state(
    ps: &mut [Profile],
    who: usize,
    id: &[u8; 16],
    want: SearchState,
    secs: u64,
) -> Option<f64> {
    let from = Instant::now();
    run_until(ps, secs, || {}, |ps| state(&mut ps[who], id) == Some(want))
        .await
        .then(|| from.elapsed().as_secs_f64())
}

fn told(p: &Profile, of: &[u8; 16], want: SearchState) -> bool {
    p.nev.iter().any(
        |e| matches!(e, NodeEvent::SearchChanged { id, state, .. } if id == of && *state == want),
    )
}

fn requests(p: &mut Profile) -> Vec<EnrollRequestView> {
    p.n().enrollment_requests().unwrap_or_default()
}

/// The seconds until `who` has the request `id` waiting, and it alone.
async fn seen(ps: &mut [Profile], who: usize, id: &[u8; 16], secs: u64) -> Option<f64> {
    let from = Instant::now();
    run_until(
        ps,
        secs,
        || {},
        |ps| {
            let q = requests(&mut ps[who]);
            q.len() == 1 && q[0].id == *id
        },
    )
    .await
    .then(|| from.elapsed().as_secs_f64())
}

fn accept(p: &mut Profile, id: &[u8; 16], npub: &Npub) -> Result<(), String> {
    let now = p.now();
    p.n().accept_request(id, npub, now).map_err(err("accept"))?;
    p.flush();
    Ok(())
}

/// The 1:1 groups of `p` with `other`.
fn groups(p: &mut Profile, other: &Npub) -> Vec<Vec<u8>> {
    let me = p.npub();
    let want: BTreeSet<Vec<u8>> = [me.to_vec(), other.to_vec()].into();
    let n = p.n();
    let mut out = vec![];
    for g in n.host().storage.list_groups().unwrap_or_default() {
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

/// What is left of an enrollment with `peer` that is not finished.
fn loose_ends(p: &mut Profile, peer: &Npub) -> Vec<String> {
    let name = p.name;
    let db = p.n().db();
    let mut out: Vec<String> = db
        .invite_ins()
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.inviter == *peer && r.state != "established")
        .map(|r| format!("{name}: my request {}", r.state))
        .collect();
    out.extend(
        db.claims()
            .unwrap_or_default()
            .into_iter()
            .filter(|c| c.claimant == *peer && !["established", "failed"].contains(&&c.state[..]))
            .map(|c| format!("{name}: its request {}", c.state)),
    );
    if !db.is_active_peer(peer).unwrap_or(false) {
        out.push(format!("{name}: no contact"));
    }
    out
}

fn sas(p: &mut Profile, of: &Npub) -> Option<String> {
    p.n().enrollment_sas(of).ok().flatten()
}

/// One contact each way with one 1:1 group beside those in `old`, the same
/// at both, the same safety number, nothing left open: that group and the
/// seconds it took, or what is missing.
async fn meet(
    ps: &mut [Profile],
    x: usize,
    y: usize,
    old: &[Vec<u8>],
    secs: u64,
) -> Result<(Vec<u8>, f64), String> {
    let (nx, ny) = (ps[x].npub(), ps[y].npub());
    let from = Instant::now();
    let new = |p: &mut Profile, other: &Npub| -> Vec<Vec<u8>> {
        let mut g = groups(p, other);
        g.retain(|g| !old.contains(g));
        g
    };
    let ok = run_until(
        ps,
        secs,
        || {},
        |ps| {
            let g = new(&mut ps[x], &ny);
            g.len() == 1
                && g == new(&mut ps[y], &nx)
                && loose_ends(&mut ps[x], &ny).is_empty()
                && loose_ends(&mut ps[y], &nx).is_empty()
                && sas(&mut ps[x], &ny).is_some()
                && sas(&mut ps[x], &ny) == sas(&mut ps[y], &nx)
        },
    )
    .await;
    if ok {
        let g = new(&mut ps[x], &ny).remove(0);
        return Ok((g, from.elapsed().as_secs_f64()));
    }
    let mut left = loose_ends(&mut ps[x], &ny);
    left.extend(loose_ends(&mut ps[y], &nx));
    Err(format!(
        "no contact in {secs} s: {left:?}, new groups {} and {}",
        new(&mut ps[x], &ny).len(),
        new(&mut ps[y], &nx).len()
    ))
}

/// A text each way in the group `g`: the seconds until both arrived, once.
async fn talk_in(
    ps: &mut [Profile],
    x: usize,
    y: usize,
    g: &[u8],
    tag: &str,
) -> Result<f64, String> {
    let from = Instant::now();
    for who in [x, y] {
        let now = ps[who].now();
        let t = format!("{tag}: {}", ps[who].name);
        ps[who]
            .n()
            .send_text(g, &t, now / 1000, now)
            .map_err(err("send"))?;
        ps[who].flush();
    }
    let got = |p: &mut Profile, from: &str| {
        let want = format!("{tag}: {from}");
        p.n()
            .db()
            .messages(g)
            .unwrap_or_default()
            .iter()
            .filter(|r| r.direction == Direction::In && r.kind == 9)
            .filter(|r| MarmotAppEvent::decode(&r.payload).is_ok_and(|a| a.content == want))
            .count()
    };
    let (nx, ny) = (ps[x].name, ps[y].name);
    let ok = run_until(
        ps,
        300,
        || {},
        |ps| got(&mut ps[y], nx) >= 1 && got(&mut ps[x], ny) >= 1,
    )
    .await;
    if ok && got(&mut ps[y], nx) == 1 && got(&mut ps[x], ny) == 1 {
        Ok(from.elapsed().as_secs_f64())
    } else {
        Err(format!("texts of {tag} not there once each in 300 s"))
    }
}

/// How often a node read its own box (each reading of i2pd's floodfills that
/// one of them answered; where none did the node asks again by itself), by its
/// own days; `None` if it ever asked for another day than its own or for its
/// box and somebody else's at once.
fn own_readings(p: &mut Profile, from: usize) -> Option<BTreeMap<u32, usize>> {
    let own = slot_seeds(&p.npub());
    let mut out = BTreeMap::new();
    for a in p.asked[from..].iter().filter(|a| !a.publish) {
        let mine = a.seeds.iter().filter(|s| own.contains(s)).count();
        if mine == 0 {
            continue;
        }
        if mine != a.seeds.len() || a.day != day_of(a.at) {
            return None;
        }
        if a.kind == I2PD && a.answered {
            *out.entry(a.day).or_default() += 1;
        }
    }
    Some(out)
}

// -------------------------------------------------------------- the box

/// Hands actions to a transport that has no node and waits for the answers;
/// the profiles go on meanwhile.
async fn ask(ps: &mut [Profile], t: &mut Transport, actions: Vec<NetdbAction>) -> Vec<NetdbEvent> {
    let want: usize = actions
        .iter()
        .map(|a| match a {
            NetdbAction::Publish { .. } => 1,
            NetdbAction::Fetch { seeds, .. } => seeds.len(),
        })
        .sum();
    t.apply_netdb(actions);
    let got = RefCell::new(Vec::new());
    run_until(
        ps,
        95,
        || {
            while let Some(e) = t.try_netdb_event() {
                got.borrow_mut().push(e);
            }
        },
        |_| got.borrow().len() >= want,
    )
    .await;
    got.into_inner()
}

/// The newest record of every slot of `npub`'s box on `days`, as a stranger
/// reads them; an error if a slot had no answer in four attempts.
async fn records(
    ps: &mut [Profile],
    t: &mut Transport,
    npub: &Npub,
    days: impl Iterator<Item = u32>,
) -> Result<BTreeMap<(u32, u8), NetdbCopy>, String> {
    let seeds = slot_seeds(npub);
    let mut left: Vec<u32> = days.collect();
    let mut out = BTreeMap::new();
    for _ in 0..4 {
        let acts = left
            .iter()
            .map(|day| NetdbAction::Fetch {
                token: u64::from(*day),
                seeds: seeds.to_vec(),
                day: *day,
                kind: I2PD,
                floodfills: 4,
            })
            .collect();
        let mut silent = BTreeSet::new();
        for e in ask(ps, t, acts).await {
            let NetdbEvent::Fetched {
                slot,
                day,
                copies,
                answered_none,
                ..
            } = e
            else {
                continue;
            };
            if copies.is_empty() && answered_none == 0 {
                silent.insert(day);
            }
            if let Some(c) = copies.into_iter().max_by_key(|c| c.published) {
                out.insert((day, slot), c);
            }
        }
        if silent.is_empty() {
            return Ok(out);
        }
        left = silent.into_iter().collect();
        run_until(ps, 3, || {}, |_| false).await;
    }
    Err(format!("days {left:?} of the box not read"))
}

/// Every occupied cell of those records.
async fn cells(
    ps: &mut [Profile],
    t: &mut Transport,
    npub: &Npub,
    days: impl Iterator<Item = u32>,
) -> Result<Vec<(u32, u8, Cell)>, String> {
    let mut out = vec![];
    for ((day, slot), c) in records(ps, t, npub, days).await? {
        let r = BoxRecord::decode(&c.payload).map_err(err("record"))?;
        out.extend(r.occupied().map(|c| (day, slot, c.clone())));
    }
    Ok(out)
}

/// The days a request of today is put for, by the clock of `p`.
fn days(p: &Profile) -> std::ops::RangeInclusive<u32> {
    let today = day_of(p.now());
    today..=today + AHEAD_DAYS
}

/// The seconds until no cell but `keep` lies in `npub`'s box.
async fn emptied(
    ps: &mut [Profile],
    t: &mut Transport,
    npub: &Npub,
    days: std::ops::RangeInclusive<u32>,
    keep: Option<&Cell>,
) -> Result<f64, String> {
    let from = Instant::now();
    loop {
        let mut left = cells(ps, t, npub, days.clone()).await?;
        left.retain(|(_, _, c)| Some(c) != keep);
        if left.is_empty() {
            return Ok(from.elapsed().as_secs_f64());
        }
        if from.elapsed() > Duration::from_secs(EMPTY_S) {
            let v: Vec<(u32, u8)> = left.iter().map(|x| (x.0, x.1)).collect();
            return Err(format!("cells left after {EMPTY_S} s: {v:?}"));
        }
        run_until(ps, 10, || {}, |_| false).await;
    }
}

/// Somebody's request for the box of `owner`, signed by `secret`.
fn forged(
    secret: &[u8; 32],
    owner: &Npub,
    now: u64,
    term_s: u64,
    note: &str,
) -> Result<BoxRequest, String> {
    let id: [u8; 16] = random32()[..16].try_into().map_err(err("id"))?;
    let mut r = BoxRequest {
        npub: npub_of(secret).map_err(err("npub"))?,
        id,
        dest: DestRef {
            signing: ed25519_public(&random32()),
            crypto: x25519_public(&random32()),
            padding: random32(),
        },
        statics: vec![StaticKey {
            enc_type: 4,
            key: x25519_public(&random32()),
        }],
        key: random32(),
        created_at: now / 1000,
        expires_at: now / 1000 + term_s,
        name: Some("somebody".to_owned()),
        note: Some(note.to_owned()),
        ext: Default::default(),
        sig: [0; 64],
    };
    r.sign(secret, owner, &random32()).map_err(err("sign"))?;
    Ok(r)
}

/// The Ed25519 public key of a seed.
fn ed25519_public(seed: &[u8; 32]) -> [u8; 32] {
    LocalKeys::from_parts(seed, &[1; 32], &[2; 32])
        .destination()
        .signing_key()
}

fn sealed(r: &BoxRequest, to: &Npub) -> Result<Cell, String> {
    let p = r.pack().map_err(err("pack"))?;
    let c = seal(&p, to, &random32(), &random32()).map_err(err("seal"))?;
    Cell::request(&c).map_err(err("cell"))
}

fn record(cells: &[Cell]) -> Vec<u8> {
    let mut r = BoxRecord::default();
    for (to, c) in r.cells.iter_mut().zip(cells) {
        *to = c.clone();
    }
    r.encode()
}

/// Puts records into slots of today's box of `npub` whatever lies there, as
/// anybody can who knows the npub.
async fn plant(
    ps: &mut [Profile],
    t: &mut Transport,
    npub: &Npub,
    what: Vec<(u8, Vec<u8>)>,
) -> Result<(), String> {
    let today = day_of(now_ms());
    let there = records(ps, t, npub, today..=today).await?;
    let seeds = slot_seeds(npub);
    let n = what.len();
    let acts = what
        .into_iter()
        .map(|(slot, payload)| NetdbAction::Publish {
            token: u64::from(slot),
            seed: seeds[usize::from(slot)],
            published: there
                .get(&(today, slot))
                .map_or(0, |c| c.published)
                .max(today * 86_400 + 23 * 3_600)
                + 1,
            expires: u16::MAX,
            payload,
            kind: I2PD,
            floodfills: 4,
        })
        .collect();
    let sent = ask(ps, t, acts)
        .await
        .iter()
        .filter(|e| matches!(e, NetdbEvent::Published { sent: 2, .. }))
        .count();
    if sent == n {
        Ok(())
    } else {
        Err(format!("{sent} of {n} records reached both floodfills"))
    }
}

// -------------------------------------------------------------------- SB1

/// Never online at the same time before the answer: the owner's own daily
/// reading on the sixth day finds the request, the seeker being away.
async fn sb1(e: &Env) -> Row {
    let mut t = e.stranger();
    let mut ps = vec![e.profile("sb1-alice", "srv"), e.profile("sb1-bob", "cli")];
    // Alice switches her box on and goes
    start(&mut ps, A).await?;
    let na = ps[A].npub();
    reads(&mut ps[A], BoxReading::Daily)?;
    run_until(&mut ps, 95, || {}, |ps| ps[A].open_asks.is_empty()).await;
    ps[A].stop();
    // Bob asks and goes
    start(&mut ps, B).await?;
    let nb = ps[B].npub();
    let id = search(&mut ps[B], &na, "never at the same time")?;
    let kept = until_state(&mut ps, B, &id, SearchState::Kept, 300)
        .await
        .ok_or("not kept in 300 s")?;
    ps[B].stop();
    let gone = Instant::now();
    // the sixth day
    ps[A].go_ahead(5 * DAY);
    let (n, acts) = (ps[A].asked.len(), ps[A].acts.len());
    start(&mut ps, A).await?;
    let from = Instant::now();
    let found = seen(&mut ps, A, &id, BY_ITSELF_S).await;
    let once =
        own_readings(&mut ps[A], n).is_some_and(|r| r.len() == 1 && r.values().all(|n| *n == 1));
    let quiet = !ps[A]
        .acts_from(acts)
        .iter()
        .any(|a| matches!(a.kind, ActionKind::A5 | ActionKind::A7));
    if found.is_none() {
        return Err("not found on the sixth day".into());
    }
    let by_npub = requests(&mut ps[A])[0].by_npub && requests(&mut ps[A])[0].npub == nb;
    let left = LEASESET_GONE_S.saturating_sub(gone.elapsed().as_secs());
    run_until(&mut ps, left, || {}, |_| false).await;
    accept(&mut ps[A], &id, &nb)?;
    run_until(&mut ps, 60, || {}, |_| false).await;
    let alone = groups(&mut ps[A], &nb).is_empty();
    // Bob is back on that day
    ps[B].go_ahead(5 * DAY);
    start(&mut ps, B).await?;
    let (g, met) = meet(&mut ps, A, B, &[], MEET_S).await?;
    let talked = talk_in(&mut ps, A, B, &g, "sb1").await?;
    let over = until_state(&mut ps, B, &id, SearchState::Found, 60)
        .await
        .is_some();
    let d = days(&ps[A]);
    let empty = emptied(&mut ps, &mut t, &na, d, None).await?;
    Ok((
        once && quiet && by_npub && alone && over,
        format!(
            "kept after {kept:.0} s, Bob gone; on the sixth day Alice's one reading by itself={once} found it {:.0} s after her start, nothing sent to him before her yes={quiet}, no contact while he was away={alone}; contact {met:.0} s after he was back, a text each way {talked:.1} s, his search found={over}, the box empty after {empty:.0} s",
            found.unwrap_or_default().min(from.elapsed().as_secs_f64())
        ),
    ))
}

// --------------------------------------------------------------- SB2, SB8

/// Two who look for each other at once; then one of them removes the other
/// and asks to be added again.
async fn sb2_sb8(e: &Env) -> (Row, Row) {
    let mut t = e.stranger();
    let mut ps = vec![e.profile("sb2-alice", "srv"), e.profile("sb2-bob", "cli")];
    let r2 = sb2(&mut ps, &mut t).await;
    if !matches!(r2, Ok((true, _))) {
        return (r2, Err("SB2 did not make them contacts".into()));
    }
    let r8 = sb8(&mut ps, &mut t).await;
    (r2, r8)
}

async fn sb2(ps: &mut [Profile], t: &mut Transport) -> Row {
    for who in [A, B] {
        start(ps, who).await?;
    }
    let np = [ps[A].npub(), ps[B].npub()];
    for p in ps.iter_mut() {
        reads(p, BoxReading::Daily)?;
        screen(p)?;
    }
    let ids = [
        search(&mut ps[A], &np[B], "you too?")?,
        search(&mut ps[B], &np[A], "it is me")?,
    ];
    let (g, met) = meet(ps, A, B, &[], 600).await?;
    let (sa, sb) = (sas(&mut ps[A], &np[B]), sas(&mut ps[B], &np[A]));
    let talked = talk_in(ps, A, B, &g, "sb2").await?;
    let mut over = true;
    for (who, id) in ids.iter().enumerate() {
        over &= until_state(ps, who, id, SearchState::Found, 60)
            .await
            .is_some();
    }
    let mut empty = vec![];
    for n in &np {
        let d = days(&ps[A]);
        empty.push(emptied(ps, t, n, d, None).await?.round());
    }
    let asked = requests(&mut ps[A]).len() + requests(&mut ps[B]).len();
    let one = groups(&mut ps[A], &np[B]).len() == 1 && groups(&mut ps[B], &np[A]).len() == 1;
    Ok((
        over && sa.is_some() && sa == sb && asked == 0 && one,
        format!(
            "one contact and one conversation={one} after {met:.0} s, the same safety number={}, a text each way {talked:.1} s, both searches found={over}, requests waiting {asked}, both boxes empty after {empty:?} s",
            sa.is_some() && sa == sb
        ),
    ))
}

async fn sb8(ps: &mut [Profile], t: &mut Transport) -> Row {
    let (na, nb) = (ps[A].npub(), ps[B].npub());
    let old = groups(&mut ps[A], &nb);
    let before = sas(&mut ps[A], &nb).ok_or("no safety number")?;
    // the key of the other's lane on each allowlist
    let (la, lb) = (ps[A].n().lane1(), ps[B].n().lane1());
    let key_of = |p: &mut Profile, l| -> Result<[u8; 32], String> {
        p.ls_pub
            .get(&l)
            .copied()
            .ok_or_else(|| "no lane key".into())
    };
    let (ka, kb) = (key_of(&mut ps[A], la)?, key_of(&mut ps[B], lb)?);
    let list = |p: &Profile, from: usize, lane, k: [u8; 32]| -> Vec<bool> {
        let mut v: Vec<bool> = p
            .acts_from(from)
            .iter()
            .filter(|a| a.kind == ActionKind::A4 && a.id == lane)
            .map(|a| a.keys.contains(&k))
            .collect();
        v.dedup();
        v
    };
    let (ma, mb) = (ps[A].acts.len(), ps[B].acts.len());
    // Bob removes Alice
    let now = ps[B].now();
    ps[B].n().revoke_contact(&na, now).map_err(err("revoke"))?;
    ps[B].flush();
    let off = run_until(
        ps,
        180,
        || {},
        |ps| {
            ps[B]
                .n()
                .revocation_status(&na)
                .ok()
                .flatten()
                .is_some_and(|r| r.state == RevocationState::RouterConfirmed)
        },
    )
    .await;
    // and asks to be added again
    let id = search(&mut ps[B], &na, "it was a mistake")?;
    screen(&mut ps[A])?;
    let found = seen(ps, A, &id, LIVE_S).await.ok_or("not asked in 300 s")?;
    let again = requests(&mut ps[A])[0].again;
    run_until(ps, 20, || {}, |_| false).await;
    let as_before = ps[A].n().db().is_active_peer(&nb).unwrap_or(false)
        && ps[A].n().revocation_status(&nb).ok().flatten().is_none()
        && groups(&mut ps[A], &nb) == old
        && sas(&mut ps[A], &nb).as_deref() == Some(&before)
        && list(&ps[A], ma, la, kb).iter().all(|on| *on);
    accept(&mut ps[A], &id, &nb)?;
    let (g, met) = meet(ps, A, B, &old, 600).await?;
    let after = sas(&mut ps[A], &nb);
    let talked = talk_in(ps, A, B, &g, "sb8").await?;
    // both keys went and came back
    let (on_a, on_b) = (list(&ps[A], ma, la, kb), list(&ps[B], mb, lb, ka));
    let back = |v: &[bool]| v.ends_with(&[false, true]);
    let d = days(&ps[A]);
    let empty = emptied(ps, t, &na, d, None).await?;
    Ok((
        off && again && as_before && after.as_ref() != Some(&before) && back(&on_a) && back(&on_b),
        format!(
            "Bob's router let go of Alice={off}; his request there after {found:.0} s, marked again={again}, nothing changed at Alice before her yes={as_before}; a new conversation after {met:.0} s, a text each way {talked:.1} s, another safety number={}; the other's lane key on the allowlist: Alice's {on_a:?}, Bob's {on_b:?}; the box empty after {empty:.0} s",
            after.as_ref() != Some(&before)
        ),
    ))
}

// -------------------------------------------------------------------- SB3

/// Requests that are none, and the invitation of a real one in other hands.
async fn sb3(e: &Env) -> Row {
    let mut t = e.stranger();
    const M: usize = 2;
    let mut ps = vec![
        e.profile("sb3-alice", "srv"),
        e.profile("sb3-bob", "cli"),
        e.profile("sb3-mallory", "cli"),
    ];
    for who in [A, B, M] {
        start(&mut ps, who).await?;
    }
    let (na, nb, nm) = (ps[A].npub(), ps[B].npub(), ps[M].npub());
    let secret = |p: &Profile| *p.opts.nostr_secret.expose();
    let (sb, sm) = (secret(&ps[B]), secret(&ps[M]));
    let now = now_ms();
    // Mallory names Bob, but can sign only for itself
    let mut foreign = forged(&sm, &na, now, 86_400, "foreign")?;
    foreign.npub = nb;
    // Bob's request to Mallory, sealed to Alice
    let readdressed = forged(&sb, &nm, now, 86_400, "readdressed")?;
    // Bob's to Alice with other words
    let mut changed = forged(&sb, &na, now, 86_400, "changed")?;
    changed.note = Some("send me money".into());
    // a real request, copied out of the box of the person it is for
    let nd = npub_of(&random32()).map_err(err("npub"))?;
    let other = search(&mut ps[B], &nd, "to somebody else")?;
    let today = day_of(now_ms());
    let from = Instant::now();
    let copied = loop {
        if let Some(c) = cells(&mut ps, &mut t, &nd, today..=today).await?.pop() {
            break c.2;
        }
        if from.elapsed() > Duration::from_secs(120) {
            return Err("Bob's request to somebody else not in the box in 120 s".into());
        }
        run_until(&mut ps, 5, || {}, |_| false).await;
    };
    let mut noise = vec![0x55; CELL_LEN];
    noise[0] = 1;
    let noise = Cell::from_bytes(&noise).map_err(err("noise"))?;
    let one = [
        sealed(&foreign, &na)?,
        sealed(&readdressed, &na)?,
        sealed(&changed, &na)?,
    ];
    plant(
        &mut ps,
        &mut t,
        &na,
        vec![(0, record(&one)), (1, record(&[copied, noise]))],
    )
    .await?;
    reads(&mut ps[A], BoxReading::Daily)?;
    screen(&mut ps[A])?;
    let read = run_until(
        &mut ps,
        300,
        || {},
        |ps| ps[A].n().stat("box_signature") >= 4 && ps[A].n().stat("box_request_shape") >= 1,
    )
    .await;
    let none = requests(&mut ps[A]).is_empty();
    let stats = (
        ps[A].n().stat("box_signature"),
        ps[A].n().stat("box_request_shape"),
    );
    // the real one
    let now = ps[B].now();
    ps[B]
        .n()
        .withdraw_search(&other, now)
        .map_err(err("withdraw"))?;
    let id = search(&mut ps[B], &na, "the real one")?;
    screen(&mut ps[A])?;
    let found = seen(&mut ps, A, &id, LIVE_S)
        .await
        .ok_or("the real request not alone in Alice's list in 300 s")?;
    // Mallory got hold of the whole request and is first to use it: an
    // invitation in the form its inviter alone can give it
    let row = ps[B].n().db().search(&id).map_err(err("search"))?;
    let bytes = row.and_then(|r| r.request).ok_or("no request")?;
    let r = BoxRequest::decode(&bytes).map_err(err("request"))?;
    let mut inv = r.invitation();
    inv.expires_at = Some(now_ms() / 1000 + 86_400);
    inv.sign(&sb, &random32()).map_err(err("sign"))?;
    let uri = inv.to_uri().map_err(err("uri"))?;
    let now = ps[M].now();
    ps[M]
        .n()
        .use_invitation(&uri, None, None, now)
        .map_err(err("use"))?;
    ps[M].flush();
    let dropped = run_until(
        &mut ps,
        300,
        || {},
        |ps| ps[B].n().stat("enroll_not_for_requester") > 0,
    )
    .await;
    let stays_out = ps[B].n().db().claims().is_ok_and(|c| c.is_empty())
        && !ps[B].n().db().is_active_peer(&nm).unwrap_or(true);
    // Alice still can
    accept(&mut ps[A], &id, &nb)?;
    let (g, met) = meet(&mut ps, A, B, &[], 600).await?;
    let talked = talk_in(&mut ps, A, B, &g, "sb3").await?;
    let still_out =
        !ps[B].n().db().is_active_peer(&nm).unwrap_or(true) && groups(&mut ps[B], &nm).is_empty();
    Ok((
        read && none && dropped && stays_out && still_out,
        format!(
            "a foreign signature, a request to somebody else sealed to Alice, changed words, a real request copied out of another box, noise: read={read} (signature, shape: {stats:?}), none in her list={none}; Bob's alone after {found:.0} s; Mallory with Bob's invitation dropped by Bob={dropped}, no contact={}; Alice's yes: contact after {met:.0} s, a text each way {talked:.1} s",
            stays_out && still_out
        ),
    ))
}

// -------------------------------------------------------------------- SB4

/// An attacker who holds every slot: records under each day's key with a
/// `published` nobody can outdo on that day.
async fn sb4(e: &Env) -> Row {
    let mut t = e.stranger();
    const C: usize = 2;
    const D: usize = 3;
    let mut ps = vec![
        e.profile("sb4-alice", "srv"),
        e.profile("sb4-bob", "cli"),
        e.profile("sb4-carol", "cli"),
        e.profile("sb4-dave", "cli"),
    ];
    for who in [A, B, C, D] {
        start(&mut ps, who).await?;
    }
    let (na, nd) = (ps[A].npub(), ps[D].npub());
    let today = day_of(now_ms());
    let seeds = slot_seeds(&na);
    let from = Instant::now();
    let lock = |day: u32, slot: usize| {
        els_common::record_of_day(
            &seeds[slot],
            day,
            (day + 1) * 86_400 + 3_600,
            0,
            &BoxRecord::default().encode(),
        )
    };
    for day in today..=today + AHEAD_DAYS {
        let mut c = ctl(&e.dir, "srv").await?;
        for slot in 0..8 {
            let r = c
                .netdb_put(&lock(day, slot), "i2pd", 4)
                .await
                .map_err(err("put"))?;
            if r.0 != 2 {
                return Err(format!("the attacker's record not sent: {r:?}"));
            }
        }
    }
    let locked = records(&mut ps, &mut t, &na, today..=today + AHEAD_DAYS)
        .await?
        .iter()
        .filter(|((day, _), c)| c.published / 86_400 > *day)
        .count();
    let took = from.elapsed().as_secs_f64();
    // Bob is told
    reads(&mut ps[A], BoxReading::Daily)?;
    screen(&mut ps[A])?;
    let id = search(&mut ps[B], &na, "are you there?")?;
    let blocked = until_state(&mut ps, B, &id, SearchState::Blocked, 600)
        .await
        .ok_or("not told that the box is blocked in 600 s")?;
    let event = told(&ps[B], &id, SearchState::Blocked);
    // an invitation and a link work meanwhile
    let by_invitation = enroll(&mut ps, A, C, 420)
        .await
        .ok_or("no contact by an invitation meanwhile")?;
    let by_link = link(&mut ps, A, D, &nd).await?;
    let nothing = requests(&mut ps[A]).is_empty();
    // the attack is over: the first day it did not reach
    for who in [A, B, C, D] {
        ps[who].stop();
    }
    ps.truncate(2);
    for p in ps.iter_mut() {
        p.go_ahead((u64::from(AHEAD_DAYS) + 1) * DAY);
    }
    start(&mut ps, B).await?;
    let kept = until_state(&mut ps, B, &id, SearchState::Kept, BY_ITSELF_S)
        .await
        .ok_or("not put again by itself in 600 s")?;
    start(&mut ps, A).await?;
    let found = seen(&mut ps, A, &id, BY_ITSELF_S)
        .await
        .ok_or("not found after the attack")?;
    Ok((
        locked == 64 && event && nothing,
        format!(
            "{locked} of 64 slots held ({took:.0} s); Bob told after {blocked:.0} s, event={event}, nothing in Alice's list={nothing}; meanwhile contacts by an invitation {by_invitation:.0} s and by a link {by_link:.0} s; the day after, by itself: kept after {kept:.0} s, found by Alice's reading after {found:.0} s"
        ),
    ))
}

/// `who` asks at a new public link of `owner` and is accepted: the seconds.
async fn link(ps: &mut [Profile], owner: usize, who: usize, npub: &Npub) -> Result<f64, String> {
    let from = Instant::now();
    let t = now_ms();
    let o = LinkOptions {
        lifetime_s: None,
        name: None,
    };
    let now = ps[owner].now();
    let (id, uri) = ps[owner].n().create_link(&o, now).map_err(err("link"))?;
    ps[owner].flush();
    let dest = ps[owner]
        .ids_with_role(|r| matches!(r, Role::Link { link_id } if *link_id == id))
        .first()
        .copied()
        .ok_or("no link Destination")?;
    let v = *ps[owner].a3.get(&dest).ok_or("no A3 for the link")?;
    run_until(ps, 180, || {}, |ps| {
        ps[owner].events_since(t).any(|e| {
            matches!(e, inim_transport_api::Event::LeaseSetVerified { id, version } if *id == dest && *version >= v)
        })
    })
    .await;
    let now = ps[who].now();
    ps[who]
        .n()
        .use_invitation(&uri, None, None, now)
        .map_err(err("use link"))?;
    ps[who].flush();
    seen(ps, owner, &id, 300)
        .await
        .ok_or("no request at the link")?;
    accept(&mut ps[owner], &id, npub)?;
    meet(ps, owner, who, &[], 420).await?;
    Ok(from.elapsed().as_secs_f64())
}

// -------------------------------------------------------------------- SB5

/// Somebody who looks for Alice, without a node: the keeper of its request
/// over this test's transport.
struct Seeker {
    keeper: Keeper,
    plain: zeroize::Zeroizing<[u8; PLAIN_LEN]>,
    owner: Npub,
    health: Vec<Health>,
}

struct SeekerEnv<'a> {
    token: &'a mut u64,
    plain: &'a [u8; PLAIN_LEN],
    owner: &'a Npub,
    out: Vec<KeeperOut>,
}

impl KeeperEnv for SeekerEnv<'_> {
    fn token(&mut self) -> u64 {
        *self.token += 1;
        *self.token
    }

    fn below(&mut self, n: u32) -> u32 {
        let b = random32();
        u32::from_be_bytes([b[0], b[1], b[2], b[3]]) % n.max(1)
    }

    fn cell(&mut self, _day: u32, _copy: u8) -> Option<Cell> {
        let c = seal(self.plain, self.owner, &random32(), &random32()).ok()?;
        Cell::request(&c).ok()
    }

    fn out(&mut self, o: KeeperOut) {
        self.out.push(o);
    }
}

impl Seeker {
    /// Runs `f`; the actions it leads to.
    fn with(
        &mut self,
        token: &mut u64,
        f: impl FnOnce(&mut Keeper, &mut dyn KeeperEnv),
    ) -> Vec<NetdbAction> {
        let mut env = SeekerEnv {
            token,
            plain: &self.plain,
            owner: &self.owner,
            out: vec![],
        };
        f(&mut self.keeper, &mut env);
        let mut acts = vec![];
        for o in env.out {
            match o {
                KeeperOut::Netdb(a) => acts.push(a),
                KeeperOut::Health(h) => self.health.push(h),
                _ => {}
            }
        }
        acts
    }
}

/// Ten people look for one; it sees them all within two days.
async fn sb5(e: &Env) -> Row {
    let mut t = Transport::spawn(config(&e.dir, "cli", &BTreeMap::new()));
    let mut ps = vec![e.profile("sb5-alice", "srv")];
    start(&mut ps, A).await?;
    let na = ps[A].npub();
    let mut token = 0u64;
    let mut seekers = vec![];
    let mut npubs = BTreeSet::new();
    for i in 0..10 {
        let secret = random32();
        let r = forged(&secret, &na, now_ms(), 2 * 86_400, &format!("number {i}"))?;
        npubs.insert(r.npub);
        seekers.push(Seeker {
            keeper: Keeper::new(slot_seeds(&na), r.expires_at, [], Health::Placing, None),
            plain: zeroize::Zeroizing::new(r.pack().map_err(err("pack"))?),
            owner: na,
            health: vec![],
        });
    }
    let from = Instant::now();
    // two at a time, the next pair when the first is through
    for pair in seekers.chunks_mut(2) {
        for s in pair.iter_mut() {
            let acts = s.with(&mut token, |k, env| k.start(now_ms(), env));
            t.apply_netdb(acts);
        }
        let until = Instant::now() + Duration::from_secs(400);
        while pair.iter().any(|s| s.keeper.busy()) {
            if Instant::now() > until {
                return Err("two seekers not through in 400 s".into());
            }
            while let Some(ev) = t.try_netdb_event() {
                for s in pair.iter_mut() {
                    let mut taken = false;
                    let acts = s.with(&mut token, |k, env| taken = k.on_event(&ev, now_ms(), env));
                    t.apply_netdb(acts);
                    if taken {
                        break;
                    }
                }
            }
            for s in pair.iter_mut() {
                if s.keeper.wake().is_some_and(|w| w <= now_ms()) {
                    let acts = s.with(&mut token, |k, env| k.tick(now_ms(), env));
                    t.apply_netdb(acts);
                }
            }
            run_until(&mut ps, 1, || {}, |_| false).await;
        }
    }
    let placed = from.elapsed().as_secs_f64();
    let kept = seekers
        .iter()
        .filter(|s| s.keeper.health() == Health::Kept)
        .count();
    // the first day, and the second by itself
    reads(&mut ps[A], BoxReading::Daily)?;
    run_until(&mut ps, 95, || {}, |ps| ps[A].open_asks.is_empty()).await;
    let n1 = requests(&mut ps[A]).len();
    ps[A].stop();
    ps[A].go_ahead(DAY);
    let n = ps[A].asked.len();
    start(&mut ps, A).await?;
    run_until(
        &mut ps,
        BY_ITSELF_S,
        || {},
        |ps| ps[A].asked[n..].iter().any(|a| a.answered) && ps[A].open_asks.is_empty(),
    )
    .await;
    let q = requests(&mut ps[A]);
    let n2 = q.len();
    let right = q.iter().all(|r| npubs.contains(&r.npub) && r.by_npub);
    Ok((
        n2 == 10 && right,
        format!(
            "ten requests put in {placed:.0} s, {kept} kept; seen by the readings of the first day {n1}, of the second {n2}, each from one of the ten={right}"
        ),
    ))
}

// -------------------------------------------------------------------- SB6

/// One reading a day by itself, none while the box is off.
async fn sb6(e: &Env) -> Row {
    let mut ps = vec![e.profile("sb6-alice", "srv")];
    /// Sets the clock on in steps, each after what was asked is answered.
    async fn go(ps: &mut [Profile], steps: u64, step: u64) {
        for _ in 0..steps {
            run_until(ps, 95, || {}, |ps| ps[A].open_asks.is_empty()).await;
            ps[A].go_ahead(step);
            run_until(ps, 1, || {}, |_| false).await;
        }
        run_until(ps, 95, || {}, |ps| ps[A].open_asks.is_empty()).await;
    }
    fn at_the_screen(p: &mut Profile) -> Result<(), String> {
        screen(p)?;
        let now = p.now();
        p.n().npub_copied(now).map_err(err("copied"))?;
        p.flush();
        Ok(())
    }
    // as a node begins: off
    start(&mut ps, A).await?;
    let at_first = ps[A].n().box_reading().map_err(err("reading"))? == BoxReading::Off;
    go(&mut ps, 8, 6 * HOUR).await;
    at_the_screen(&mut ps[A])?;
    run_until(&mut ps, 5, || {}, |_| false).await;
    let never = ps[A].asked.len();
    // switched on: read at once, then once on each of three days
    let n = ps[A].asked.len();
    let first = day_of(ps[A].now());
    reads(&mut ps[A], BoxReading::Daily)?;
    go(&mut ps, 36, 2 * HOUR).await;
    let last = day_of(ps[A].now());
    let per_day =
        own_readings(&mut ps[A], n).ok_or("another day's slots, or a stranger's, read")?;
    // the last day may not have come to its reading (within two hours of
    // midnight) yet
    let once = per_day.values().all(|n| *n == 1) && (first..last).all(|d| per_day.contains_key(&d));
    // the router answered
    let done = ps[A]
        .tr
        .as_ref()
        .map(Transport::stats)
        .unwrap_or_default()
        .get("netdb_done")
        .copied()
        .unwrap_or(0);
    // switched off: nothing, over a start as well, whatever is on the screen
    reads(&mut ps[A], BoxReading::Off)?;
    let n = ps[A].asked.len();
    at_the_screen(&mut ps[A])?;
    go(&mut ps, 8, 6 * HOUR).await;
    ps[A].stop();
    start(&mut ps, A).await?;
    at_the_screen(&mut ps[A])?;
    go(&mut ps, 8, 6 * HOUR).await;
    let off = ps[A].asked.len() - n;
    Ok((
        at_first && never == 0 && once && done >= u64::from(last - first) && off == 0,
        format!(
            "off at first={at_first}, in two days, at the screen and with the npub copied {never} readings; switched on: readings by day {:?} of days {first} … {last}, answered {done}; switched off: {off} in four days with a start between them",
            per_day.values().collect::<Vec<_>>()
        ),
    ))
}

// -------------------------------------------------------------------- SB7

/// A request renewed while it waits and after it was withdrawn; what a later
/// version put there is read over and kept.
async fn sb7(e: &Env) -> Row {
    let mut t = e.stranger();
    let mut ps = vec![e.profile("sb7-alice", "srv"), e.profile("sb7-bob", "cli")];
    for who in [A, B] {
        start(&mut ps, who).await?;
    }
    let na = ps[A].npub();
    // a type this version does not know, in every slot
    let mut b = vec![0x77; CELL_LEN];
    b[0] = 200;
    let later = Cell::from_bytes(&b).map_err(err("cell"))?;
    if later.kind() != CellKind::Unknown(200) {
        return Err("the cell is of a known type".into());
    }
    let all = (0..8)
        .map(|s| (s, record(std::slice::from_ref(&later))))
        .collect();
    plant(&mut ps, &mut t, &na, all).await?;
    let first = search(&mut ps[B], &na, "first")?;
    reads(&mut ps[A], BoxReading::Daily)?;
    screen(&mut ps[A])?;
    let s1 = seen(&mut ps, A, &first, LIVE_S)
        .await
        .ok_or("the first not seen")?;
    let unknown = ps[A].n().stat("box_cell_unknown");
    // anew while it waits
    let second = search(&mut ps[B], &na, "second")?;
    let gone = state(&mut ps[B], &first) == Some(SearchState::Withdrawn);
    screen(&mut ps[A])?;
    let s2 = seen(&mut ps, A, &second, LIVE_S)
        .await
        .ok_or("the second not alone")?;
    let words = requests(&mut ps[A])[0].note.as_deref() == Some("second");
    // withdrawn: nothing of Bob's is left on any day
    let now = ps[B].now();
    ps[B]
        .n()
        .withdraw_search(&second, now)
        .map_err(err("withdraw"))?;
    ps[B].flush();
    let d = days(&ps[A]);
    let empty = emptied(&mut ps, &mut t, &na, d, Some(&later)).await?;
    // and anew after that
    let third = search(&mut ps[B], &na, "third")?;
    screen(&mut ps[A])?;
    let s3 = seen(&mut ps, A, &third, LIVE_S)
        .await
        .ok_or("the third not alone")?;
    let words = words && requests(&mut ps[A])[0].note.as_deref() == Some("third");
    let kept = until_state(&mut ps, B, &third, SearchState::Kept, 300).await;
    let today = day_of(now_ms());
    let there = cells(&mut ps, &mut t, &na, today..=today).await?;
    let slots = |ours: bool| -> BTreeSet<u8> {
        there
            .iter()
            .filter(|x| (x.2 != later) == ours)
            .map(|x| x.1)
            .collect()
    };
    let (old, mine) = (slots(false), slots(true));
    Ok((
        unknown > 0 && gone && words && kept.is_some() && old.len() == 8 && !mine.is_empty(),
        format!(
            "seen {s1:.0} s; renewed while it waited: the newer alone after {s2:.0} s; withdrawn: the box empty after {empty:.0} s; renewed after that: alone after {s3:.0} s; a cell of an unknown type passed over {unknown} times and still in {} of 8 slots, beside Bob's in {mine:?}",
            old.len()
        ),
    ))
}

// -------------------------------------------------------------------- SB9

/// Floodfills that take nothing ahead, and floodfills that take nothing of
/// the longest term: said, and the live way works.
async fn sb9(e: &Env) -> Row {
    // nothing ahead: found on the days the seeker is online
    let mut ps = vec![e.profile("sb9a-alice", "srv"), e.profile("sb9a-bob", "cli")];
    ps[B].floodfills = Floodfills::TakeNothingAhead;
    for who in [A, B] {
        start(&mut ps, who).await?;
    }
    let na = ps[A].npub();
    let id = search(&mut ps[B], &na, "today only")?;
    let today = until_state(&mut ps, B, &id, SearchState::TodayOnly, 600)
        .await
        .ok_or("not told that it lies there for today only")?;
    let t1 = told(&ps[B], &id, SearchState::TodayOnly);
    reads(&mut ps[A], BoxReading::Daily)?;
    let same_day = seen(&mut ps, A, &id, LIVE_S)
        .await
        .ok_or("not found the same day")?;
    drop(ps);

    // nothing long: blocked, and the short records find the way
    let mut ps = vec![e.profile("sb9b-alice", "srv"), e.profile("sb9b-bob", "cli")];
    for p in ps.iter_mut() {
        p.floodfills = Floodfills::TakeNothingLong;
    }
    for who in [A, B] {
        start(&mut ps, who).await?;
    }
    let na = ps[A].npub();
    reads(&mut ps[A], BoxReading::Daily)?;
    screen(&mut ps[A])?;
    let id = search(&mut ps[B], &na, "right now")?;
    let from = Instant::now();
    let live = seen(&mut ps, A, &id, LIVE_S)
        .await
        .ok_or("not found live")?;
    let blocked = until_state(&mut ps, B, &id, SearchState::Blocked, 600)
        .await
        .map(|_| from.elapsed().as_secs_f64())
        .ok_or("not told that the box keeps nothing")?;
    let t2 = told(&ps[B], &id, SearchState::Blocked);
    Ok((
        t1 && t2,
        format!(
            "nothing ahead taken: today_only after {today:.0} s, event={t1}, found the same day after {same_day:.0} s; nothing long taken: live after {live:.0} s, blocked said after {blocked:.0} s, event={t2}"
        ),
    ))
}

// ------------------------------------------------------------------- SB10

/// Somebody looks for a person in the first seconds: its router is not
/// there yet, and the first operations reach nobody.
async fn sb10(e: &Env) -> Row {
    let mut ps = vec![e.profile("sb10-alice", "srv"), e.profile("sb10-bob", "cli")];
    start(&mut ps, A).await?;
    let na = ps[A].npub();
    reads(&mut ps[A], BoxReading::Daily)?;
    stand(STAND_CTL_LOG, &e.script, &["halt", "cli", "kill"]);
    screen(&mut ps[A])?;
    ps[B].start();
    let from = Instant::now();
    let id = search(&mut ps[B], &na, "in the first seconds")?;
    let in_vain = |p: &Profile| {
        let s = p.tr.as_ref().map(Transport::stats).unwrap_or_default();
        s.get("netdb_no_router").copied().unwrap_or(0)
    };
    run_until(&mut ps, 60, || {}, |ps| in_vain(&ps[B]) > 0).await;
    let n = in_vain(&ps[B]);
    let there = from.elapsed().as_secs();
    stand(STAND_CTL_LOG, &e.script, &["relaunch", "cli"]);
    let found = seen(&mut ps, A, &id, LIVE_S.saturating_sub(there)).await;
    let secs = from.elapsed().as_secs();
    Ok((
        n > 0 && found.is_some(),
        format!(
            "the seeker's router not there for the first {there} s, {n} operations answered with zeros; seen={} {secs} s after the search began",
            found.is_some()
        ),
    ))
}

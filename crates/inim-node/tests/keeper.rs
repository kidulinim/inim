//! BK1 … BK4: the keeper of a request box alone, without a node and without
//! a database (ADR-024, patch D10): capacity with losses, floodfills that
//! refuse, the attacker with the slot keys, wiping. Criteria:
//! docs/plans/p4-test-matrix.md, "Patch D10".

mod support;

use std::collections::{BTreeMap, BTreeSet};

use inim_node::keeper::{
    AHEAD_DAYS, DAY_S, Health, Keeper, KeeperEnv, KeeperOut, LIVE_REFRESH_MS, Place, day_of,
};
use inim_node::sim::Rng;
use inim_node::sim_netdb::{Record, SimNetdb};
use inim_transport_api::{FloodfillKind, NetdbAction, NetdbEvent};
use inim_wire::request_box::{BoxRecord, CELL_LEN, Cell, slot_seeds};
use support::report;

/// 2026-12-22 00:00:00 UTC.
const T0: u64 = 1_797_897_600_000;
const HOUR: u64 = 3_600_000;
const DAY: u64 = 24 * HOUR;

/// A cell of seeker `who`: the format's first bytes, the rest its own.
fn cell(who: u32, day: u32, copy: u8) -> Cell {
    let mut b = vec![0u8; CELL_LEN];
    b[0] = 1;
    b[1..5].copy_from_slice(&who.to_be_bytes());
    b[5..9].copy_from_slice(&day.to_be_bytes());
    b[9] = copy;
    Cell::from_bytes(&b).expect("cell")
}

fn seeker_of(c: &Cell) -> u32 {
    u32::from_be_bytes(c.as_bytes()[1..5].try_into().expect("4"))
}

struct Env<'a> {
    who: u32,
    token: &'a mut u64,
    rng: &'a mut Rng,
    out: Vec<KeeperOut>,
}

impl KeeperEnv for Env<'_> {
    fn token(&mut self) -> u64 {
        *self.token += 1;
        *self.token
    }
    fn below(&mut self, n: u32) -> u32 {
        self.rng.below(u64::from(n)) as u32
    }
    fn cell(&mut self, day: u32, copy: u8) -> Option<Cell> {
        Some(cell(self.who, day, copy))
    }
    fn out(&mut self, o: KeeperOut) {
        self.out.push(o);
    }
}

/// One seeker's app: what it stores, and its keeper while it runs.
struct Seeker {
    until: u64,
    places: BTreeMap<(u32, u8), Place>,
    checked: Option<u32>,
    health: Health,
    wiped: bool,
    keeper: Option<Keeper>,
}

/// Seekers of one person, and the floodfills.
struct World {
    now: u64,
    db: SimNetdb,
    rng: Rng,
    token: u64,
    seq: u64,
    seekers: Vec<Seeker>,
    /// When an action takes effect and is answered.
    doing: BTreeMap<(u64, u64), (usize, NetdbAction)>,
    puts: u64,
}

impl World {
    fn new(seed: u64) -> World {
        World {
            now: T0,
            db: SimNetdb::default(),
            rng: Rng::new(seed),
            token: 0,
            seq: 0,
            seekers: Vec::new(),
            doing: BTreeMap::new(),
            puts: 0,
        }
    }

    fn seeker(&mut self, until_ms: u64) -> usize {
        self.seekers.push(Seeker {
            until: until_ms / 1000,
            places: BTreeMap::new(),
            checked: None,
            health: Health::Placing,
            wiped: false,
            keeper: None,
        });
        self.seekers.len() - 1
    }

    /// The app of `i` starts (what was stored is all it has).
    fn open(&mut self, i: usize) {
        let s = &mut self.seekers[i];
        s.keeper = Some(Keeper::new(
            slot_seeds(&[7; 32]),
            s.until,
            s.places.values().cloned(),
            s.health,
            s.checked,
        ));
    }

    fn close(&mut self, i: usize) {
        self.seekers[i].keeper = None;
        self.doing.retain(|_, (w, a)| {
            // what already left goes on
            *w != i || matches!(a, NetdbAction::Publish { .. })
        });
    }

    fn with(&mut self, i: usize, f: impl FnOnce(&mut Keeper, u64, &mut dyn KeeperEnv)) {
        let Some(mut k) = self.seekers[i].keeper.take() else {
            return;
        };
        let mut env = Env {
            who: i as u32,
            token: &mut self.token,
            rng: &mut self.rng,
            out: Vec::new(),
        };
        f(&mut k, self.now, &mut env);
        let out = env.out;
        self.seekers[i].keeper = Some(k);
        for o in out {
            let s = &mut self.seekers[i];
            match o {
                KeeperOut::Placed(p) => {
                    s.places.insert((p.day, p.copy), p);
                    // the two copies of a day never lie in one slot
                    let all = s.places.values();
                    for (a, b) in all.clone().flat_map(|a| all.clone().map(move |b| (a, b))) {
                        assert!(
                            a.day != b.day
                                || a.copy / 2 != b.copy / 2
                                || a.copy == b.copy
                                || a.slot != b.slot,
                            "{a:?} {b:?}"
                        );
                    }
                }
                KeeperOut::Gone { day, copy } => {
                    s.places.remove(&(day, copy));
                }
                KeeperOut::Checked { day } => s.checked = Some(day),
                KeeperOut::Health(h) => s.health = h,
                KeeperOut::Wiped => s.wiped = true,
                KeeperOut::Netdb(a) => {
                    if matches!(a, NetdbAction::Publish { .. }) {
                        self.puts += 1;
                    }
                    let d = self.db.delay_ms + self.rng.below(self.db.jitter_ms + 1);
                    self.seq += 1;
                    self.doing.insert((self.now + d, self.seq), (i, a));
                }
            }
        }
    }

    fn next(&self) -> Option<u64> {
        let mut t = self.doing.keys().next().map(|k| k.0);
        for s in &self.seekers {
            if let Some(w) = s.keeper.as_ref().and_then(Keeper::wake) {
                t = Some(t.map_or(w, |x| x.min(w)));
            }
        }
        t
    }

    fn run_until(&mut self, until: u64) {
        while let Some(t) = self.next().filter(|t| *t <= until) {
            self.now = self.now.max(t);
            while let Some((&k, _)) = self.doing.iter().next().filter(|(k, _)| k.0 <= self.now) {
                let Some((i, a)) = self.doing.remove(&k) else {
                    break;
                };
                for ev in self.db.carry_out(i, &a, self.now) {
                    self.answer(i, &ev);
                }
            }
            for i in 0..self.seekers.len() {
                if self.seekers[i]
                    .keeper
                    .as_ref()
                    .and_then(Keeper::wake)
                    .is_some_and(|w| w <= self.now)
                {
                    self.with(i, |k, now, env| k.tick(now, env));
                }
            }
        }
        self.now = until;
    }

    fn run_for(&mut self, ms: u64) {
        self.run_until(self.now + ms);
    }

    fn answer(&mut self, i: usize, ev: &NetdbEvent) {
        self.with(i, |k, now, env| {
            k.on_event(ev, now, env);
        });
    }

    /// A session of `i`: the app opens, looks after its box, stays `ms`.
    fn session(&mut self, i: usize, ms: u64) {
        self.open(i);
        self.with(i, |k, now, env| {
            if k.due(now) {
                k.start(now, env);
            }
        });
        self.run_for(ms);
        self.close(i);
    }

    /// Whose cells the owner sees when it reads today's slots, three
    /// floodfills each.
    fn owner_reads(&self) -> BTreeSet<u32> {
        self.reads(FloodfillKind::I2pd, 3)
    }

    fn reads(&self, kind: FloodfillKind, n: usize) -> BTreeSet<u32> {
        let day = day_of(self.now);
        slot_seeds(&[7; 32])
            .iter()
            .flat_map(|s| self.db.read(kind, n, s, day, self.now).0)
            .filter_map(|c| BoxRecord::decode(&c.payload).ok())
            .flat_map(|r| r.occupied().map(seeker_of).collect::<Vec<_>>())
            .collect()
    }
}

/// `n` seekers, each online three times a day for 15 minutes at hours of its
/// own, for `days` days; floodfills are lost at `loss` a day. The share of
/// requests the owner has seen by its 1st, 2nd, 3rd and 7th daily reading.
fn capacity(n: usize, days: u64, loss: f64, seed: u64) -> [f64; 4] {
    let mut w = World::new(seed);
    for _ in 0..n {
        w.seeker(T0 + 40 * DAY);
    }
    // (time, seeker or the owner's reading)
    let mut plan: Vec<(u64, Option<usize>)> = Vec::new();
    for i in 0..n {
        let hours: Vec<u64> = (0..3).map(|_| w.rng.below(DAY - HOUR)).collect();
        for d in 0..days {
            for h in &hours {
                plan.push((T0 + d * DAY + h, Some(i)));
            }
        }
    }
    let at = w.rng.below(DAY - HOUR);
    for d in 1..days {
        plan.push((T0 + d * DAY + at, None));
    }
    plan.sort();
    let mut seen: Vec<Option<usize>> = vec![None; n];
    let (mut reading, mut day) = (0usize, 0);
    for (t, who) in plan {
        if t > w.now {
            w.run_until(t);
        }
        if (t - T0) / DAY > day {
            day = (t - T0) / DAY;
            w.db.churn(loss, &mut w.rng);
            w.db.sweep(w.now);
        }
        match who {
            Some(i) => {
                w.open(i);
                w.with(i, |k, now, env| {
                    if k.due(now) {
                        k.start(now, env);
                    }
                });
                // closed 15 minutes later: here by the next visit at the
                // latest (sessions of different seekers overlap)
                let until = w.now + 15 * 60_000;
                w.run_until(until.min(w.now + 60_000));
            }
            None => {
                reading += 1;
                for i in w.owner_reads() {
                    seen[i as usize].get_or_insert(reading);
                }
            }
        }
    }
    [1, 2, 3, 7]
        .map(|k| seen.iter().filter(|s| s.is_some_and(|r| r <= k)).count() as f64 / n as f64)
}

#[test]
fn bk1_capacity() {
    // As the model of the decision (22 December 2026): 8 slots, 3 cells,
    // three floodfills asked, a tenth of them lost every day.
    let measure = |n: usize, runs: u64| {
        let mut sum = [0.0; 4];
        for seed in 0..runs {
            let c = capacity(n, 9, 0.10, 100 + seed);
            for (s, x) in sum.iter_mut().zip(c) {
                *s += 100.0 * x / runs as f64;
            }
        }
        report(&format!(
            "BK1 {n} seekers, 10 %/day lost: seen by the 1st/2nd/3rd/7th reading \
             {:.1}/{:.1}/{:.1}/{:.1} %",
            sum[0], sum[1], sum[2], sum[3]
        ));
        sum
    };
    let ten = measure(10, 12);
    assert!(ten[1] >= 99.0 && ten[3] >= 99.9, "{ten:?}");
    let twenty = measure(20, 8);
    assert!(twenty[2] >= 95.0, "{twenty:?}");
    // Fifty at once are too many for eight slots: they come in over days.
    let fifty = measure(50, 4);
    assert!(fifty[3] >= 85.0, "{fifty:?}");
    assert!(fifty[0] < 90.0, "the model has no limit: {fifty:?}");
}

/// One session puts the request a week ahead: it is there on every one of
/// the next seven days, on the last day of the run it is not.
#[test]
fn bk2_a_week_ahead() {
    let mut w = World::new(1);
    let a = w.seeker(T0 + 30 * DAY);
    w.run_for(10 * HOUR);
    w.session(a, 5 * 60_000);
    assert_eq!(w.seekers[a].health, Health::Kept);
    assert_eq!(w.seekers[a].places.len(), 2 * (1 + AHEAD_DAYS as usize));
    let mut on = Vec::new();
    for d in 0..=AHEAD_DAYS as u64 + 1 {
        for h in [0, 6, 17, 23] {
            let t = T0 + d * DAY + h * HOUR + 60_000;
            if t < w.now {
                continue;
            }
            w.run_until(t);
            on.push((d, h, w.owner_reads().contains(&(a as u32))));
        }
    }
    for (d, h, there) in &on {
        assert_eq!(*there, *d <= u64::from(AHEAD_DAYS), "day {d} hour {h}");
    }
    report(&format!(
        "BK2 one session puts a request {AHEAD_DAYS} days ahead: there at {} of {} hours of \
         days 0 ... {}, on none of the day after",
        on.iter().filter(|x| x.2).count(),
        on.iter().filter(|x| x.0 <= u64::from(AHEAD_DAYS)).count(),
        AHEAD_DAYS
    ));

    // A run with days enough ahead puts nothing new; one with fewer does.
    let mut w = World::new(2);
    let a = w.seeker(T0 + 30 * DAY);
    w.session(a, 5 * 60_000);
    let first = w.puts;
    w.run_until(T0 + 3 * DAY + HOUR);
    w.session(a, 5 * 60_000);
    assert_eq!(w.puts, first, "4 days left ahead: only looked after");
    w.run_until(T0 + 4 * DAY + HOUR);
    w.session(a, 5 * 60_000);
    assert_eq!(w.puts, first + 2 * 4, "3 days left: up to a week again");
    // The same day again: once is enough.
    let n = w.db.log.len();
    w.session(a, 5 * 60_000);
    assert_eq!(w.db.log.len(), n);

    // The request ends: no day after its term.
    let mut w = World::new(3);
    let a = w.seeker(T0 + 2 * DAY);
    w.session(a, 5 * 60_000);
    let days: BTreeSet<u32> = w.seekers[a].places.keys().map(|k| k.0).collect();
    assert_eq!(days, BTreeSet::from([day_of(T0), day_of(T0) + 1]));
    assert_eq!(w.seekers[a].health, Health::Kept);
}

fn garbage(rng: &mut Rng, published: u32, expires: u16) -> Record {
    let mut r = BoxRecord::default();
    for c in &mut r.cells {
        let mut b = vec![1u8; CELL_LEN];
        b[1..9].copy_from_slice(&(rng.next_u64() | (1 << 63)).to_be_bytes());
        *c = Cell::from_bytes(&b).expect("cell");
    }
    Record {
        published,
        expires,
        payload: r.encode(),
    }
}

#[test]
fn bk3_refused_and_attacked() {
    let today = day_of(T0);
    let day_end = (u64::from(today) + 1) * DAY_S;

    // (a) i2pd that takes nothing from the future: today only, `published`
    // now, put again in every session.
    let mut w = World::new(1);
    w.db.i2pd_max_ahead_s = Some(600);
    let a = w.seeker(T0 + 30 * DAY);
    w.run_for(9 * HOUR);
    let t = w.now;
    w.session(a, 10 * 60_000);
    assert_eq!(w.seekers[a].health, Health::TodayOnly);
    assert!(w.owner_reads().contains(&0));
    report(&format!(
        "BK3 records of tomorrow refused: today only, found out within {} s",
        (w.now - t) / 1000
    ));
    w.run_until(T0 + DAY + 9 * HOUR);
    assert!(w.owner_reads().is_empty(), "nothing for the next day");
    w.session(a, 10 * 60_000);
    assert!(w.owner_reads().contains(&0), "there again");
    // The floodfills take such records again: a week ahead at the next run.
    w.db.i2pd_max_ahead_s = None;
    w.run_until(T0 + 2 * DAY + 9 * HOUR);
    w.session(a, 10 * 60_000);
    assert_eq!(w.seekers[a].health, Health::Kept);
    w.run_until(T0 + 8 * DAY);
    assert!(w.owner_reads().contains(&0));

    // (b) i2pd that keeps nothing longer than an ordinary LeaseSet: the
    // seeker is told, and the short record on Java works.
    let mut w = World::new(2);
    w.db.i2pd_max_term_s = Some(11 * 60);
    let a = w.seeker(T0 + 30 * DAY);
    w.run_for(9 * HOUR);
    let t = w.now;
    w.open(a);
    w.with(a, |k, now, env| k.live(now, now + 30 * 60_000, env));
    w.with(a, |k, now, env| k.start(now, env));
    w.run_for(60_000);
    assert!(
        w.reads(FloodfillKind::Java, 2).contains(&0),
        "within a minute"
    );
    while w.seekers[a].health == Health::Placing {
        w.run_for(10_000);
        assert!(w.now - t < 10 * 60_000, "no verdict");
    }
    assert_eq!(w.seekers[a].health, Health::Blocked);
    report(&format!(
        "BK3 long records refused: blocked, told after {} s",
        (w.now - t) / 1000
    ));
    // for half an hour, not longer
    for m in [5, 15, 25, 33] {
        w.run_until(t + m * 60_000);
        assert!(w.reads(FloodfillKind::Java, 2).contains(&0), "minute {m}");
    }
    w.run_until(t + 50 * 60_000);
    assert!(w.reads(FloodfillKind::Java, 2).is_empty());
    const { assert!(LIVE_REFRESH_MS < 14 * 60_000) };

    // (c) An attacker with the slot keys locks slots before the seeker
    // comes: three of eight do not stop it, all eight do.
    for locked in [3, 8] {
        let mut w = World::new(3);
        let seeds = slot_seeds(&[7; 32]);
        for d in today..=today + AHEAD_DAYS {
            for s in seeds.iter().take(locked) {
                let r = garbage(&mut w.rng, u32::MAX - 65_535, 65_535);
                assert!(w.db.store(FloodfillKind::I2pd, 8, s, d, &r, w.now) > 0);
            }
        }
        let a = w.seeker(T0 + 30 * DAY);
        w.session(a, 15 * 60_000);
        let want = if locked == 8 {
            Health::Blocked
        } else {
            Health::Kept
        };
        assert_eq!(w.seekers[a].health, want, "{locked} slots");
        assert_eq!(w.owner_reads().contains(&0), locked == 3);
    }

    // (d) An attacker wipes the box at noon: the next day's run finds the
    // request gone for that day and puts it back.
    let mut w = World::new(4);
    let a = w.seeker(T0 + 30 * DAY);
    w.session(a, 5 * 60_000);
    w.run_until(T0 + DAY + 12 * HOUR);
    for s in &slot_seeds(&[7; 32]) {
        let r = Record {
            published: (day_end + DAY_S - 1800) as u32,
            expires: 65_535,
            payload: BoxRecord::default().encode(),
        };
        w.db.store(FloodfillKind::I2pd, 8, s, today + 1, &r, w.now);
    }
    assert!(w.owner_reads().is_empty(), "wiped");
    w.session(a, 5 * 60_000);
    assert!(w.owner_reads().contains(&0), "put back");

    // (e) One floodfill of the four holds a record that cannot be outdone:
    // the others keep the request.
    let mut w = World::new(5);
    let seeds = slot_seeds(&[7; 32]);
    for s in &seeds {
        let r = garbage(&mut w.rng, u32::MAX - 65_535, 65_535);
        w.db.store(FloodfillKind::I2pd, 1, s, today, &r, w.now);
    }
    let a = w.seeker(T0 + 30 * DAY);
    w.session(a, 5 * 60_000);
    assert_eq!(w.seekers[a].health, Health::Kept);
    assert!(w.owner_reads().contains(&0));

    // (f) No floodfill answers: that is no blocking, and the run is
    // repeated by itself.
    let mut w = World::new(6);
    w.db.down = true;
    let a = w.seeker(T0 + 30 * DAY);
    w.open(a);
    w.with(a, |k, now, env| k.start(now, env));
    w.run_for(4 * 60_000);
    assert_eq!(w.seekers[a].health, Health::Placing);
    w.db.down = false;
    w.run_for(10 * 60_000);
    assert_eq!(w.seekers[a].health, Health::Kept);
}

#[test]
fn bk4_wiped_and_neighbours() {
    // Two seekers at the very same moment, whatever slots they take: both
    // are kept, in every one of many runs.
    let mut lost = 0;
    let runs = 40;
    for seed in 0..runs {
        let mut w = World::new(1_000 + seed);
        let (a, b) = (w.seeker(T0 + 30 * DAY), w.seeker(T0 + 30 * DAY));
        for i in [a, b] {
            w.open(i);
        }
        for i in [a, b] {
            w.with(i, |k, now, env| k.start(now, env));
        }
        w.run_for(10 * 60_000);
        for d in 0..=u64::from(AHEAD_DAYS) {
            w.run_until(w.now.max(T0 + d * DAY + HOUR));
            lost += 2 - w.owner_reads().len();
        }
    }
    report(&format!(
        "BK4 two seekers at the same moment, {runs} runs: {lost} of {} not seen",
        runs * 2 * 8
    ));
    assert_eq!(lost, 0);

    // One wipes its request: the neighbour's cells stay, on every day.
    let mut w = World::new(7);
    let (a, b) = (w.seeker(T0 + 30 * DAY), w.seeker(T0 + 30 * DAY));
    w.session(a, 5 * 60_000);
    w.session(b, 5 * 60_000);
    // the app is closed in the middle of it: the next start goes on
    w.open(a);
    w.with(a, |k, now, env| k.wipe(now, env));
    w.run_for(5_000);
    w.close(a);
    assert!(!w.seekers[a].wiped);
    w.open(a);
    w.with(a, |k, now, env| k.wipe(now, env));
    w.run_for(5 * 60_000);
    assert!(w.seekers[a].wiped && w.seekers[a].places.is_empty());
    for d in 0..=u64::from(AHEAD_DAYS) {
        w.run_until(w.now.max(T0 + d * DAY + HOUR));
        assert_eq!(w.owner_reads(), BTreeSet::from([b as u32]), "day {d}");
    }

    // Wiped while its records are still on their way: nothing is left.
    for ms in (0..60_000).step_by(1_700) {
        let mut w = World::new(8);
        let a = w.seeker(T0 + 30 * DAY);
        w.open(a);
        w.with(a, |k, now, env| k.start(now, env));
        w.run_for(ms);
        w.with(a, |k, now, env| k.wipe(now, env));
        w.run_for(10 * 60_000);
        assert!(w.seekers[a].wiped, "{ms} ms");
        for d in 0..=u64::from(AHEAD_DAYS) {
            w.run_until(w.now.max(T0 + d * DAY + HOUR));
            assert!(w.owner_reads().is_empty(), "{ms} ms, day {d}");
        }
    }

    // Wiped while a neighbour puts its own: it had read the slot before and
    // brings the cell back; the wipe looks again.
    for ms in (0..24_000).step_by(800) {
        let mut w = World::new(10);
        let (a, b) = (w.seeker(T0 + 30 * DAY), w.seeker(T0 + 30 * DAY));
        w.session(a, 5 * 60_000);
        for i in [a, b] {
            w.open(i);
        }
        w.with(b, |k, now, env| k.start(now, env));
        w.run_for(ms);
        w.with(a, |k, now, env| k.wipe(now, env));
        w.run_for(10 * 60_000);
        assert!(w.seekers[a].wiped, "{ms} ms");
        for d in 0..=u64::from(AHEAD_DAYS) {
            w.run_until(w.now.max(T0 + d * DAY + HOUR));
            assert_eq!(
                w.owner_reads(),
                BTreeSet::from([b as u32]),
                "{ms} ms, day {d}"
            );
        }
    }

    // Without the network the wipe waits and is carried out later.
    let mut w = World::new(9);
    let a = w.seeker(T0 + 30 * DAY);
    w.session(a, 5 * 60_000);
    w.db.down = true;
    w.open(a);
    w.with(a, |k, now, env| k.wipe(now, env));
    w.run_for(20 * 60_000);
    assert!(!w.seekers[a].wiped);
    let asked = w.db.log.len();
    w.db.down = false;
    w.run_for(20 * 60_000);
    assert!(w.seekers[a].wiped);
    assert!(asked < 80, "no storm while offline: {asked}");
}

//! Keeps one request in somebody's box (ADR-024 "The seeker", patch D10):
//! read the slot, merge, put, read back, repeat.
//!
//! The keeper knows neither the npubs nor a database: its input is the seeds
//! of the box's slots, sealed cells ([`KeeperEnv::cell`]) and the term. So a
//! hub that keeps a box for a seeker who is away (stage 12, ADR-024
//! "Later") can run it as it is, from cells the seeker sealed beforehand.
//! Sans-IO: the caller passes the time and randomness, stores what
//! [`KeeperOut`] tells it before the [`NetdbAction`]s after it leave, and
//! hands back the answers.
//!
//! **What it does.** A *run* first looks after today's slots, then after the
//! days ahead; each is a job of its own. A job reads up to four slots,
//! puts its cells into free places among the others' (merging what the
//! floodfills hold), waits, and reads back what they keep. Two copies of a
//! request lie in two slots; the first may take somebody's place when
//! nothing is free, the second never does. Besides, while the seeker waits
//! at the screen, a short record goes to Java floodfills ([`Keeper::live`]).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use inim_transport_api::{FloodfillKind, NetdbAction, NetdbCopy, NetdbEvent};
use inim_wire::request_box::{BOX_SLOTS, BoxRecord, Cell};

/// Seconds of a UTC day.
pub const DAY_S: u64 = 86_400;
/// Days after today a request is put for in advance. A setting, not part of
/// the format.
pub const AHEAD_DAYS: u32 = 7;
/// New days are added once fewer than this many are left ahead.
pub const AHEAD_LOW: usize = 4;
/// `published` of a record put in advance: 23:00 UTC of its day. With the
/// longest term (18.2 h) it is held until 17:12 of the next day, so the slot
/// is never empty before midnight; the hour left takes the merges.
pub const LATE_S: u64 = 23 * 3_600;
/// Term of a record on i2pd floodfills: the largest the field holds.
pub const LONG_EXPIRES_S: u16 = u16::MAX;
/// Term of a record on Java floodfills (they take none that ends more than
/// 16 minutes ahead).
pub const SHORT_EXPIRES_S: u64 = 14 * 60;
/// How far ahead a record for Java floodfills may end: their 16 minutes less
/// one for the clocks.
const JAVA_AHEAD_S: u64 = 15 * 60;
/// The short record is put again this often.
pub const LIVE_REFRESH_MS: u64 = 10 * 60_000;
/// Nearest floodfills a record is written to, and read from before writing.
pub const WRITE_FLOODFILLS: u8 = 4;
/// Slots a job reads at once when it looks for a place.
const LOOK_SLOTS: usize = 4;
/// Jobs at work at once.
const MAX_JOBS: usize = 3;
/// Rounds of one job: a place taken by somebody else in between, or a slot
/// that keeps nothing, is tried again elsewhere.
const MAX_ROUNDS: u8 = 4;
/// From a put to reading it back.
pub const SETTLE_MS: u64 = 15_000;
/// An answer that has not come by then never will.
pub const ANSWER_MS: u64 = 90_000;
/// Where no floodfill answered, the run is repeated after this long.
pub const UNREACHED_MS: u64 = 5 * 60_000;
/// The same while somebody waits at the screen and nobody could even be
/// asked: the router has no tunnels yet (an app just opened), or no network.
/// No floodfill learns anything from it.
pub const UNASKED_MS: u64 = 30_000;
/// A record that cannot be put in advance is renewed this often while the
/// node runs (its term is 18.2 h).
const RENEW_MS: u64 = 8 * 3_600_000;

/// The UTC day of a time in milliseconds.
pub fn day_of(now_ms: u64) -> u32 {
    (now_ms / 1000 / DAY_S) as u32
}

/// The copies on i2pd floodfills, and those on Java floodfills.
const LONG_COPIES: [u8; 2] = [0, 1];
const LIVE_COPIES: [u8; 2] = [2, 3];

/// What the floodfills made of the request so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    /// Nothing read back yet: just begun, or no floodfill answers.
    Placing,
    /// Kept for today and for days ahead.
    Kept,
    /// Kept for today only: the request is found on the days the seeker is
    /// online.
    TodayOnly,
    /// Nothing is kept: somebody blocks the box, or the floodfills refuse
    /// such records.
    Blocked,
}

/// Where a copy of the request lies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub day: u32,
    pub copy: u8,
    pub slot: u8,
    pub cell: Cell,
}

/// What the keeper tells its caller, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeeperOut {
    /// To be stored before the next action leaves: the cell may be there
    /// from now on.
    Placed(Place),
    /// The copy is there no more.
    Gone {
        day: u32,
        copy: u8,
    },
    /// Today's places were looked after (to be stored: once a day is
    /// enough).
    Checked {
        day: u32,
    },
    Health(Health),
    /// Every cell is wiped; the keeper has nothing left to do.
    Wiped,
    Netdb(NetdbAction),
}

/// What the keeper needs from its caller.
pub trait KeeperEnv {
    /// A token no other action has.
    fn token(&mut self) -> u64;
    /// Uniform in `0 … n - 1`.
    fn below(&mut self, n: u32) -> u32;
    /// The request sealed for copy `copy` of day `day`, each sealed anew
    /// (equal bytes would tie the slots of different days together). `None`:
    /// there is none (a hub's supply ran out).
    fn cell(&mut self, day: u32, copy: u8) -> Option<Cell>;
    fn out(&mut self, o: KeeperOut);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Task {
    /// Today or a day ahead, `published` late in that day.
    Long,
    /// Today with `published` now: for floodfills that take no other.
    Now,
    /// Today on Java floodfills.
    Live,
    /// Takes the request's cells out.
    Wipe,
}

impl Task {
    fn kind(self) -> FloodfillKind {
        match self {
            Task::Live => FloodfillKind::Java,
            _ => FloodfillKind::I2pd,
        }
    }

    fn copies(self) -> [u8; 2] {
        match self {
            Task::Live => LIVE_COPIES,
            _ => LONG_COPIES,
        }
    }
}

/// One slot as the floodfills answered.
#[derive(Debug, Clone, Default)]
struct Seen {
    /// A floodfill was asked.
    asked: bool,
    answered: bool,
    /// A floodfill holds no record.
    none: bool,
    copies: Vec<(u32, BoxRecord)>,
}

impl Seen {
    fn of(copies: &[NetdbCopy], asked: u8, answered_none: u8) -> Seen {
        Seen {
            asked: asked > 0,
            answered: answered_none > 0 || !copies.is_empty(),
            none: answered_none > 0,
            copies: copies
                .iter()
                .filter_map(|c| Some((c.published, BoxRecord::decode(&c.payload).ok()?)))
                .collect(),
        }
    }

    /// The answer never came: whether anybody was asked is not known.
    fn lost() -> Seen {
        Seen {
            asked: true,
            ..Seen::default()
        }
    }

    /// Of slots none of which was answered.
    fn unreached(seen: &[Seen]) -> Outcome {
        if seen.iter().any(|s| s.asked) {
            Outcome::Unreached
        } else {
            Outcome::Unasked
        }
    }

    fn holds(&self, cell: &Cell) -> bool {
        self.copies.iter().any(|(_, r)| r.contains(cell))
    }
}

/// A slot a record can be written to.
struct Open {
    /// The newest `published` a floodfill holds that can be outdone.
    newest: Option<u32>,
    /// One record has it, not several different ones.
    whole: bool,
    /// The cells to keep: those of the newest records. Two that were put at
    /// the same time by two seekers are merged; what only an older record
    /// holds was taken out by the newer one.
    record: BoxRecord,
}

#[derive(Debug, Clone)]
enum Phase {
    /// Reading slots to put into (or to wipe from).
    Look {
        slots: Vec<u8>,
        seen: Vec<Option<Seen>>,
        token: u64,
        until: u64,
    },
    /// Records on their way.
    Put {
        waiting: Vec<u64>,
        sent: u32,
        until: u64,
    },
    /// Giving the floodfills time to take them.
    Settle { until: u64 },
    /// Reading back.
    Check {
        slots: Vec<u8>,
        seen: Vec<Option<Seen>>,
        token: u64,
        until: u64,
    },
}

#[derive(Debug, Clone)]
struct Job {
    day: u32,
    task: Task,
    round: u8,
    /// Slots that did not keep the request, one bit each.
    tried: u8,
    phase: Phase,
}

fn answers(seen: Vec<Option<Seen>>) -> Vec<Seen> {
    seen.into_iter()
        .map(|s| s.unwrap_or_else(Seen::lost))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Kept,
    /// The floodfills answer and keep nothing.
    Refused,
    /// No floodfill answered.
    Unreached,
    /// None could even be asked.
    Unasked,
}

/// What a run has learnt.
#[derive(Debug, Clone, Default)]
struct Run {
    today: Option<Outcome>,
    ahead_kept: bool,
    ahead_refused: bool,
    /// Some slot was not reached: the run is repeated soon.
    unreached: bool,
    /// Nobody could be asked: sooner, if somebody waits.
    unasked: bool,
}

/// Keeps one request in one box.
#[derive(Debug)]
pub struct Keeper {
    seeds: [[u8; 32]; BOX_SLOTS as usize],
    /// The end of the request's term (s).
    until: u64,
    places: BTreeMap<(u32, u8), (u8, Cell)>,
    health: Health,
    checked: Option<u32>,
    jobs: Vec<Job>,
    queue: VecDeque<(u32, Task)>,
    run: Option<Run>,
    again_at: Option<u64>,
    renewed_at: Option<u64>,
    live_until: u64,
    live_at: Option<u64>,
    wiping: bool,
    wiped: bool,
}

impl Keeper {
    /// A keeper of a request that ends at `until` (s), as it was stored.
    pub fn new(
        seeds: [[u8; 32]; BOX_SLOTS as usize],
        until: u64,
        places: impl IntoIterator<Item = Place>,
        health: Health,
        checked: Option<u32>,
    ) -> Keeper {
        Keeper {
            seeds,
            until,
            places: places
                .into_iter()
                .map(|p| ((p.day, p.copy), (p.slot, p.cell)))
                .collect(),
            health,
            checked,
            jobs: Vec::new(),
            queue: VecDeque::new(),
            run: None,
            again_at: None,
            renewed_at: None,
            live_until: 0,
            live_at: None,
            wiping: false,
            wiped: false,
        }
    }

    pub fn health(&self) -> Health {
        self.health
    }

    pub fn is_wiped(&self) -> bool {
        self.wiped
    }

    /// Something was asked and not answered, or waits to be read back.
    pub fn busy(&self) -> bool {
        !self.jobs.is_empty() || !self.queue.is_empty()
    }

    /// Whether today's places have to be looked after, by the caller's
    /// schedule: once a day; once in every session and every 8 hours as well
    /// while nothing can be put in advance.
    pub fn due(&self, now: u64) -> bool {
        if self.wiping {
            return !self.wiped && !self.busy() && self.again_at.is_none();
        }
        if self.run.is_some() || self.again_at.is_some() || now / 1000 >= self.until {
            return false;
        }
        let fallback = matches!(self.health, Health::TodayOnly | Health::Blocked)
            && self.renewed_at.is_none_or(|t| now >= t + RENEW_MS);
        self.checked != Some(day_of(now)) || fallback
    }

    /// When [`Self::due`] may turn true by itself while the node runs.
    pub fn due_at(&self, now: u64) -> u64 {
        let midnight = u64::from(day_of(now) + 1) * DAY_S * 1000;
        match self.health {
            Health::TodayOnly | Health::Blocked => self
                .renewed_at
                .map_or(midnight, |t| midnight.min((t + RENEW_MS).max(now))),
            _ => midnight,
        }
    }

    /// Looks after today and the days ahead now.
    pub fn start(&mut self, now: u64, env: &mut dyn KeeperEnv) {
        if self.wiping || now / 1000 >= self.until || self.run.is_some() {
            return;
        }
        self.again_at = None;
        self.renewed_at = Some(now);
        let today = day_of(now);
        self.forget_before(today, env);
        self.run = Some(Run::default());
        // Where records in advance are refused, today's goes first with the
        // one time that worked; the days ahead are still tried.
        let first = if self.health == Health::TodayOnly {
            Task::Now
        } else {
            Task::Long
        };
        self.queue.push_back((today, first));
        let ahead: Vec<u32> = self
            .places
            .keys()
            .filter(|(d, c)| *d > today && *c == 0)
            .map(|(d, _)| *d)
            .collect();
        if ahead.len() < AHEAD_LOW {
            for d in today + 1..=today + AHEAD_DAYS {
                if !ahead.contains(&d) && u64::from(d) * DAY_S < self.until {
                    self.queue.push_back((d, Task::Long));
                }
            }
        }
        self.advance(now, env);
    }

    /// The seeker waits at the screen until `until` (ms): a short record on
    /// Java floodfills, now and every ten minutes.
    pub fn live(&mut self, now: u64, until: u64, env: &mut dyn KeeperEnv) {
        if self.wiping || now / 1000 >= self.until {
            return;
        }
        self.live_until = self.live_until.max(until);
        if !self.jobs.iter().any(|j| j.task == Task::Live) {
            self.live_at = Some(now);
        }
        self.tick(now, env);
    }

    /// Until when the short record is kept up (ms).
    pub fn live_until(&self) -> u64 {
        self.live_until
    }

    /// The request ended before this keeper was made (a start after a
    /// crash): it is only [due](Self::due) to be wiped.
    pub fn over(mut self) -> Keeper {
        self.wiping = true;
        self
    }

    /// The request is over: its cells are taken out of every slot of today
    /// and the days ahead. Ends with [`KeeperOut::Wiped`].
    pub fn wipe(&mut self, now: u64, env: &mut dyn KeeperEnv) {
        if self.wiping && (self.busy() || self.wiped) {
            return;
        }
        let on_the_way = self
            .jobs
            .iter()
            .any(|j| matches!(j.phase, Phase::Put { .. } | Phase::Settle { .. }));
        self.wiping = true;
        self.jobs.clear();
        self.queue.clear();
        self.run = None;
        self.again_at = None;
        self.live_at = None;
        self.live_until = 0;
        let today = day_of(now);
        self.forget_before(today, env);
        // The short record ends by itself within a quarter of an hour.
        for c in LIVE_COPIES {
            if self.places.remove(&(today, c)).is_some() {
                env.out(KeeperOut::Gone {
                    day: today,
                    copy: c,
                });
            }
        }
        if on_the_way {
            // A record just handed over could land after the wipe.
            self.again_at = Some(now + SETTLE_MS);
            return;
        }
        let days: BTreeSet<u32> = self.places.keys().map(|(d, _)| *d).collect();
        self.queue.extend(days.into_iter().map(|d| (d, Task::Wipe)));
        self.advance(now, env);
    }

    fn forget_before(&mut self, today: u32, env: &mut dyn KeeperEnv) {
        let old: Vec<(u32, u8)> = self
            .places
            .keys()
            .filter(|(d, _)| *d < today)
            .copied()
            .collect();
        for (day, copy) in old {
            self.places.remove(&(day, copy));
            env.out(KeeperOut::Gone { day, copy });
        }
    }

    /// When [`Self::tick`] is next needed (ms).
    pub fn wake(&self) -> Option<u64> {
        let mut t: Option<u64> = None;
        let mut arm = |x: u64| t = Some(t.map_or(x, |y: u64| y.min(x)));
        for j in &self.jobs {
            arm(match &j.phase {
                Phase::Look { until, .. }
                | Phase::Put { until, .. }
                | Phase::Settle { until }
                | Phase::Check { until, .. } => *until,
            });
        }
        if let Some(x) = self.live_at {
            arm(x);
        }
        if let Some(x) = self.again_at {
            arm(x);
        }
        t
    }

    pub fn tick(&mut self, now: u64, env: &mut dyn KeeperEnv) {
        if self.live_at.is_some_and(|t| t <= now) {
            self.live_at = None;
            let today = day_of(now);
            if now < self.live_until && now / 1000 < self.until && !self.wiping {
                // ahead of what waits: somebody sits at the screen
                self.queue.push_front((today, Task::Live));
                self.live_at = Some(now + LIVE_REFRESH_MS);
            }
        }
        if self.again_at.is_some_and(|t| t <= now) {
            self.again_at = None;
            if self.wiping {
                self.wipe(now, env);
            } else {
                self.start(now, env);
            }
        }
        let mut i = 0;
        while i < self.jobs.len() {
            let over = match &self.jobs[i].phase {
                Phase::Look { until, .. }
                | Phase::Put { until, .. }
                | Phase::Settle { until }
                | Phase::Check { until, .. } => *until <= now,
            };
            if over {
                let j = self.jobs.remove(i);
                if let Some(j) = self.phase_over(j, now, env) {
                    self.jobs.insert(i, j);
                    i += 1;
                }
            } else {
                i += 1;
            }
        }
        self.advance(now, env);
    }

    /// An answer of the transport; `false` if it is not for this keeper.
    pub fn on_event(&mut self, ev: &NetdbEvent, now: u64, env: &mut dyn KeeperEnv) -> bool {
        let Some(i) = self.jobs.iter().position(|j| match &j.phase {
            Phase::Look { token, .. } | Phase::Check { token, .. } => *token == ev.token(),
            Phase::Put { waiting, .. } => waiting.contains(&ev.token()),
            Phase::Settle { .. } => false,
        }) else {
            return false;
        };
        let done = match (&mut self.jobs[i].phase, ev) {
            (Phase::Put { waiting, sent, .. }, NetdbEvent::Published { token, sent: n }) => {
                waiting.retain(|t| t != token);
                *sent += u32::from(*n);
                waiting.is_empty()
            }
            (
                Phase::Look { seen, .. } | Phase::Check { seen, .. },
                NetdbEvent::Fetched {
                    slot,
                    copies,
                    asked,
                    answered_none,
                    ..
                },
            ) => {
                if let Some(s) = seen.get_mut(usize::from(*slot)) {
                    *s = Some(Seen::of(copies, *asked, *answered_none));
                }
                seen.iter().all(Option::is_some)
            }
            _ => false,
        };
        if done {
            let j = self.jobs.remove(i);
            if let Some(j) = self.phase_over(j, now, env) {
                self.jobs.insert(i, j);
            }
            self.advance(now, env);
        }
        true
    }

    // ---------------------------------------------------------------- run

    /// Starts what waits, and ends the run once nothing does.
    fn advance(&mut self, now: u64, env: &mut dyn KeeperEnv) {
        while self.jobs.len() < MAX_JOBS {
            // one job per day at a time: its copies must not meet in a slot
            let Some(i) = self.queue.iter().position(|(d, t)| {
                !self
                    .jobs
                    .iter()
                    .any(|j| j.day == *d && j.task.kind() == t.kind())
            }) else {
                break;
            };
            let Some((day, task)) = self.queue.remove(i) else {
                break;
            };
            if let Some(j) = self.begin(day, task, now, env) {
                self.jobs.push(j);
            }
        }
        let idle = !self.busy();
        if self.wiping {
            if idle && !self.wiped {
                self.wiped = self.places.is_empty();
                if self.wiped {
                    env.out(KeeperOut::Wiped);
                } else {
                    self.again_at = Some(now + UNREACHED_MS);
                }
            }
            return;
        }
        let run_over = !self.queue.iter().any(|(_, t)| *t != Task::Live)
            && !self.jobs.iter().any(|j| j.task != Task::Live);
        if run_over && let Some(run) = self.run.take() {
            self.run_over(&run, now, env);
        }
    }

    fn run_over(&mut self, run: &Run, now: u64, env: &mut dyn KeeperEnv) {
        let today = day_of(now);
        let kept_today = run.today == Some(Outcome::Kept);
        let has_ahead = self.places.keys().any(|(d, c)| *d > today && *c == 0);
        let health = if run.ahead_kept || (kept_today && !run.ahead_refused && has_ahead) {
            Some(Health::Kept)
        } else if kept_today && run.ahead_refused {
            Some(Health::TodayOnly)
        } else if kept_today {
            // no day ahead within the term
            Some(Health::Kept)
        } else if run.today == Some(Outcome::Refused) {
            Some(Health::Blocked)
        } else {
            None
        };
        if run.today.is_some_and(|o| o != Outcome::Unreached) {
            self.checked = Some(today);
            env.out(KeeperOut::Checked { day: today });
        }
        if run.unreached {
            let soon = run.unasked && now < self.live_until;
            self.again_at = Some(now + if soon { UNASKED_MS } else { UNREACHED_MS });
        }
        if let Some(h) = health
            && h != self.health
        {
            self.health = h;
            env.out(KeeperOut::Health(h));
        }
    }

    fn job_over(&mut self, j: &Job, o: Outcome, now: u64) {
        if j.task == Task::Live && o == Outcome::Unasked && now < self.live_until {
            // not in ten minutes: somebody sits at the screen
            self.live_at = Some(now + UNASKED_MS);
        }
        let Some(run) = self.run.as_mut() else { return };
        let today = day_of(now);
        match j.task {
            Task::Live | Task::Wipe => {}
            _ if o == Outcome::Unasked => {
                run.unreached = true;
                run.unasked = true;
                // nor could anybody be asked for the other days
                self.queue.retain(|(_, t)| *t == Task::Live);
            }
            _ if o == Outcome::Unreached => run.unreached = true,
            _ if j.day > today => {
                run.ahead_kept |= o == Outcome::Kept;
                run.ahead_refused |= o == Outcome::Refused;
                if o == Outcome::Refused && !run.ahead_kept {
                    // The nearest day was not kept: the others are not
                    // tried today.
                    self.queue.retain(|(d, t)| *t != Task::Long || *d <= today);
                }
            }
            Task::Long if o == Outcome::Refused => {
                // Not in advance, perhaps as of now.
                self.queue.push_front((j.day, Task::Now));
            }
            _ => run.today = Some(o),
        }
        if matches!(o, Outcome::Unreached | Outcome::Unasked)
            && j.day <= today
            && j.task != Task::Live
        {
            run.today = Some(Outcome::Unreached);
        }
    }

    // ---------------------------------------------------------------- job

    fn own_slots(&self, day: u32, task: Task) -> Vec<u8> {
        let mut v: Vec<u8> = task
            .copies()
            .iter()
            .filter_map(|c| self.places.get(&(day, *c)).map(|(s, _)| *s))
            .collect();
        v.dedup();
        v
    }

    fn fetch(&self, day: u32, task: Task, slots: &[u8], env: &mut dyn KeeperEnv) -> u64 {
        let token = env.token();
        env.out(KeeperOut::Netdb(NetdbAction::Fetch {
            token,
            seeds: slots.iter().map(|s| self.seeds[usize::from(*s)]).collect(),
            day,
            kind: task.kind(),
            floodfills: WRITE_FLOODFILLS,
        }));
        token
    }

    fn look(&self, j: &mut Job, slots: Vec<u8>, now: u64, env: &mut dyn KeeperEnv) {
        let token = self.fetch(j.day, j.task, &slots, env);
        j.phase = Phase::Look {
            seen: vec![None; slots.len()],
            slots,
            token,
            until: now + ANSWER_MS,
        };
    }

    fn check(&self, j: &mut Job, slots: Vec<u8>, now: u64, env: &mut dyn KeeperEnv) {
        let token = self.fetch(j.day, j.task, &slots, env);
        j.phase = Phase::Check {
            seen: vec![None; slots.len()],
            slots,
            token,
            until: now + ANSWER_MS,
        };
    }

    fn begin(&self, day: u32, task: Task, now: u64, env: &mut dyn KeeperEnv) -> Option<Job> {
        let mut j = Job {
            day,
            task,
            round: 0,
            tried: 0,
            phase: Phase::Settle { until: now },
        };
        let own = self.own_slots(day, task);
        match task {
            // What lies there is only read back.
            Task::Long if !own.is_empty() => self.check(&mut j, own, now, env),
            // A record of now is put again wherever it lies.
            Task::Now | Task::Live if !own.is_empty() => {
                let slots = self.with_random(own, 0, env);
                self.look(&mut j, slots, now, env);
            }
            Task::Wipe => {
                if own.is_empty() {
                    return None;
                }
                self.look(&mut j, own, now, env);
            }
            _ => {
                let slots = self.with_random(Vec::new(), 0, env);
                self.look(&mut j, slots, now, env);
            }
        }
        Some(j)
    }

    /// `slots` filled up to [`LOOK_SLOTS`] with random ones not in `tried`.
    fn with_random(&self, mut slots: Vec<u8>, tried: u8, env: &mut dyn KeeperEnv) -> Vec<u8> {
        let mut rest: Vec<u8> = (0..BOX_SLOTS)
            .filter(|s| tried & (1 << s) == 0 && !slots.contains(s))
            .collect();
        while slots.len() < LOOK_SLOTS && !rest.is_empty() {
            slots.push(rest.swap_remove(env.below(rest.len() as u32) as usize));
        }
        slots
    }

    /// The latest `published` a floodfill of this kind takes for `day`.
    fn last_published(j: &Job, now: u64) -> u64 {
        let day_end = (u64::from(j.day) + 1) * DAY_S - 1;
        match j.task.kind() {
            FloodfillKind::I2pd => day_end,
            // the record must still live a minute
            FloodfillKind::Java => day_end.min(now / 1000 + JAVA_AHEAD_S - 60),
        }
    }

    /// The slot as a writer finds it: `None` if whoever holds it cannot be
    /// outdone, or if no floodfill answered.
    fn open(j: &Job, seen: &Seen, now: u64) -> Option<Open> {
        let last = Self::last_published(j, now);
        let writable: Vec<&(u32, BoxRecord)> = seen
            .copies
            .iter()
            .filter(|(p, _)| u64::from(*p) < last)
            .collect();
        if writable.is_empty() && !seen.none {
            return None;
        }
        let newest = writable.iter().map(|(p, _)| *p).max();
        let mut cells: Vec<Cell> = Vec::new();
        let mut whole = true;
        let mut first: Option<&BoxRecord> = None;
        for (_, r) in writable.iter().filter(|(p, _)| Some(*p) == newest) {
            whole &= first.is_none_or(|f| f == r);
            first = first.or(Some(r));
            for c in r.occupied() {
                if !cells.contains(c) {
                    cells.push(c.clone());
                }
            }
        }
        cells.sort();
        let mut record = BoxRecord::default();
        for (to, c) in record.cells.iter_mut().zip(cells) {
            *to = c;
        }
        Some(Open {
            newest,
            whole,
            record,
        })
    }

    fn put(&self, j: &Job, slot: u8, open: &Open, now: u64, env: &mut dyn KeeperEnv) -> u64 {
        let now_s = now / 1000;
        let base = match j.task {
            Task::Long | Task::Wipe => (u64::from(j.day) * DAY_S + LATE_S).max(now_s),
            Task::Now | Task::Live => now_s,
        };
        let published = open
            .newest
            .map_or(base, |n| base.max(u64::from(n) + 1))
            .min(Self::last_published(j, now));
        let expires = match j.task.kind() {
            FloodfillKind::I2pd => LONG_EXPIRES_S,
            FloodfillKind::Java => {
                SHORT_EXPIRES_S.min((now_s + JAVA_AHEAD_S).saturating_sub(published)) as u16
            }
        };
        let token = env.token();
        env.out(KeeperOut::Netdb(NetdbAction::Publish {
            token,
            seed: self.seeds[usize::from(slot)],
            published: published as u32,
            expires,
            payload: open.record.encode(),
            kind: j.task.kind(),
            floodfills: WRITE_FLOODFILLS,
        }));
        token
    }

    /// A phase of `j` ended, by its answers or by time; `None`: so did the
    /// job.
    fn phase_over(&mut self, mut j: Job, now: u64, env: &mut dyn KeeperEnv) -> Option<Job> {
        let phase = std::mem::replace(&mut j.phase, Phase::Settle { until: now });
        let end = match phase {
            Phase::Look { slots, seen, .. } => {
                let seen = answers(seen);
                if j.task == Task::Wipe {
                    self.wipe_slots(&mut j, &slots, &seen, now, env)
                } else {
                    self.place(&mut j, &slots, &seen, now, env)
                }
            }
            Phase::Put { sent, waiting, .. } => {
                if sent == 0 {
                    Some(if waiting.is_empty() {
                        Outcome::Unasked
                    } else {
                        Outcome::Unreached
                    })
                } else if j.task == Task::Live {
                    // Refreshed in ten minutes whatever becomes of it.
                    Some(Outcome::Kept)
                } else {
                    j.phase = Phase::Settle {
                        until: now + SETTLE_MS,
                    };
                    None
                }
            }
            Phase::Settle { .. } => {
                let own = self.own_slots(j.day, j.task);
                if j.task == Task::Wipe {
                    // Looked at again: whoever put a record at the same
                    // moment read the slot before and brought my cell back.
                    j.round += 1;
                    self.look(&mut j, own, now, env);
                } else {
                    self.check(&mut j, own, now, env);
                }
                None
            }
            Phase::Check { slots, seen, .. } => {
                let seen = answers(seen);
                self.checked(&mut j, &slots, &seen, now, env)
            }
        };
        match end {
            None => Some(j),
            Some(o) => {
                self.job_over(&j, o, now);
                None
            }
        }
    }

    fn drop_places(&mut self, j: &Job, env: &mut dyn KeeperEnv) {
        for copy in j.task.copies() {
            if self.places.remove(&(j.day, copy)).is_some() {
                env.out(KeeperOut::Gone { day: j.day, copy });
            }
        }
    }

    /// Puts the copies into the slots just read.
    fn place(
        &mut self,
        j: &mut Job,
        slots: &[u8],
        seen: &[Seen],
        now: u64,
        env: &mut dyn KeeperEnv,
    ) -> Option<Outcome> {
        if !seen.iter().any(|s| s.answered) {
            return Some(Seen::unreached(seen));
        }
        let mut open: Vec<(u8, Open)> = slots
            .iter()
            .zip(seen)
            .filter_map(|(s, x)| Some((*s, Self::open(j, x, now)?)))
            .collect();
        let copies = j.task.copies();
        let own: Vec<Cell> = copies
            .iter()
            .filter_map(|c| self.places.get(&(j.day, *c)).map(|(_, c)| c.clone()))
            .collect();
        let mut put: Vec<(u8, u8, Cell)> = Vec::new(); // copy, slot, cell
        let mut fine: Vec<u8> = Vec::new();
        for (n, copy) in copies.into_iter().enumerate() {
            let old = self.places.get(&(j.day, copy)).cloned();
            if let Some((s, _)) = &old
                && slots.iter().zip(seen).any(|(x, v)| x == s && !v.answered)
            {
                // Nobody told what lies there now: it stays where it is.
                fine.push(*s);
                continue;
            }
            // the other copy's slot is its own, whatever becomes of this one
            let other: Option<u8> = copies
                .iter()
                .filter(|c| **c != copy)
                .find_map(|c| self.places.get(&(j.day, *c)).map(|(s, _)| *s));
            let free = |o: &Open| o.record.cells.iter().position(Cell::is_empty);
            let not_taken = |s: u8, put: &[(u8, u8, Cell)]| {
                Some(s) != other && !fine.contains(&s) && !put.iter().any(|(_, x, _)| *x == s)
            };
            // where it lies, if there is still room; else a free cell; the
            // first copy takes somebody's place rather than none
            let at = old
                .as_ref()
                .and_then(|(s, cell)| {
                    open.iter().position(|(x, o)| {
                        x == s
                            && not_taken(*x, &put)
                            && (o.record.contains(cell) || free(o).is_some())
                    })
                })
                .or_else(|| {
                    open.iter()
                        .position(|(x, o)| not_taken(*x, &put) && free(o).is_some())
                })
                .or_else(|| {
                    let any: Vec<usize> = (0..open.len())
                        .filter(|i| not_taken(open[*i].0, &put))
                        .collect();
                    (n == 0 && !any.is_empty()).then(|| any[env.below(any.len() as u32) as usize])
                });
            let Some(at) = at else { continue };
            let Some(cell) = old.map(|(_, c)| c).or_else(|| env.cell(j.day, copy)) else {
                if n == 0 {
                    // No cell for this day: nothing to do.
                    return Some(Outcome::Kept);
                }
                continue;
            };
            let (slot, o) = &mut open[at];
            if j.task == Task::Long && o.whole && o.record.contains(&cell) {
                // It lies there as it should; only its slot is taken.
                fine.push(*slot);
                continue;
            }
            if !o.record.contains(&cell) {
                let i = o
                    .record
                    .cells
                    .iter()
                    .position(Cell::is_empty)
                    .unwrap_or_else(|| {
                        // nobody's cell but ours is known: a random one goes
                        let others: Vec<usize> = (0..o.record.cells.len())
                            .filter(|i| !own.contains(&o.record.cells[*i]))
                            .collect();
                        others[env.below(others.len() as u32) as usize]
                    });
                o.record.cells[i] = cell.clone();
            }
            put.push((copy, *slot, cell));
        }
        if put.is_empty() {
            if self.places.contains_key(&(j.day, copies[0])) {
                // The first copy lies well, the second found no room.
                return Some(Outcome::Kept);
            }
            // Every slot read is held by somebody who cannot be outdone.
            for s in slots {
                j.tried |= 1 << s;
            }
            return self.next_round(j, now, env);
        }
        let mut waiting = Vec::new();
        for (copy, slot, cell) in &put {
            if self.places.get(&(j.day, *copy)) != Some(&(*slot, cell.clone())) {
                self.places.insert((j.day, *copy), (*slot, cell.clone()));
                env.out(KeeperOut::Placed(Place {
                    day: j.day,
                    copy: *copy,
                    slot: *slot,
                    cell: cell.clone(),
                }));
            }
            if let Some((_, o)) = open.iter().find(|(s, _)| s == slot) {
                waiting.push(self.put(j, *slot, o, now, env));
            }
        }
        j.phase = Phase::Put {
            waiting,
            sent: 0,
            until: now + ANSWER_MS,
        };
        None
    }

    /// Another look, at slots not tried yet and at those where a copy lies;
    /// or the end.
    fn next_round(&self, j: &mut Job, now: u64, env: &mut dyn KeeperEnv) -> Option<Outcome> {
        j.round += 1;
        let own = self.own_slots(j.day, j.task);
        let slots = self.with_random(own.clone(), j.tried, env);
        if j.round >= MAX_ROUNDS || slots.len() == own.len() {
            return Some(if own.is_empty() {
                Outcome::Refused
            } else {
                Outcome::Kept
            });
        }
        self.look(j, slots, now, env);
        None
    }

    /// What was read back.
    fn checked(
        &mut self,
        j: &mut Job,
        slots: &[u8],
        seen: &[Seen],
        now: u64,
        env: &mut dyn KeeperEnv,
    ) -> Option<Outcome> {
        if !seen.iter().any(|s| s.answered) {
            return Some(Seen::unreached(seen));
        }
        let mut again = false;
        // Every slot that answered holds nothing at all: floodfills that do
        // not keep such a record, not a neighbour who took the place.
        let mut nothing = true;
        for copy in j.task.copies() {
            let Some((slot, cell)) = self.places.get(&(j.day, copy)).cloned() else {
                // The second copy found no room, or was lost before.
                again |= copy == j.task.copies()[0];
                continue;
            };
            let Some(x) = slots.iter().position(|s| *s == slot).map(|i| &seen[i]) else {
                continue;
            };
            if !x.answered {
                continue;
            }
            nothing &= x.copies.is_empty();
            if !x.holds(&cell) {
                // Taken by somebody, lost with its floodfills, or never kept.
                self.places.remove(&(j.day, copy));
                env.out(KeeperOut::Gone { day: j.day, copy });
                j.tried |= 1 << slot;
                again = true;
            } else if Self::open(j, x, now).is_some_and(|o| !o.whole || !o.record.contains(&cell)) {
                // Some floodfills hold another record, as new or newer,
                // without it: merged again.
                again = true;
            }
        }
        if !again {
            return Some(Outcome::Kept);
        }
        if nothing {
            // Two such rounds are enough to know.
            j.round += 1;
        }
        self.next_round(j, now, env)
    }

    /// Takes the request's cells out of the slots just read.
    fn wipe_slots(
        &mut self,
        j: &mut Job,
        slots: &[u8],
        seen: &[Seen],
        now: u64,
        env: &mut dyn KeeperEnv,
    ) -> Option<Outcome> {
        if !seen.iter().any(|s| s.answered) {
            // The cells stay on record: wiped at the next start.
            return Some(Seen::unreached(seen));
        }
        let own: Vec<Cell> = j
            .task
            .copies()
            .iter()
            .filter_map(|c| self.places.get(&(j.day, *c)).map(|(_, c)| c.clone()))
            .collect();
        let mut waiting = Vec::new();
        for (slot, x) in slots.iter().zip(seen) {
            let Some(mut o) = Self::open(j, x, now) else {
                continue;
            };
            // Gone from the newest record is gone: whoever writes next
            // starts from it. A copy left on a floodfill the wipe did not
            // reach goes with the next record.
            let newest = o.record.cells.iter().any(|c| own.contains(c));
            if !newest && (j.round > 0 || !own.iter().any(|c| x.holds(c))) {
                continue;
            }
            for c in &mut o.record.cells {
                if own.contains(c) {
                    *c = Cell::empty();
                }
            }
            if j.round < MAX_ROUNDS {
                waiting.push(self.put(j, *slot, &o, now, env));
            }
        }
        if waiting.is_empty() {
            self.drop_places(j, env);
            return Some(Outcome::Kept);
        }
        j.phase = Phase::Put {
            waiting,
            sent: 0,
            until: now + ANSWER_MS,
        };
        None
    }
}

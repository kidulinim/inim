//! Planes of two contacts over a model of a path through tunnels, in time
//! that is only counted.
//!
//! The path is that of docs/plans/e13-plan.md §2: a datagram is one tunnel
//! message up to 777 bytes and one more for every further 996 (E-10). Each
//! message can be lost in the outbound and in the inbound tunnel, and one lost
//! message loses the datagram. A bottleneck passes `rate` bytes per second and
//! has room for some seconds; what finds no room is lost. The delay has a
//! fixed part and one that wanders. Now and then one datagram is held back and
//! the next ones pass it.

#![allow(dead_code)]

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use inim_stream::{
    Budget, End, Event, Places, Plane, PublicKey, Read, Settings, Stream, StreamKey,
};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

pub const GUEST: usize = 0;
pub const HOST: usize = 1;

pub const fn s(n: u64) -> Duration {
    Duration::from_secs(n)
}

#[derive(Clone, Copy, Debug)]
pub struct Path {
    pub name: &'static str,
    /// Round trip without waiting, and how far one way wanders, in seconds.
    pub trip: f64,
    pub wander: f64,
    /// How often a datagram is held back.
    pub held: f64,
    /// Bytes per second of tunnel messages, and seconds of room before them.
    pub rate: f64,
    pub room: f64,
    /// Loss of a tunnel message in one tunnel.
    pub loss: f64,
}

const fn path(name: &'static str, n: [f64; 6]) -> Path {
    Path {
        name,
        trip: n[0],
        wander: n[1],
        held: n[2],
        rate: n[3],
        room: n[4],
        loss: n[5],
    }
}

pub const GOOD: Path = path("good", [0.6, 0.05, 0.01, 500e3, 1.0, 0.001]);
pub const USUAL: Path = path("usual", [1.5, 0.2, 0.02, 200e3, 1.5, 0.005]);
pub const BAD: Path = path("bad", [3.0, 0.6, 0.03, 60e3, 3.0, 0.02]);
pub const SLOW: Path = path("slow", [1.5, 0.2, 0.02, 25e3, 12.0, 0.005]);
/// Nothing is lost and nothing wanders: for rules, not for speeds.
pub const CLEAN: Path = path("clean", [1.0, 0.0, 0.0, 1e6, 60.0, 0.0]);

fn messages(size: usize) -> u32 {
    let more = size.saturating_sub(777).div_ceil(996);
    u32::try_from(more).expect("a datagram") + 1
}

#[derive(Default)]
struct Wire {
    free: f64,
    last: f64,
    off: f64,
    off_at: f64,
    /// Sent, lost to chance or an outage, lost for want of room.
    sent: u64,
    lost: u64,
    dropped: u64,
    /// The longest wait so far.
    wait: f64,
}

impl Wire {
    fn carry(
        &mut self,
        p: &Path,
        rng: &mut StdRng,
        now: f64,
        size: usize,
        dead: bool,
    ) -> Option<f64> {
        let n = messages(size);
        self.sent += 1;
        let start = self.free.max(now);
        if start - now > p.room {
            self.dropped += 1;
            return None;
        }
        self.wait = self.wait.max(start - now);
        self.free = start + f64::from(n) * 1024.0 / p.rate;
        if dead || (0..2 * n).any(|_| rng.random::<f64>() < p.loss) {
            self.lost += 1;
            return None;
        }
        // a random walk that is drawn back, with a time constant of 3 s
        let a = (-(self.free - self.off_at) / 3.0).exp();
        let r = (-2.0 * (1.0 - rng.random::<f64>()).ln()).sqrt();
        let g = r * (std::f64::consts::TAU * rng.random::<f64>()).cos();
        self.off = self.off * a + p.wander * (1.0 - a * a).sqrt() * g;
        self.off_at = self.free;
        let t = self.free + (p.trip / 2.0 + self.off).max(0.05);
        let t = t.max(self.last + 1e-6);
        if rng.random::<f64>() < p.held {
            return Some(t + 0.1 + 0.3 * rng.random::<f64>());
        }
        self.last = t;
        Some(t)
    }
}

/// One node's side of a contact.
pub struct Side {
    pub plane: Plane,
    key: StreamKey,
    peer: PublicKey,
    lane: Arc<Budget>,
    /// What is still to be written on a stream; its end follows. The bytes are
    /// [`pattern`], and the other side looks whether they are.
    pub sources: BTreeMap<Stream, usize>,
    written: BTreeMap<Stream, usize>,
    /// Bytes read, and how it ended.
    pub sinks: BTreeMap<Stream, (usize, Option<Read>)>,
    /// Streams the contact has opened and nobody has taken yet.
    pub opened: Vec<Stream>,
    pub events: Vec<(Duration, Event)>,
    /// Whether the bytes read are to be [`pattern`].
    pub patterned: bool,
    bytes: Vec<u8>,
    /// Datagrams out, bytes out, datagrams in.
    pub out: u64,
    pub out_bytes: u64,
    pub got: u64,
}

impl Side {
    pub fn ends(&self) -> Vec<End> {
        self.events
            .iter()
            .filter_map(|(_, e)| match e {
                Event::Ended { end, .. } => Some(*end),
                _ => None,
            })
            .collect()
    }

    pub fn read(&self, s: Stream) -> usize {
        self.sinks.get(&s).map_or(0, |x| x.0)
    }
}

type InFlight = Reverse<(Duration, u64, usize, usize, Vec<u8>)>;

pub struct World {
    t0: Instant,
    pub now: Duration,
    pub path: Path,
    rng: StdRng,
    /// Every pair is a guest and the one host, who has one lane for all.
    pub pairs: Vec<[Side; 2]>,
    settings: Settings,
    wires: [Wire; 2],
    air: BinaryHeap<InFlight>,
    seq: u64,
    /// While it lasts nothing arrives, in either direction.
    pub outage: Option<(Duration, Duration)>,
    /// What happens to a datagram on its way (pair, side that sent it).
    pub meddle: Option<Meddle>,
}

pub type Meddle = Box<dyn FnMut(&mut StdRng, usize, usize, Vec<u8>) -> Vec<Vec<u8>>>;

const PIECE: usize = 16 << 10;

/// What a source writes at this place of a stream.
pub fn pattern(at: usize) -> u8 {
    u8::try_from(at % 251).expect("less than 251")
}

pub fn key(n: u8) -> StreamKey {
    StreamKey::from_seed([n; 32]).expect("key")
}

impl World {
    pub fn new(path: Path, seed: u64) -> World {
        World::with(path, seed, 1, Settings::default())
    }

    pub fn with(path: Path, seed: u64, contacts: u8, settings: Settings) -> World {
        let t0 = Instant::now();
        let lane = Budget::new(384 << 10);
        let mut w = World {
            t0,
            now: Duration::ZERO,
            path,
            rng: StdRng::seed_from_u64(seed),
            pairs: Vec::new(),
            settings,
            wires: [Wire::default(), Wire::default()],
            air: BinaryHeap::new(),
            seq: 0,
            outage: None,
            meddle: None,
        };
        for n in 0..contacts {
            let (g, h) = (key(100 + n), key(200 + n));
            let (gp, hp) = (g.public(), h.public());
            let own = Budget::new(384 << 10);
            w.pairs
                .push([w.side(g, hp, own), w.side(h, gp, lane.clone())]);
        }
        w
    }

    pub fn side(&self, key: StreamKey, peer: PublicKey, lane: Arc<Budget>) -> Side {
        Side {
            plane: Plane::new(
                &key,
                &peer,
                self.settings.clone(),
                lane.clone(),
                Places::new(16),
                self.at(self.now),
            )
            .expect("plane"),
            key,
            peer,
            lane,
            sources: BTreeMap::new(),
            written: BTreeMap::new(),
            sinks: BTreeMap::new(),
            opened: Vec::new(),
            events: Vec::new(),
            patterned: false,
            bytes: (0..PIECE + 251).map(pattern).collect(),
            out: 0,
            out_bytes: 0,
            got: 0,
        }
    }

    /// The node starts anew: the same keys, and nothing else.
    pub fn restart(&mut self, pair: usize, side: usize) {
        let old = &self.pairs[pair][side];
        let new = self.side(old.key.clone(), old.peer, old.lane.clone());
        self.pairs[pair][side] = new;
    }

    pub fn at(&self, t: Duration) -> Instant {
        self.t0 + t
    }

    /// Time as a plane sees it.
    pub fn clock(&self) -> Instant {
        self.at(self.now)
    }

    pub fn plane(&mut self, side: usize) -> &mut Plane {
        &mut self.pairs[0][side].plane
    }

    /// Lost for want of room, and sent, by the host.
    pub fn dropped(&self) -> (u64, u64) {
        (self.wires[HOST].dropped, self.wires[HOST].sent)
    }

    /// Seconds a datagram of the host given now would wait at the bottleneck.
    pub fn waiting(&self) -> f64 {
        (self.wires[HOST].free - self.now.as_secs_f64()).max(0.0)
    }

    fn send(&mut self, pair: usize, side: usize, datagram: Vec<u8>) {
        let all = match &mut self.meddle {
            Some(f) => f(&mut self.rng, pair, side, datagram),
            None => vec![datagram],
        };
        for d in all {
            let dead = self
                .outage
                .is_some_and(|(a, b)| self.now >= a && self.now < b);
            let now = self.now.as_secs_f64();
            let wire = &mut self.wires[side];
            if let Some(t) = wire.carry(&self.path, &mut self.rng, now, d.len(), dead) {
                self.seq += 1;
                let t = Duration::from_secs_f64(t);
                self.air.push(Reverse((t, self.seq, pair, 1 - side, d)));
            }
        }
    }

    /// Lets every plane say and do what it has to.
    pub fn settle(&mut self) {
        let now = self.clock();
        for p in 0..self.pairs.len() {
            for side in [GUEST, HOST] {
                loop {
                    let mut out = vec![];
                    let me = &mut self.pairs[p][side];
                    let mut busy = me.work(now, self.now);
                    while let Some(d) = me.plane.transmit(now) {
                        assert!(d.len() <= 1773, "a datagram of {} bytes", d.len());
                        me.out += 1;
                        me.out_bytes += d.len() as u64;
                        out.push(d);
                        busy = true;
                    }
                    for d in out {
                        self.send(p, side, d);
                    }
                    if !busy {
                        break;
                    }
                }
            }
        }
    }

    /// To the next thing that happens, or to `until`.
    pub fn step(&mut self, until: Duration) {
        self.settle();
        let mut next = until;
        if let Some(Reverse((t, ..))) = self.air.peek() {
            next = next.min(*t);
        }
        for side in self.pairs.iter_mut().flatten() {
            if let Some(t) = side.plane.timeout() {
                next = next.min(t.saturating_duration_since(self.t0));
            }
        }
        self.now = self.now.max(next);
        let now = self.clock();
        while self
            .air
            .peek()
            .is_some_and(|Reverse((t, ..))| *t <= self.now)
        {
            let Reverse((_, _, pair, to, d)) = self.air.pop().expect("peeked");
            self.pairs[pair][to].got += 1;
            self.pairs[pair][to].plane.receive(now, &d);
        }
        for side in self.pairs.iter_mut().flatten() {
            if side.plane.timeout().is_some_and(|t| t <= now) {
                side.plane.on_timeout(now);
            }
        }
        self.settle();
    }

    pub fn run(&mut self, until: Duration) {
        while self.now < until {
            self.step(until);
        }
    }

    /// Until `done` says so; false when it has not by then.
    pub fn run_until(&mut self, until: Duration, mut done: impl FnMut(&mut World) -> bool) -> bool {
        self.settle();
        while !done(self) {
            if self.now >= until {
                return false;
            }
            self.step(until);
        }
        true
    }

    /// The guest connects.
    pub fn connect(&mut self, pair: usize) {
        let now = self.clock();
        let side = &mut self.pairs[pair][GUEST];
        side.plane.connect(now).expect("places");
        let until = self.now + s(120);
        assert!(
            self.run_until(until, |w| {
                let now = w.clock();
                w.pairs[pair].iter().all(|x| x.plane.connected(now))
            }),
            "no connection on the {} path: {:?}",
            self.path.name,
            self.pairs[pair][GUEST].ends(),
        );
    }

    /// The guest opens a stream with a request, and the host has it.
    pub fn request(&mut self, pair: usize) -> Stream {
        let now = self.clock();
        let side = &mut self.pairs[pair][GUEST];
        let id = side.plane.open(now).expect("a stream");
        assert_eq!(side.plane.write(id, b"request"), Ok(7));
        side.sinks.insert(id, (0, None));
        let until = self.now + s(120);
        assert!(self.run_until(until, |w| {
            let h = &mut w.pairs[pair][HOST];
            h.opened.contains(&id_of(h, id)) && h.read(id_of(h, id)) == 7
        }));
        self.pairs[pair][HOST].opened.clear();
        id
    }

    /// The host answers a request with so many bytes.
    pub fn serve(&mut self, pair: usize, stream: Stream, bytes: usize) {
        let host = &mut self.pairs[pair][HOST];
        let id = id_of(host, stream);
        host.sources.insert(id, bytes);
    }

    /// The stream at the host that the guest calls `stream`.
    pub fn theirs(&self, pair: usize, stream: Stream) -> Stream {
        id_of(&self.pairs[pair][HOST], stream)
    }
}

/// Both sides have the same number for a stream and their own for the
/// connection; in the tests there is one stream of a number at the host.
fn id_of(side: &Side, stream: Stream) -> Stream {
    let number = |s: &Stream| format!("{s:?}").split('/').nth(1).map(str::to_owned);
    side.sinks
        .keys()
        .rfind(|x| number(x) == number(&stream))
        .copied()
        .unwrap_or(stream)
}

impl Side {
    fn work(&mut self, now: Instant, t: Duration) -> bool {
        let mut busy = false;
        while let Some(e) = self.plane.poll() {
            busy = true;
            if let Event::Opened(id) = e {
                self.opened.push(id);
                self.sinks.insert(id, (0, None));
            }
            self.events.push((t, e));
        }
        for (id, (n, end)) in &mut self.sinks {
            while end.is_none() {
                match self.plane.read(now, *id, usize::MAX) {
                    Ok(Read::Bytes(b)) => {
                        if self.patterned {
                            let same = b.iter().enumerate().all(|(i, x)| *x == pattern(*n + i));
                            assert!(same, "other bytes at {n} of {id:?}");
                        }
                        *n += b.len();
                        busy = true;
                    }
                    Ok(Read::Nothing) | Err(_) => break,
                    Ok(e) => {
                        *end = Some(e);
                        busy = true;
                    }
                }
            }
        }
        self.sources.retain(|id, left| {
            let at = self.written.entry(*id).or_default();
            while *left > 0 {
                let n = (*left).min(PIECE);
                let from = *at % 251;
                match self.plane.write(*id, &self.bytes[from..from + n]) {
                    Ok(0) => return true,
                    Ok(n) => {
                        *left -= n;
                        *at += n;
                        busy = true;
                    }
                    Err(_) => return false,
                }
            }
            let _ = self.plane.finish_writing(*id);
            busy = true;
            false
        });
        busy
    }
}

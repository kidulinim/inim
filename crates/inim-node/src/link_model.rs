//! Row PC2 (`docs/plans/p5-test-matrix.md`): how the frame layer does on a
//! model of an I2P path, a [`Link`] at one end and [`Answers`] at the other.
//! No engine and no database: only the pace.
//!
//! The model: each direction takes half the round trip, times a factor of
//! its own for every ten minutes (another tunnel), plus jitter and now and
//! then a jump of up to twice that; a datagram is lost by itself with a
//! given chance; one tunnel in ten is dead for up to its first 40 s; 40 kB a
//! second go through, more than 8 s of waiting are thrown away.

use std::collections::btree_map::Entry;

use super::*;
use inim_wire::Frame;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x1234_5678_9abc_def1)
    }

    /// 0 … 1 (splitmix64).
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn normal(&mut self) -> f64 {
        let (a, b) = (self.unit().max(1e-12), self.unit());
        (-2.0 * a.ln()).sqrt() * (2.0 * std::f64::consts::PI * b).cos()
    }

    fn exp(&mut self, mean: f64) -> f64 {
        -mean * self.unit().max(1e-12).ln()
    }
}

const TUNNEL_MS: u64 = 600_000;
const BYTES_PER_MS: f64 = 40.0;

/// One direction.
#[derive(Default)]
struct Way {
    takes: f64,
    until: u64,
    dead_until: u64,
    busy: f64,
}

impl Way {
    /// When a datagram that leaves now arrives, if it does.
    fn send(&mut self, now: u64, len: usize, rtt: f64, loss: f64, r: &mut Rng) -> Option<u64> {
        if now >= self.until {
            let left = if self.until == 0 { r.unit() } else { 1.0 };
            self.takes = (rtt / 2.0) * (0.4 * r.normal()).exp();
            self.until = now + (left * TUNNEL_MS as f64) as u64 + 1;
            self.dead_until = if r.unit() < 0.1 {
                now + (r.unit() * 40_000.0) as u64
            } else {
                0
            };
        }
        let wire = ((len + 200) as f64 / 960.0).ceil() * 1024.0;
        let start = self.busy.max(now as f64);
        if start - now as f64 > 8_000.0 {
            return None;
        }
        self.busy = start + wire / BYTES_PER_MS;
        if now < self.dead_until || r.unit() < loss {
            return None;
        }
        let jump = if r.unit() < 0.02 {
            r.unit() * 2.0 * self.takes
        } else {
            0.0
        };
        Some((self.busy + self.takes + r.exp(0.1 * self.takes) + jump) as u64 + 1)
    }
}

enum Ev {
    Write(usize),
    /// Frame, unit, units.
    Arrives([u8; 16], u16, u16),
    Answer(AckEntry),
    /// An `ACK` may leave.
    Gap,
    Ack(Vec<AckEntry>),
    Tick,
}

/// What came of the messages of one run.
#[derive(Default)]
struct Out {
    datagrams: usize,
    acks: usize,
    /// For each: written to read by the peer, in seconds.
    there: Vec<f64>,
    /// When the last one was known to be there.
    end: f64,
}

/// `writes`: when, and how long. The peer takes 20 ms for a message.
fn run(rtt: f64, loss: f64, writes: &[(u64, usize)], seed: u64) -> Out {
    let peer: Npub = [3; 32];
    let mut r = Rng::new(seed);
    let (mut to, mut from) = (Way::default(), Way::default());
    let (mut l, mut answers) = (Link::default(), Answers::default());
    let mut q: BTreeMap<(u64, u64), Ev> = BTreeMap::new();
    let mut n = 0u64;
    let mut put = |q: &mut BTreeMap<(u64, u64), Ev>, t: u64, e: Ev| {
        n += 1;
        q.insert((t, n), e);
    };
    let id = |i: usize| -> [u8; 16] {
        let mut f = [0u8; 16];
        f[..8].copy_from_slice(&(seed + 1).to_be_bytes());
        f[8..].copy_from_slice(&(i as u64).to_be_bytes());
        f
    };
    for (i, (t, _)) in writes.iter().enumerate() {
        put(&mut q, *t, Ev::Write(i));
    }
    let mut out = Out::default();
    let mut have: BTreeMap<[u8; 16], BTreeSet<u16>> = BTreeMap::new();
    let mut done: BTreeMap<[u8; 16], u64> = BTreeMap::new();
    let mut known: BTreeSet<[u8; 16]> = BTreeSet::new();
    let mut busy = 0u64;
    let mut next_tick = u64::MAX;
    l.heard(&peer, 0);
    while let Some(((now, _), e)) = q.pop_first() {
        assert!(now < 12 * 3_600_000, "{} known", known.len());
        match e {
            Ev::Write(i) => l
                .enqueue_in(
                    peer,
                    FrameType::Event,
                    id(i),
                    &vec![7u8; writes[i].1],
                    What::KpFetch,
                    Some(Order {
                        group: vec![1],
                        no: i as u64,
                        epoch: 1,
                        app: true,
                        way: false,
                    }),
                )
                .expect("enqueue"),
            Ev::Arrives(f, i, of) => {
                let mut e = AckEntry {
                    id: f,
                    level: AckLevel::Delivered,
                    frags: None,
                };
                if let Entry::Vacant(there) = done.entry(f) {
                    let h = have.entry(f).or_default();
                    h.insert(i);
                    if h.len() == usize::from(of) {
                        busy = busy.max(now) + 20;
                        there.insert(busy);
                    } else {
                        e.level = AckLevel::Received;
                        e.frags = Some(h.iter().copied().collect());
                    }
                }
                put(&mut q, busy.max(now), Ev::Answer(e));
                continue;
            }
            Ev::Answer(_) | Ev::Gap => {
                if let Ev::Answer(e) = e {
                    answers.owe(e, None);
                }
                for (es, _) in answers.take(now) {
                    out.acks += 1;
                    if let Some(t) = from.send(now, 150 + 24 * es.len(), rtt, loss, &mut r) {
                        put(&mut q, t, Ev::Ack(es));
                    }
                }
                if let Some(t) = answers.due() {
                    put(&mut q, t.max(now + 1), Ev::Gap);
                }
                continue;
            }
            Ev::Ack(es) => {
                l.heard(&peer, now);
                for (k, e) in es.iter().enumerate() {
                    if e.level == AckLevel::Delivered {
                        known.insert(e.id);
                    }
                    l.on_ack(&peer, e, k == 0, now);
                }
            }
            Ev::Tick => next_tick = u64::MAX,
        }
        if known.len() == writes.len() {
            out.end = now as f64 / 1000.0;
            break;
        }
        for (p, f) in l.due(now) {
            l.retry(&p, &f, now);
        }
        for (p, f, _) in l.take_wanted() {
            let i = u64::from_be_bytes(f[8..].try_into().expect("8")) as usize;
            l.supply(&p, FrameType::Event, f, &vec![7u8; writes[i].1])
                .expect("supply");
        }
        let mut units = Vec::new();
        l.pump(now, usize::MAX, &mut units);
        for u in units {
            out.datagrams += 1;
            let f = Frame::decode(&u.bytes).expect("frame");
            let (i, of) = f.frag.unwrap_or((0, 1));
            if let Some(t) = to.send(now, u.bytes.len(), rtt, loss, &mut r) {
                put(&mut q, t, Ev::Arrives(f.id, i, of));
            }
        }
        if let Some(w) = l.next_wake() {
            let w = w.max(now + 1);
            if w < next_tick {
                next_tick = w;
                put(&mut q, w, Ev::Tick);
            }
        }
    }
    for (i, (t, _)) in writes.iter().enumerate() {
        out.there
            .push((done.get(&id(i)).expect("there") - t) as f64 / 1000.0);
    }
    out
}

/// Of `runs` runs: datagrams and `ACK`s a message, seconds to the peer
/// (half of them, 95 of 100), seconds until all are known to be there (half
/// of the runs).
struct Sum {
    datagrams: f64,
    acks: f64,
    half: f64,
    most: f64,
    end: f64,
}

fn sum(
    what: &str,
    rtt_s: f64,
    loss: f64,
    runs: u64,
    writes: &dyn Fn(&mut Rng) -> Vec<(u64, usize)>,
) -> Sum {
    let (mut datagrams, mut acks, mut messages) = (0, 0, 0);
    let (mut there, mut ends) = (Vec::new(), Vec::new());
    for seed in 0..runs {
        let w = writes(&mut Rng::new(seed + 77));
        let o = run(rtt_s * 1000.0, loss, &w, seed);
        datagrams += o.datagrams;
        acks += o.acks;
        messages += w.len();
        there.extend(o.there);
        ends.push(o.end);
    }
    let of = |v: &mut Vec<f64>, share: f64| {
        v.sort_by(f64::total_cmp);
        v[((v.len() - 1) as f64 * share) as usize]
    };
    let s = Sum {
        datagrams: datagrams as f64 / messages as f64,
        acks: acks as f64 / messages as f64,
        half: of(&mut there, 0.5),
        most: of(&mut there, 0.95),
        end: of(&mut ends, 0.5),
    };
    println!(
        "PC2 {what}, round trip {rtt_s} s, loss {:.0} %: {:.2} datagrams and {:.2} ACKs a \
         message; at the peer after {:.1} s, 95 of 100 after {:.1} s; all known after {:.0} s",
        loss * 100.0,
        s.datagrams,
        s.acks,
        s.half,
        s.most,
        s.end
    );
    s
}

/// A text a minute for an hour.
fn talk(r: &mut Rng) -> Vec<(u64, usize)> {
    let mut t = 0;
    (0..60)
        .map(|_| {
            t += r.exp(60_000.0) as u64;
            (t, 500)
        })
        .collect()
}

/// PC2: a talk costs hardly more than one datagram a text, whatever the
/// round trip, and a lost one is there within a few round trips; what waited
/// for a contact and a long message go through as fast as the way allows.
#[test]
fn pc2_the_pace_over_a_model_of_i2p() {
    for rtt in [0.5, 1.5, 3.0, 6.0, 12.0] {
        let talk0 = sum("talk", rtt, 0.0, 20, &talk);
        let talk1 = sum("talk", rtt, 0.1, 20, &talk);
        let all0 = sum("1 000 waiting", rtt, 0.0, 3, &|_| vec![(0, 500); 1_000]);
        let all1 = sum("1 000 waiting", rtt, 0.1, 3, &|_| vec![(0, 500); 1_000]);
        let file0 = sum("200 kB", rtt, 0.0, 20, &|_| vec![(0, 200_000)]);
        let file1 = sum("200 kB", rtt, 0.1, 20, &|_| vec![(0, 200_000)]);
        let at_most = |what: &str, is: f64, most: f64| {
            assert!(
                is <= most,
                "{what}, round trip {rtt} s: {is:.2} > {most:.2}"
            );
        };
        at_most("talk: datagrams", talk0.datagrams, 1.2);
        at_most("talk: there", talk0.half, 0.75 * rtt);
        at_most("talk: 95 of 100", talk0.most, 1.0 + 2.0 * rtt);
        at_most("talk, loss: datagrams", talk1.datagrams, 1.45);
        at_most("talk, loss: 95 of 100", talk1.most, 2.0 + 4.0 * rtt);
        at_most("waiting: datagrams", all0.datagrams, 1.3);
        at_most("waiting: ACKs", all0.acks, 0.7);
        at_most("waiting: all", all0.end, 30.0 + 40.0 * rtt);
        at_most("waiting, loss: datagrams", all1.datagrams, 1.35);
        at_most("waiting, loss: all", all1.end, 30.0 + 80.0 * rtt);
        at_most("200 kB: all", file0.end, 8.0 + 3.0 * rtt);
        at_most("200 kB, loss: all", file1.end, 12.0 + 5.0 * rtt);
    }
}

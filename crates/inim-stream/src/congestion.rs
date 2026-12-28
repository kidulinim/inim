//! How much may be on the way to one contact: a window for a path through
//! tunnels.
//!
//! What such a path does and a wire does not: it loses packets without being
//! full, so a loss says little about its speed; it has one bottleneck of 25 to
//! 500 KB/s with seconds of room before it, so whoever sends until something is
//! lost fills those seconds, and the messages of the same contact wait behind;
//! and it becomes another path every ten minutes, when tunnels are built anew.
//!
//! [`Rounds`] therefore looks at arrivals and not at losses, as BBR does: per
//! round trip, how many bytes arrived in which time, and how long the way took.
//! The window is a little more than the product of the best recent speed and
//! the shortest recent round trip. Both are *recent*. In the library's BBR
//! (0.11.19 and the main branch of 2026-12) neither is: its bandwidth is a
//! maximum that is only ever replaced by a larger one, and its round trip is
//! the smallest of the connection's life (quinn issue #3017). On a slow path it
//! ends at the ceiling of [`crate::Settings::flight`] and stays there: 7 to 10 s
//! of queue on a model where this one leaves less than 2 s, at the same speed.
//!
//! The other two stay selectable until E-13 has compared them on the network.

use std::any::Any;
use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::time::Instant;

use quinn_proto::RttEstimator;
use quinn_proto::congestion::{BbrConfig, Controller, ControllerFactory, CubicConfig};

/// Which congestion control a plane uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Congestion {
    /// This crate's own, see the module.
    #[default]
    Rounds,
    Bbr,
    Cubic,
}

impl Congestion {
    /// `first`: the window of a new connection in bytes.
    pub(crate) fn factory(self, first: u64) -> Arc<dyn ControllerFactory + Send + Sync> {
        match self {
            Congestion::Rounds => Arc::new(RoundsConfig { first }),
            Congestion::Bbr => {
                let mut c = BbrConfig::default();
                c.initial_window(first);
                Arc::new(c)
            }
            Congestion::Cubic => {
                let mut c = CubicConfig::default();
                c.initial_window(first);
                Arc::new(c)
            }
        }
    }
}

/// The speed is the best of so many rounds, the round trip the shortest of so
/// many. A round is one round trip, so a path that has become slower is known
/// after 8 of them and one that has become longer after 16.
const SPEEDS: usize = 8;
const TRIPS: usize = 16;
/// The window in products of speed and round trip: what arrives late, or in
/// lumps, must not stop the sending.
const GAIN: f64 = 1.6;
/// Every so many rounds the window is smaller than the product, so that what
/// waits in the path runs off and the round trip without it is seen.
const DRAIN: f64 = 0.75;
const DRAIN_EVERY: u32 = 8;
/// Never less than this many packets, and always so many on top.
const LEAST: u64 = 8;
const SPARE: u64 = 3;
/// The start, where the window doubles every round, ends when two rounds have
/// not brought a quarter more, when more than a quarter was lost, or when
/// packets wait: so many in a row took so many times the shortest round trip.
/// That is not left to the end of the round, for a round is as long as the
/// queue, and what is seen a little too late in one round is 10 s of queue
/// after the next.
const START_GROWTH: f64 = 1.25;
const START_LOST: f64 = 0.25;
const START_WAIT: f64 = 1.75;
const START_LATE: u32 = 8;

struct RoundsConfig {
    first: u64,
}

impl ControllerFactory for RoundsConfig {
    fn build(self: Arc<Self>, _now: Instant, mtu: u16) -> Box<dyn Controller> {
        Box::new(Rounds::new(self.first, mtu.into()))
    }
}

/// What was counted since the round began.
#[derive(Debug, Clone, Copy)]
struct Round {
    began: Instant,
    /// A packet sent since then has arrived, so it was one round trip.
    whole: bool,
    arrived: u64,
    lost: u64,
    /// Sum and number of the round trips.
    trips: f64,
    packets: u32,
    /// There was less to send than would have been allowed: its speed says
    /// what was asked for and not what the path can do.
    idle: bool,
}

#[derive(Clone)]
struct Rounds {
    first: u64,
    mtu: u64,
    window: u64,
    round: Option<Round>,
    /// Bytes per second, and seconds, of the last rounds.
    speeds: VecDeque<f64>,
    trips: VecDeque<f64>,
    /// While the window doubles: the best speed so far and how many rounds in
    /// a row have not been clearly better.
    start: Option<(f64, u32)>,
    /// Packets in a row that have waited, see [`START_LATE`].
    late: u32,
    count: u32,
}

impl fmt::Debug for Rounds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Rounds({} B, {:.0} B/s, {:.3} s)",
            self.window,
            self.speed(),
            self.trip()
        )
    }
}

fn keep(v: &mut VecDeque<f64>, x: f64, n: usize) {
    if v.len() >= n {
        v.pop_front();
    }
    v.push_back(x);
}

impl Rounds {
    fn new(first: u64, mtu: u64) -> Rounds {
        Rounds {
            first,
            mtu,
            window: first,
            round: None,
            speeds: VecDeque::with_capacity(SPEEDS),
            trips: VecDeque::with_capacity(TRIPS),
            start: Some((0.0, 0)),
            late: 0,
            count: 0,
        }
    }

    fn speed(&self) -> f64 {
        self.speeds.iter().copied().fold(0.0, f64::max)
    }

    fn trip(&self) -> f64 {
        self.trips.iter().copied().fold(f64::INFINITY, f64::min)
    }

    fn begin(&mut self, now: Instant) {
        self.round = Some(Round {
            began: now,
            whole: false,
            arrived: 0,
            lost: 0,
            trips: 0.0,
            packets: 0,
            idle: false,
        });
    }

    /// A packet sent at `sent` has arrived; `idle`: there was no more to send.
    fn arrived(&mut self, now: Instant, sent: Instant, bytes: u64, idle: bool) {
        let trip = (now - sent).as_secs_f64();
        self.late = if trip > START_WAIT * self.trip() {
            self.late + 1
        } else {
            0
        };
        if let Some(r) = &mut self.round {
            if r.packets == 0 {
                r.began = r.began.max(sent); // a pause is no part of a round
            }
            r.arrived += bytes;
            r.trips += trip;
            r.packets += 1;
            r.whole |= sent >= r.began;
            r.idle |= idle;
        }
        if self.start.is_some() && !idle {
            self.window += bytes;
        }
    }

    #[allow(clippy::cast_precision_loss)] // of bytes in a round trip
    fn end(&mut self, now: Instant, r: &Round, waits: bool) {
        let secs = (now - r.began).as_secs_f64().max(1e-3);
        let speed = r.arrived as f64 / secs;
        let trip = r.trips / f64::from(r.packets);
        let lost = r.lost as f64 / (r.lost + r.arrived).max(1) as f64;
        keep(&mut self.trips, trip, TRIPS);
        if !r.idle || speed > self.speed() {
            keep(&mut self.speeds, speed, SPEEDS);
        }
        if let Some((best, flat)) = self.start
            && (waits || !r.idle)
        {
            let flat = if speed >= START_GROWTH * best {
                0
            } else {
                flat + 1
            };
            self.start = Some((best.max(speed), flat));
            if flat >= 2 || lost > START_LOST || waits {
                self.start = None;
                self.count = 0;
            }
        }
        if self.start.is_none() {
            self.count += 1;
            let gain = if self.count.is_multiple_of(DRAIN_EVERY) {
                DRAIN
            } else {
                GAIN
            };
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let product = (gain * self.speed() * self.trip()) as u64;
            self.window = (product + SPARE * self.mtu).max(LEAST * self.mtu);
        }
    }
}

impl Controller for Rounds {
    fn on_sent(&mut self, now: Instant, _bytes: u64, _last: u64) {
        if self.round.is_none() {
            self.begin(now);
        }
    }

    fn on_ack(&mut self, now: Instant, sent: Instant, bytes: u64, idle: bool, _: &RttEstimator) {
        self.arrived(now, sent, bytes, idle);
    }

    fn on_end_acks(&mut self, now: Instant, flying: u64, _: bool, _: Option<u64>) {
        let Some(r) = self.round else { return };
        // less than a round trip says nothing about the speed
        let waits = self.start.is_some()
            && self.late >= START_LATE
            && (now - r.began).as_secs_f64() >= self.trip();
        if r.whole || waits {
            self.end(now, &r, waits);
            self.round = None;
            if flying > 0 {
                self.begin(now);
            }
        }
    }

    fn on_congestion_event(&mut self, _: Instant, _: Instant, nothing_arrives: bool, lost: u64) {
        if let Some(r) = &mut self.round {
            r.lost += lost;
        }
        if nothing_arrives {
            self.window = LEAST * self.mtu;
            self.start = Some((0.0, 0));
            self.late = 0;
            self.speeds.clear();
        }
    }

    fn on_mtu_update(&mut self, mtu: u16) {
        self.mtu = mtu.into();
    }
    fn window(&self) -> u64 {
        self.window
    }
    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(self.clone())
    }
    fn initial_window(&self) -> u64 {
        self.first
    }
    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// One flight of ten packets, sent at once at `at`, arrives after a second.
    fn flight(c: &mut Rounds, at: Instant) {
        c.on_sent(at, 17_730, 9);
        for _ in 0..10 {
            c.arrived(at + 1000 * MS, at, 1773, false);
        }
        c.on_end_acks(at + 1000 * MS, 0, false, None);
    }

    /// An acknowledgement goes out and is none that would come back; a minute
    /// later there is something to send. What arrives then has not taken a
    /// minute and a second.
    #[test]
    fn a_pause_is_no_part_of_a_round() {
        let (t, mut c) = (Instant::now(), Rounds::new(50_000, 1773));
        c.on_sent(t, 40, 1);
        flight(&mut c, t + 60_000 * MS);
        assert!((c.speed() - 17_730.0).abs() < 1.0, "{c:?}");
        assert!((c.trip() - 1.0).abs() < 1e-3, "{c:?}");
    }

    /// Two acknowledgements in one moment are not two round trips.
    #[test]
    fn a_round_is_a_round_trip() {
        let (t, mut c) = (Instant::now(), Rounds::new(50_000, 1773));
        c.on_sent(t, 1773, 1);
        c.on_sent(t, 1773, 2);
        c.arrived(t + 1000 * MS, t, 1773, false);
        c.on_end_acks(t + 1000 * MS, 1773, false, None);
        c.arrived(t + 1000 * MS, t, 1773, false);
        c.on_end_acks(t + 1000 * MS, 0, false, None);
        assert!((c.speed() - 1773.0).abs() < 1.0, "{c:?}");
    }

    /// The window doubles while nothing waits, and no longer than until eight
    /// packets in a row show that something does: in the middle of a round
    /// that would have lasted as long as the queue.
    #[test]
    fn the_start_ends_when_packets_begin_to_wait() {
        let (t, mut c) = (Instant::now(), Rounds::new(50_000, 1773));
        flight(&mut c, t);
        assert!(c.start.is_some());
        let began = t + 1000 * MS;
        c.on_sent(began, 88_650, 60);
        for k in 0..50 {
            // sent before the round and on its way for ever longer
            let now = began + 100 * k * MS;
            c.arrived(now, t + 999 * MS, 1773, false);
            c.on_end_acks(now, 88_650, false, None);
            let over = k >= 18 + 7; // the 18th is the first of more than 1.75 s
            assert_eq!(c.start.is_none(), over, "packet {k}: {c:?}");
        }
        assert!(c.window < 50_000, "{c:?}");
    }
}

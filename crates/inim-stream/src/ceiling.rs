//! What stands above any congestion control: the two ceilings of the bytes in
//! flight (spec §7.11 "Limits"), and the packets that may pass a full window.
//!
//! The ceilings are here and not in a send buffer. That one also counts what
//! still waits, so a download would hold back every small request beside it.

use std::any::Any;
use std::fmt;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use quinn_proto::RttEstimator;
use quinn_proto::congestion::{Controller, ControllerFactory};

/// What all connections of a lane may have in flight together.
///
/// They share its tunnels and the queue to the first hop, where i2pd ends the
/// session, with everything in it, above 500 waiting messages. Those with much
/// in flight get equal parts of what the others leave; a connection with four
/// packets or less, an ssh session for instance, takes nobody's part away.
#[derive(Debug)]
pub struct Budget {
    total: u64,
    /// Connections with more than [`SMALL`] in flight.
    large: AtomicU64,
    /// Bytes in flight of all the others.
    small: AtomicU64,
}

const SMALL: u64 = 4 * 1773;

impl Budget {
    #[must_use]
    pub fn new(total: u64) -> Arc<Budget> {
        Arc::new(Budget {
            total,
            large: AtomicU64::new(0),
            small: AtomicU64::new(0),
        })
    }

    fn part(&self, is_large: bool) -> u64 {
        let n = self.large.load(Relaxed) + u64::from(!is_large);
        self.total.saturating_sub(self.small.load(Relaxed)) / n.max(1)
    }

    fn enter(&self, flying: u64) {
        if flying > SMALL {
            self.large.fetch_add(1, Relaxed);
        } else {
            self.small.fetch_add(flying, Relaxed);
        }
    }

    fn leave(&self, flying: u64) {
        if flying > SMALL {
            self.large.fetch_sub(1, Relaxed);
        } else {
            self.small.fetch_sub(flying, Relaxed);
        }
    }
}

/// How many connections a profile has at most, those being made included.
#[derive(Debug)]
pub struct Places {
    most: usize,
    taken: AtomicUsize,
}

impl Places {
    #[must_use]
    pub fn new(most: usize) -> Arc<Places> {
        Arc::new(Places {
            most,
            taken: AtomicUsize::new(0),
        })
    }

    pub(crate) fn take(self: &Arc<Self>) -> Option<Place> {
        self.taken
            .fetch_update(Relaxed, Relaxed, |n| (n < self.most).then_some(n + 1))
            .ok()
            .map(|_| Place(self.clone()))
    }
}

#[derive(Debug)]
pub(crate) struct Place(Arc<Places>);

impl Drop for Place {
    fn drop(&mut self) {
        self.0.taken.fetch_sub(1, Relaxed);
    }
}

/// What a connection's controller and the plane tell each other. The library
/// has no other place to learn when an acknowledged packet was sent, nor a way
/// to let a packet pass.
#[derive(Debug, Default)]
pub(crate) struct Valve(Mutex<ValveState>);

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct ValveState {
    /// The next packet passes a full window.
    pub open: bool,
    /// When the newest of the acknowledged packets was sent.
    pub arrived: Option<Instant>,
}

impl Valve {
    pub(crate) fn get(&self) -> MutexGuard<'_, ValveState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub(crate) struct CeilingConfig {
    pub inner: Arc<dyn ControllerFactory + Send + Sync>,
    pub most: u64,
    pub lane: Arc<Budget>,
    pub valve: Arc<Valve>,
}

impl ControllerFactory for CeilingConfig {
    fn build(self: Arc<Self>, now: Instant, mtu: u16) -> Box<dyn Controller> {
        self.lane.enter(0);
        Box::new(Ceiling {
            inner: self.inner.clone().build(now, mtu),
            most: self.most,
            lane: self.lane.clone(),
            valve: self.valve.clone(),
            flying: 0,
            since: now,
        })
    }
}

struct Ceiling {
    inner: Box<dyn Controller>,
    most: u64,
    lane: Arc<Budget>,
    valve: Arc<Valve>,
    /// Bytes in flight as far as a controller is told.
    flying: u64,
    /// Since when there is this controller. After an outage and on another
    /// network a new one is made, and what became of the packets from before
    /// says nothing about the path of today.
    since: Instant,
}

impl fmt::Debug for Ceiling {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Ceiling({} of {})", self.flying, self.window())
    }
}

impl Ceiling {
    fn set(&mut self, flying: u64) {
        self.lane.enter(flying);
        self.lane.leave(self.flying);
        self.flying = flying;
    }
}

impl Drop for Ceiling {
    fn drop(&mut self) {
        self.lane.leave(self.flying);
    }
}

impl Controller for Ceiling {
    fn on_sent(&mut self, now: Instant, bytes: u64, last: u64) {
        self.valve.get().open = false;
        self.set(self.flying + bytes);
        self.inner.on_sent(now, bytes, last);
    }

    fn on_ack(&mut self, now: Instant, sent: Instant, bytes: u64, idle: bool, rtt: &RttEstimator) {
        {
            let mut v = self.valve.get();
            v.arrived = v.arrived.max(Some(sent));
        }
        if sent >= self.since {
            self.inner.on_ack(now, sent, bytes, idle, rtt);
        }
    }

    fn on_end_acks(&mut self, now: Instant, flying: u64, idle: bool, largest: Option<u64>) {
        self.set(flying);
        self.inner.on_end_acks(now, flying, idle, largest);
    }

    fn on_congestion_event(&mut self, now: Instant, sent: Instant, persistent: bool, lost: u64) {
        self.set(self.flying.saturating_sub(lost));
        if sent >= self.since {
            self.inner.on_congestion_event(now, sent, persistent, lost);
        }
    }

    fn on_mtu_update(&mut self, mtu: u16) {
        self.inner.on_mtu_update(mtu);
    }

    fn window(&self) -> u64 {
        if self.valve.get().open {
            return u64::MAX; // this also keeps the pacer out
        }
        self.inner
            .window()
            .min(self.most)
            .min(self.lane.part(self.flying > SMALL))
    }

    fn clone_box(&self) -> Box<dyn Controller> {
        self.lane.enter(0);
        Box::new(Ceiling {
            inner: self.inner.clone_box(),
            most: self.most,
            lane: self.lane.clone(),
            valve: self.valve.clone(),
            flying: 0,
            since: self.since,
        })
    }
    fn initial_window(&self) -> u64 {
        self.inner.initial_window().min(self.most)
    }
    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}

#[cfg(test)]
mod tests {
    use quinn_proto::congestion::CubicConfig;

    use super::*;

    const K: u64 = 1024;

    fn one(lane: &Arc<Budget>) -> (Box<dyn Controller>, Arc<Valve>) {
        let mut inner = CubicConfig::default();
        inner.initial_window(1 << 30);
        let valve = Arc::new(Valve::default());
        let c = Arc::new(CeilingConfig {
            inner: Arc::new(inner),
            most: 256 * K,
            lane: lane.clone(),
            valve: valve.clone(),
        })
        .build(Instant::now(), 1773);
        (c, valve)
    }

    #[test]
    fn those_who_send_much_share() {
        let lane = Budget::new(384 * K);
        let ((mut x, _), (mut y, _)) = (one(&lane), one(&lane));
        let t = Instant::now();
        assert_eq!((x.window(), y.window()), (256 * K, 256 * K), "its own");
        x.on_sent(t, 100 * K, 1);
        assert_eq!((x.window(), y.window()), (256 * K, 192 * K), "a second");
        y.on_sent(t, 4 * K, 1);
        assert_eq!(x.window(), 256 * K, "little takes no part");
        assert_eq!(y.window(), (384 - 4) * K / 2);
        y.on_sent(t, 90 * K, 2);
        assert_eq!((x.window(), y.window()), (192 * K, 192 * K));
        y.on_end_acks(t, 0, true, Some(2));
        assert_eq!(x.window(), 256 * K, "nor does one that has all of it");
        y.on_sent(t, 100 * K, 3);
        drop(y);
        assert_eq!(x.window(), 256 * K, "nor one that is gone");
        x.on_congestion_event(t, t, false, 100 * K);
        drop(x);
        assert_eq!((lane.large.load(Relaxed), lane.small.load(Relaxed)), (0, 0));
    }

    /// The sum never passes the ceiling by more than what small ones may take
    /// before the others notice.
    #[test]
    fn small_ones_are_subtracted() {
        let lane = Budget::new(384 * K);
        let t = Instant::now();
        let mut small: Vec<_> = (0..15).map(|_| one(&lane).0).collect();
        for s in &mut small {
            s.on_sent(t, SMALL, 1);
        }
        let (mut big, _) = one(&lane);
        big.on_sent(t, 200 * K, 1);
        assert_eq!(big.window(), 256 * K);
        assert!(big.window() + 15 * SMALL <= 384 * K);
    }

    #[test]
    fn one_packet_passes_a_full_window() {
        let lane = Budget::new(384 * K);
        let (mut x, valve) = one(&lane);
        let t = Instant::now();
        x.on_sent(t, 300 * K, 1);
        assert_eq!(x.window(), 256 * K);
        valve.get().open = true;
        assert_eq!(x.window(), u64::MAX);
        x.on_sent(t, 40, 2);
        assert_eq!(x.window(), 256 * K, "one, and no more");
    }

    /// `network.changed`: what was under way is lost, and that is no fault of
    /// the new path.
    #[test]
    fn packets_from_before_do_not_judge_the_path_of_today() {
        let f = Arc::new(CeilingConfig {
            inner: crate::Congestion::Rounds.factory(32 * 1773),
            most: 256 * K,
            lane: Budget::new(384 * K),
            valve: Arc::new(Valve::default()),
        });
        let t = Instant::now();
        let later = t + std::time::Duration::from_secs(90);
        let mut c = f.build(later, 1773);
        c.on_congestion_event(later, t, true, 200 * K);
        assert_eq!(c.window(), 32 * 1773);
        c.on_congestion_event(later, later, true, 1773);
        assert_eq!(c.window(), 8 * 1773);
    }

    #[test]
    fn places_are_given_back() {
        let p = Places::new(2);
        let (a, b) = (p.take(), p.take());
        assert!(a.is_some() && b.is_some());
        assert!(p.take().is_none());
        drop(a);
        assert!(p.take().is_some());
    }
}

//! What this device knows of the way to a peer and back, and the pace that
//! follows from it (Phase 5 patch 3): when a unit without an answer is taken
//! for lost (RFC 6298; RFC 9002 §6.1.2 for what others have overtaken), and
//! how many may be on their way at once. No I/O and no clock: whoever asks
//! says what time it is.

use std::collections::VecDeque;

use crate::{
    ACK_GAP_MS, PATH_MEMORY_MS, START_TIMEOUT_MS, TIMEOUT_MAX_MS, TIMEOUT_MIN_MS, WINDOW,
    WINDOW_MAX,
};

#[derive(Debug)]
pub(crate) struct Pace {
    /// The smoothed round trip, once one was measured, and how far samples
    /// are from it on average.
    srtt: Option<u64>,
    var: u64,
    latest: u64,
    /// The shortest of the present [`PATH_MEMORY_MS`] and of the one before,
    /// and when the present one began.
    least: [Option<u64>; 2],
    since: u64,
    /// The first wait was too short, for all this device can tell: until a
    /// round trip is measured it is twice as long (RFC 6298, 5.7).
    late: bool,
    /// When the unit left that is the youngest of those answered.
    newest: Option<u64>,
    /// Units on their way at once.
    window: usize,
    /// Below this the window grows by every unit answered, above it by one
    /// in a round trip.
    steep: usize,
    credit: usize,
    /// When it was last cut.
    cut_at: Option<u64>,
    /// Frames answered lately that had left more than once: when that was,
    /// and when they had left.
    twice: VecDeque<([u8; 16], u64, Vec<u64>)>,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace {
            srtt: None,
            var: 0,
            latest: 0,
            least: [None; 2],
            since: 0,
            late: false,
            newest: None,
            window: WINDOW,
            steep: WINDOW_MAX,
            credit: 0,
            cut_at: None,
            twice: VecDeque::new(),
        }
    }
}

impl Pace {
    /// A unit that left once was answered `rtt` later.
    pub fn sample(&mut self, rtt: u64, now: u64) {
        let rtt = rtt.clamp(1, TIMEOUT_MAX_MS);
        self.latest = rtt;
        self.late = false;
        match self.srtt {
            None => {
                self.srtt = Some(rtt);
                self.var = rtt / 2;
            }
            Some(s) => {
                self.var = (3 * self.var + s.abs_diff(rtt)) / 4;
                self.srtt = Some((7 * s + rtt) / 8);
            }
        }
        let age = now.saturating_sub(self.since);
        if self.least[0].is_none() || age >= PATH_MEMORY_MS {
            let before = self.least[0].filter(|_| age < 2 * PATH_MEMORY_MS);
            self.least = [None, before];
            self.since = now;
        }
        self.least[0] = Some(self.least[0].map_or(rtt, |l| l.min(rtt)));
    }

    fn least(&self) -> Option<u64> {
        self.least.iter().flatten().min().copied()
    }

    /// The answer to a unit that left more than once, `after` its last and
    /// `before` its one before it: whose answer it is cannot be told, unless
    /// it came sooner than any answer can (then the unit had not been lost,
    /// and the way has become longer). That needs a unit that left again
    /// because its wait was over: one that waited for the peer to come back
    /// was lost. `again`: it left more than once since the peer was back.
    pub fn ambiguous(
        &mut self,
        after: u64,
        before: Option<u64>,
        times: u32,
        again: bool,
        now: u64,
    ) {
        match (self.least(), before) {
            (Some(least), Some(b)) => {
                let waited = b.saturating_sub(after) <= 2 * self.timeout();
                if times == 2 && after < least * 3 / 4 && waited {
                    self.sample(b, now);
                }
            }
            (Some(_), None) => {}
            (None, _) => self.late |= again,
        }
    }

    /// `frame`, which left at each of `left`, was answered at `now`.
    pub fn answered_once(&mut self, frame: [u8; 16], now: u64, left: Vec<u64>) {
        if self.twice.len() == 32 {
            self.twice.pop_front();
        }
        self.twice.push_back((frame, now, left));
    }

    /// A second answer to a frame: the peer got it more than once, so it was
    /// not lost, but left again too early (RFC 3708). Without this a link
    /// whose way became several times as long would send everything twice or
    /// more for ever, and never measure it. Whether `frame` was one of those.
    pub fn answered_twice(&mut self, frame: &[u8; 16], now: u64) -> bool {
        if let Some(i) = self.twice.iter().position(|(f, _, _)| f == frame)
            && let Some((_, at, left)) = self.twice.remove(i)
        {
            if let Some(took) = round_trip(&left, at, now) {
                self.sample(took, now);
                // the wait was too short: the next one would have done
                let s = self.srtt.unwrap_or(took);
                self.var = self.var.max((took + took / 4).saturating_sub(s));
            }
            return true;
        }
        false
    }

    pub fn measured(&self) -> bool {
        self.srtt.is_some()
    }

    /// How long after a unit left its answer is waited for.
    pub fn timeout(&self) -> u64 {
        match self.srtt {
            None if self.late => 2 * START_TIMEOUT_MS,
            None => START_TIMEOUT_MS,
            Some(s) => (s + self.var.max(s / 4)).clamp(TIMEOUT_MIN_MS, TIMEOUT_MAX_MS),
        }
    }

    /// The same once a unit that left later was answered.
    pub fn overtaken(&self) -> u64 {
        let Some(s) = self.srtt else {
            return self.timeout();
        };
        let t = s.max(self.latest);
        (t + (t / 8).max(self.var))
            .max(TIMEOUT_MIN_MS / 4)
            .min(self.timeout())
    }

    pub fn answered(&mut self, left: u64) {
        self.newest = Some(self.newest.map_or(left, |n| n.max(left)));
    }

    /// Whether a unit that left at `left` was overtaken by one that has been
    /// answered.
    pub fn passed(&self, left: u64) -> bool {
        self.newest.is_some_and(|n| left < n)
    }

    pub fn window(&self) -> usize {
        self.window
    }

    /// `n` units were answered while the window was full.
    pub fn grow(&mut self, n: usize) {
        if self.queues() {
            return;
        }
        if self.window < self.steep {
            self.window += n;
        } else {
            self.credit += n;
            if self.credit >= self.window {
                self.credit = 0;
                self.window += 1;
            }
        }
        self.window = self.window.min(WINDOW_MAX);
    }

    /// Whether the round trip has grown as it does when something on the way
    /// has more to carry than it can.
    fn queues(&self) -> bool {
        match (self.srtt, self.least()) {
            (Some(s), Some(l)) => s > 2 * l + 500,
            _ => false,
        }
    }

    /// A unit was lost: at most once in a round trip the window is halved,
    /// if there is a queue as well (on I2P units are lost without one, too),
    /// never below where it began.
    pub fn lost(&mut self, now: u64) {
        let Some(s) = self.srtt else { return };
        if self.cut_at.is_some_and(|t| now < t + s) || !self.queues() {
            return;
        }
        self.cut_at = Some(now);
        self.steep = (self.window / 2).max(WINDOW);
        self.window = self.steep;
        self.credit = 0;
    }

    /// Nothing is on its way any more: the next burst begins small.
    pub fn rest(&mut self) {
        self.window = WINDOW;
        self.credit = 0;
    }
}

/// How long the way there and back took of a unit that left at each of `left`
/// and was answered at `first` and at `second`: two of the times it left are as
/// far apart as the answers. The waits double, so mostly only one pair is; of
/// several the later one. `None` if none is: the first unit stayed somewhere
/// on the way until the peer was back.
fn round_trip(left: &[u64], first: u64, second: u64) -> Option<u64> {
    let mut best: Option<(u64, u64)> = None;
    for (i, a) in left.iter().enumerate().filter(|(_, a)| **a < first) {
        for b in left[i + 1..].iter().filter(|b| **b < second) {
            let (one, other) = (first - a, second - b);
            let off = one.abs_diff(other);
            if off <= one.min(other) / 2 + 2 * ACK_GAP_MS {
                let worth = off + one / 8;
                if best.is_none_or(|(w, _)| worth < w) {
                    best = Some((worth, one));
                }
            }
        }
    }
    best.map(|(_, one)| one)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pace_of(samples: &[u64]) -> Pace {
        let mut p = Pace::default();
        for (i, s) in samples.iter().enumerate() {
            p.sample(*s, i as u64 * 10_000);
        }
        p
    }

    /// PC1: the wait for an answer follows the round trip (RFC 6298, with a
    /// spread of its own: twice as long never helps a reader).
    #[test]
    fn pc1_the_wait_follows_the_round_trip() {
        // nothing known: what a link begins with
        let mut p = Pace::default();
        assert_eq!((p.timeout(), p.overtaken()), (3_000, 3_000));
        // the first sample: s, and half of it for its spread
        p.sample(4_000, 0);
        assert_eq!(p.timeout(), 6_000);
        // the same again and again: a quarter more stays
        for i in 1..60 {
            p.sample(4_000, i);
        }
        assert_eq!(p.timeout(), 5_000);
        assert_eq!(p.overtaken(), 4_500);
        // a way that varies is given more
        let steady = pace_of(&[4_000; 40]).timeout();
        let shaky = pace_of(&[2_000, 6_000].repeat(20)).timeout();
        assert!(shaky > steady + 500, "{shaky}, {steady}");
        // never less than a second, never more than a minute
        assert_eq!(pace_of(&[3; 10]).timeout(), TIMEOUT_MIN_MS);
        assert_eq!(pace_of(&[200_000; 10]).timeout(), TIMEOUT_MAX_MS);
        // another way, ten times as long: known within a few answers
        let mut p = pace_of(&[1_000; 40]);
        for i in 0..12 {
            p.sample(10_000, 400_000 + i);
        }
        assert!((8_000..=20_000).contains(&p.timeout()), "{}", p.timeout());
    }

    /// PC1: whose answer it is, of a unit that left more than once.
    #[test]
    fn pc1_answers_to_a_unit_sent_twice() {
        // nothing known: no sample, the next first wait is longer (Karn)
        let mut p = Pace::default();
        p.ambiguous(500, Some(3_500), 2, true, 0);
        assert!(!p.measured());
        assert_eq!(p.timeout(), 6_000);
        p.ambiguous(500, Some(9_500), 9, true, 0);
        assert_eq!(p.timeout(), 6_000, "no more than that");
        // not if the peer was away meanwhile
        let mut back = Pace::default();
        back.ambiguous(500, Some(9_500), 9, false, 0);
        assert_eq!(back.timeout(), 3_000);
        // a second answer to the same frame: it was there twice, the first
        // answer took as long as since the first unit
        p.answered_once([1; 16], 9_000, vec![0, 3_000]);
        assert!(!p.answered_twice(&[2; 16], 12_000));
        assert!(!p.measured(), "another frame");
        assert!(p.answered_twice(&[1; 16], 12_000));
        assert_eq!(p.timeout(), 13_500);
        assert!(!p.answered_twice(&[1; 16], 12_000));
        assert_eq!(p.timeout(), 13_500, "once");
        // known: an answer sooner than any can be is that to the unit before
        let mut p = pace_of(&[4_000; 40]);
        p.ambiguous(3_500, Some(9_000), 2, true, 1_000);
        assert_eq!(p.timeout(), 5_000, "it may be the last one's");
        p.ambiguous(1_000, Some(6_000), 2, true, 1_000);
        assert!(p.timeout() > 5_000);
        // of three units the one before the last need not be it either
        let before = p.timeout();
        p.ambiguous(1_000, Some(6_000), 3, true, 1_000);
        assert_eq!(p.timeout(), before);
        // and one that waited for the peer to come back was lost
        let mut p = pace_of(&[4_000; 40]);
        p.ambiguous(1_000, Some(31_000), 2, true, 1_000);
        assert_eq!(p.timeout(), 5_000);
    }

    /// PC1: two answers to a unit that left many times: which of them they
    /// belong to.
    #[test]
    fn pc1_two_answers_of_many() {
        let waits = [0, 1_000, 3_000, 7_000, 15_000, 31_000];
        // a way that takes `rtt`, each answer up to 200 ms later than that
        for rtt in [100u64, 700, 2_500, 5_000, 12_000] {
            for (late, lag) in [(0, 0), (200, 0), (0, 200)] {
                for lost in 0..4 {
                    let first = waits[lost] + rtt + late;
                    let second = waits[lost + 1] + rtt + lag;
                    let left: Vec<u64> = waits.into_iter().filter(|t| *t < second).collect();
                    let got = round_trip(&left, first, second).expect("told");
                    let off = got.abs_diff(rtt);
                    assert!(off <= 200, "{rtt} ({late}, {lag}, {lost}): {got}");
                }
            }
        }
        // the network was gone for 14 s: the last wait was over just before
        // the peer was heard, and all left again
        let left = [0, 1_000, 3_000, 7_000, 14_860, 14_900];
        assert_eq!(round_trip(&left, 15_000, 15_040), Some(140));
        let mut p = pace_of(&[140; 10]);
        p.answered_once([1; 16], 15_000, left.to_vec());
        assert!(p.answered_twice(&[1; 16], 15_040));
        assert_eq!(p.timeout(), TIMEOUT_MIN_MS, "not as long as the absence");
        // waits as long as each other: the later two
        let left = [0, 15_000, 30_000];
        assert_eq!(round_trip(&left, 30_100, 45_100), Some(15_100));
        // the first of two stayed at the peer's router until it was back
        assert_eq!(round_trip(&[0, 43_000], 43_100, 43_300), None);
        // one time only: nothing to tell
        assert_eq!(round_trip(&[0], 1_000, 2_000), None);
    }

    /// PC1: how many may be under way at once.
    #[test]
    fn pc1_the_window() {
        let mut p = pace_of(&[1_000; 10]);
        assert_eq!(p.window(), WINDOW);
        for _ in 0..3 {
            p.grow(p.window());
        }
        assert_eq!(p.window(), WINDOW_MAX, "doubled every round trip");
        // a loss alone cuts nothing: I2P loses datagrams without a queue
        p.lost(100_000);
        assert_eq!(p.window(), WINDOW_MAX);
        // with a queue on the way: half, once in a round trip, no growth
        for i in 0..12 {
            p.sample(6_000, 100_000 + i);
        }
        p.lost(200_000);
        assert_eq!(p.window(), WINDOW_MAX / 2);
        p.lost(201_000);
        p.grow(100);
        assert_eq!(p.window(), WINDOW_MAX / 2);
        p.lost(210_000);
        p.lost(220_000);
        assert_eq!(p.window(), WINDOW, "never below the first");
        // the short round trip is forgotten: it was another tunnel. From
        // where it was cut the window grows by one in a round trip
        for i in 0..4 {
            p.sample(6_000, 300_000 + i * PATH_MEMORY_MS);
        }
        p.grow(WINDOW);
        assert_eq!(p.window(), WINDOW + 1);
        p.rest();
        assert_eq!(p.window(), WINDOW);
    }
}

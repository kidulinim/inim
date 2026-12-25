//! The numbers of the way to each contact, for whoever runs this device to
//! look at (Phase 5 patch 3): how long an answer takes, what had to go
//! again. In memory only, from the node's start on. Nothing here decides
//! anything: that is [`crate::pace`].

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::Npub;

/// Round trips kept of each contact, the newest.
const KEPT: usize = 256;

/// Units that left, and those of them that left again without a word on
/// their frame since the time before.
#[derive(Debug, Clone, Copy, Default)]
struct Units {
    sent: u64,
    again: u64,
}

#[derive(Debug, Default)]
struct Way {
    took: VecDeque<u32>,
    answers: u64,
    longest: u32,
    units: Units,
    /// Those since the contact was last heard: if it turns out to be away,
    /// they say nothing of the way.
    open: Units,
    twice: u64,
    asked: u64,
}

/// What is known of the way to one contact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WayView {
    pub npub: Npub,
    /// Round trips measured: from a unit that left once to its answer, which
    /// the contact may have held back for up to [`crate::ACK_GAP_MS`].
    pub answers: u64,
    /// Of the last 256: half of them took no longer, 95 of 100 no longer
    /// (ms).
    pub half_ms: Option<u32>,
    pub most_ms: Option<u32>,
    /// The longest of all.
    pub longest_ms: Option<u32>,
    /// Units (datagrams with a message or a part of one) that left while the
    /// contact was there.
    pub sent: u64,
    /// Of these, second and later copies of one that nothing was heard of.
    pub again: u64,
    /// Copies that were answered as well: the first had not been lost. So
    /// `again` less `twice` were lost, or their answers were.
    pub twice: u64,
    /// Units that left while it was away: nobody was there to answer.
    pub asked: u64,
}

/// Reads the numbers of a node that runs, without asking it. The node writes
/// them as it goes.
#[derive(Debug, Clone, Default)]
pub struct WaysReader(Arc<Mutex<BTreeMap<Npub, Way>>>);

impl WaysReader {
    /// The way to each contact that was sent something.
    pub fn read(&self) -> Vec<WayView> {
        let Ok(ways) = self.0.lock() else {
            return Vec::new();
        };
        ways.iter()
            .map(|(npub, w)| {
                let mut took: Vec<u32> = w.took.iter().copied().collect();
                took.sort_unstable();
                let of = |share: usize| {
                    (!took.is_empty()).then(|| took[(took.len() * share).div_ceil(100) - 1])
                };
                WayView {
                    npub: *npub,
                    answers: w.answers,
                    half_ms: of(50),
                    most_ms: of(95),
                    longest_ms: (w.answers > 0).then_some(w.longest),
                    sent: w.units.sent,
                    again: w.units.again,
                    twice: w.twice,
                    asked: w.asked,
                }
            })
            .collect()
    }

    fn at(&self, peer: &Npub, f: impl FnOnce(&mut Way)) {
        if let Ok(mut ways) = self.0.lock()
            && let Some(w) = ways.get_mut(peer)
        {
            f(w);
        }
    }

    /// A unit left for `peer`; `again`: a copy of one nothing was heard of.
    pub(crate) fn left(&self, peer: &Npub, away: bool, again: bool) {
        let Ok(mut ways) = self.0.lock() else {
            return;
        };
        let w = ways.entry(*peer).or_default();
        if away {
            w.asked += 1;
        } else {
            w.open.sent += 1;
            w.open.again += u64::from(again);
        }
    }

    /// `peer` was heard: it was there.
    pub(crate) fn heard(&self, peer: &Npub) {
        self.at(peer, |w| {
            let o = std::mem::take(&mut w.open);
            w.units.sent += o.sent;
            w.units.again += o.again;
        });
    }

    /// `peer` is taken to be away: what left since it was heard went to
    /// nobody.
    pub(crate) fn away(&self, peer: &Npub) {
        self.at(peer, |w| {
            w.asked += std::mem::take(&mut w.open).sent;
        });
    }

    pub(crate) fn took(&self, peer: &Npub, ms: u64) {
        self.at(peer, |w| {
            let ms = u32::try_from(ms).unwrap_or(u32::MAX);
            if w.took.len() == KEPT {
                w.took.pop_front();
            }
            w.took.push_back(ms);
            w.answers += 1;
            w.longest = w.longest.max(ms);
        });
    }

    pub(crate) fn twice(&self, peer: &Npub) {
        self.at(peer, |w| w.twice += 1);
    }

    /// `peer` is no contact any more.
    pub(crate) fn forget(&self, peer: &Npub) {
        if let Ok(mut ways) = self.0.lock() {
            ways.remove(peer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PC11: the shares, the longest of all, and what an absence leaves out.
    #[test]
    fn pc11_the_numbers() {
        let (r, p) = (WaysReader::default(), [1u8; 32]);
        assert_eq!(r.read(), []);
        for i in 1..=300 {
            r.left(&p, false, i % 10 == 0);
            r.heard(&p);
            r.took(&p, if i == 1 { 9_000 } else { i });
        }
        r.twice(&p);
        let v = r.read();
        assert_eq!(v.len(), 1);
        // the last 256 are 45 … 300
        assert_eq!(
            (v[0].half_ms, v[0].most_ms, v[0].longest_ms),
            (Some(172), Some(288), Some(9_000))
        );
        assert_eq!((v[0].answers, v[0].sent), (300, 300));
        assert_eq!((v[0].again, v[0].twice, v[0].asked), (30, 1, 0));
        // it goes: what left since it was heard says nothing of the way
        for _ in 0..4 {
            r.left(&p, false, true);
        }
        assert_eq!(r.read(), v);
        r.away(&p);
        r.left(&p, true, true);
        r.heard(&p);
        let w = r.read();
        assert_eq!((w[0].sent, w[0].again, w[0].asked), (300, 30, 5));
        r.forget(&p);
        r.heard(&p);
        assert_eq!(r.read(), []);
    }
}

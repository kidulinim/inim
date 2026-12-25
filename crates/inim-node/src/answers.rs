//! What this device owes a peer as answers to its frames (Phase 5 patch 3):
//! one `ACK` with all there is to say, not one for every unit. The first
//! leaves at once; those that become due within [`ACK_GAP_MS`] of it wait
//! for the end of that time. An `ACK` is not acknowledged itself, so each
//! one says again what the last ones said for good: one of them that is lost
//! then costs nothing, as long as another follows.

use std::collections::VecDeque;

use inim_wire::body::MAX_ACK_ENTRIES;
use inim_wire::{AckEntry, AckLevel};

use crate::{ACK_AGAIN, ACK_AGAIN_MS, ACK_GAP_MS};

/// The answering device's epoch in the group the entries are about, and its
/// commitment to it (`ACK` key `d`): one for a whole `ACK`.
pub(crate) type Diag = Option<(u64, [u8; 8])>;

#[derive(Debug, Default)]
pub(crate) struct Answers {
    /// Not said yet, the oldest first.
    owed: Vec<(AckEntry, Diag)>,
    /// `DELIVERED`s said last, the oldest first, and when each was said
    /// first.
    said: VecDeque<(AckEntry, Diag, u64)>,
    /// When the last `ACK` left.
    left: Option<u64>,
}

impl Answers {
    /// `e` is to be said; what was to be said of the same frame before is
    /// out of date.
    pub fn owe(&mut self, e: AckEntry, diag: Diag) {
        self.owed.retain(|(o, _)| o.id != e.id);
        self.said.retain(|(o, _, _)| o.id != e.id);
        self.owed.push((e, diag));
    }

    /// When the next `ACK` may leave, if anything is owed.
    pub fn due(&self) -> Option<u64> {
        (!self.owed.is_empty()).then(|| self.left.map_or(0, |t| t + ACK_GAP_MS))
    }

    /// The `ACK`s that leave now: one for every epoch the entries were given
    /// at. Its first entry is the answer to what arrived last (the sender
    /// measures the round trip by it).
    pub fn take(&mut self, now: u64) -> Vec<(Vec<AckEntry>, Diag)> {
        let mut out: Vec<(Vec<AckEntry>, Diag)> = Vec::new();
        if self.due().is_none_or(|t| now < t) {
            return out;
        }
        self.left = Some(now);
        for (e, diag) in self.owed.drain(..).rev() {
            match out
                .iter_mut()
                .find(|(es, d)| *d == diag && es.len() < MAX_ACK_ENTRIES)
            {
                Some((es, _)) => es.push(e),
                None => out.push((vec![e], diag)),
            }
        }
        self.said
            .retain(|(_, _, t)| now.saturating_sub(*t) < ACK_AGAIN_MS);
        let new: Vec<(AckEntry, Diag, u64)> = out
            .iter()
            .rev()
            .flat_map(|(es, d)| es.iter().rev().map(|e| (e.clone(), *d, now)))
            .filter(|(e, _, _)| e.level == AckLevel::Delivered)
            .collect();
        for (es, diag) in &mut out {
            for (e, d, _) in self.said.iter().rev() {
                if es.len() >= ACK_AGAIN {
                    break;
                }
                if d == diag {
                    es.push(e.clone());
                }
            }
        }
        self.said.extend(new);
        while self.said.len() > ACK_AGAIN {
            self.said.pop_front();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(k: u8, level: AckLevel) -> AckEntry {
        AckEntry {
            id: [k; 16],
            level,
            frags: None,
        }
    }

    fn said(a: &mut Answers, now: u64) -> Vec<Vec<u8>> {
        a.take(now)
            .into_iter()
            .map(|(es, _)| es.iter().map(|e| e.id[0]).collect())
            .collect()
    }

    /// PC3: one `ACK` with all there is to say.
    #[test]
    fn pc3_one_ack_for_all() {
        use AckLevel::{Delivered, Received, Unreadable};
        let one = Some((4, [1; 8]));
        let mut a = Answers::default();
        assert_eq!(a.due(), None);
        // the first at once, the next ones together, the newest first, then
        // what was said before
        a.owe(entry(1, Delivered), one);
        assert_eq!(said(&mut a, 10_000), [[1]]);
        a.owe(entry(2, Delivered), one);
        a.owe(entry(3, Received), one);
        assert_eq!(a.due(), Some(10_000 + ACK_GAP_MS));
        assert!(said(&mut a, 10_000 + ACK_GAP_MS - 1).is_empty());
        assert_eq!(said(&mut a, 10_000 + ACK_GAP_MS), [[3, 2, 1]]);
        assert_eq!(a.due(), None);
        // what is not final is not said again, nor is anything of an epoch
        // the others are not of: that needs an `ACK` of its own
        a.owe(entry(4, Unreadable), one);
        a.owe(entry(5, Delivered), None);
        a.owe(entry(6, Delivered), Some((5, [2; 8])));
        a.owe(entry(7, Delivered), one);
        let mut all = said(&mut a, 20_000);
        all.sort();
        assert_eq!(all, [vec![5], vec![6], vec![7, 4, 2, 1]]);
        // the last word on a frame counts, once
        a.owe(entry(8, Received), one);
        a.owe(entry(2, Delivered), one);
        a.owe(entry(8, Delivered), one);
        let out = a.take(30_000);
        assert_eq!(out.len(), 1);
        let ids: Vec<u8> = out[0].0.iter().map(|e| e.id[0]).collect();
        assert_eq!(ids, [8, 2, 7, 1]);
        assert_eq!(out[0].0[0].level, Delivered);
    }

    /// PC3: no `ACK` grows beyond what its reader takes, and what is said
    /// again fills it up to [`ACK_AGAIN`] only.
    #[test]
    fn pc3_no_more_than_fit() {
        let mut a = Answers::default();
        for k in 0..200 {
            a.owe(entry(k, AckLevel::Delivered), None);
        }
        let out = said(&mut a, 1_000);
        assert_eq!(
            out.iter().map(Vec::len).collect::<Vec<_>>(),
            [64, 64, 64, 8]
        );
        assert_eq!(out[0][0], 199);
        a.owe(entry(201, AckLevel::Delivered), None);
        let out = said(&mut a, 2_000);
        let want: Vec<u8> = std::iter::once(201).chain((185..200).rev()).collect();
        assert_eq!(out, [want]);
        // nor what was said long ago
        a.owe(entry(202, AckLevel::Delivered), None);
        assert_eq!(said(&mut a, 1_000 + ACK_AGAIN_MS), [vec![202, 201]]);
        a.owe(entry(203, AckLevel::Delivered), None);
        assert_eq!(said(&mut a, 500_000), [vec![203]]);
    }
}

//! When two who know each other say their stream keys (spec §7.11 "Keys",
//! ADR-026; docs/plans/e13-node.md). Only the rules: nothing here reads a
//! database or a clock, and no key is looked into. The node keeps what a
//! [`Pair`] holds and does what it says ([`crate::node`], module `streams`).
//!
//! Each side makes a key for the other one and gives it a number. A message
//! says my key, its number, and the highest number of *yours* that I hold. A
//! copy of either side may come back from a backup, a message may be late, a
//! clock may be behind; that the two find together again all the same, was
//! searched through state by state, with this very code (`nk1_every_state`).

use inim_wire::stream::MAX_NUMBER;

/// My key is said again once in this time at most, and made anew once in it.
pub(crate) const LIMIT_MS: u64 = 3_600_000;
/// Whoever says that it does not hold my key may have written that before the
/// key came: for this long after it was delivered that is no reason to say it
/// again. (Wrong, this costs an hour at most; the other way round it would cost
/// a message whenever two meet.)
pub(crate) const LATELY_MS: u64 = 60_000;
/// As long as I hold no key of a contact, mine is said again after an hour, two,
/// four … and in the end once in this time.
pub(crate) const SEEK_MOST_MS: u64 = 24 * LIMIT_MS;

/// What became of the last message with my key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub(crate) enum Told {
    /// There is none, or it will never arrive.
    #[default]
    Never,
    OnWay,
    /// It arrived then (ms).
    At(u64),
}

/// The keys of two, as one of them sees it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Pair<K> {
    /// My key for the other one, and its number.
    pub mine: Option<(u64, K)>,
    /// The other one's for me.
    pub theirs: Option<(u64, K)>,
    pub told: Told,
    /// Mine is to be said again.
    pub again: bool,
    /// The other one holds a key of mine with this number, and I have none so
    /// high: this copy is an old one, and a key above it is needed. 0: no.
    pub above: u64,
    /// When mine was said again, and made anew, for a reason of the other one.
    pub said_again: Option<u64>,
    pub made_anew: Option<u64>,
    /// How often mine was said by itself since something was heard of the
    /// other one's streams, and when it was the last time.
    pub sought: u32,
    pub sought_at: Option<u64>,
    /// Its last `HELLO` did not name streams.
    pub without: bool,
}

impl<K> Default for Pair<K> {
    fn default() -> Self {
        Pair {
            mine: None,
            theirs: None,
            told: Told::Never,
            again: false,
            above: 0,
            said_again: None,
            made_anew: None,
            sought: 0,
            sought_at: None,
            without: false,
        }
    }
}

/// What is to be said now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Say {
    /// My key as it is.
    Mine,
    /// A new one, with a number above this ([`number`]).
    New { above: u64 },
}

/// What a message of the other one changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Heard {
    /// Another key of it counts from now on.
    pub key: bool,
    /// It holds a key of mine that this copy does not know of: an older copy
    /// came back, or somebody else runs one of mine.
    pub mine_is_old: bool,
    /// It says that it holds the last number there is: nothing goes above it.
    pub no_number: bool,
}

/// The number of a new key: Unix milliseconds, never as low as `above`.
pub(crate) fn number(above: u64, now: u64) -> u64 {
    now.max(above.saturating_add(1)).min(MAX_NUMBER)
}

/// Whether `ms` have passed since `at`. One that lies ahead is of a clock that
/// was wrong, and holds up nothing.
fn passed(at: Option<u64>, ms: u64, now: u64) -> bool {
    at.is_none_or(|t| t > now || now - t >= ms)
}

impl<K: PartialEq> Pair<K> {
    /// Both keys are there: streams can begin.
    pub fn ready(&self) -> bool {
        self.mine.is_some() && self.theirs.is_some()
    }

    /// What is to be said now, if the other one can be reached. `by_itself`: we
    /// have a conversation of the two of us, or I want a stream now; else my key
    /// goes only where it is asked for (in a group everybody gets it).
    pub fn next(&self, now: u64, by_itself: bool) -> Option<Say> {
        let mine = self.mine.as_ref().map_or(0, |m| m.0);
        if self.above > mine {
            // (the one I have is of no use to it any more)
            return passed(self.made_anew, LIMIT_MS, now).then_some(Say::New { above: self.above });
        }
        if self.told == Told::OnWay {
            return None;
        }
        let asked = self.again && passed(self.said_again, LIMIT_MS, now);
        let seeks = by_itself
            && !self.without
            && (self.told == Told::Never || self.theirs.is_none())
            && self.seek_passed(now);
        (asked || seeks).then_some(if self.mine.is_some() {
            Say::Mine
        } else {
            Say::New { above: 0 }
        })
    }

    fn seek_passed(&self, now: u64) -> bool {
        match self.sought {
            0 => true,
            n => {
                let gap = LIMIT_MS << (n - 1).min(8);
                passed(self.sought_at, gap.min(SEEK_MOST_MS), now)
            }
        }
    }

    /// When a limit is over that something waits for, asked for by the other
    /// one. (What I say by itself waits until the other one is heard.)
    pub fn wake(&self) -> Option<u64> {
        if self.above > self.mine.as_ref().map_or(0, |m| m.0) {
            return Some(self.made_anew.map_or(0, |t| t + LIMIT_MS));
        }
        (self.again && self.told != Told::OnWay)
            .then(|| self.said_again.map_or(0, |t| t + LIMIT_MS))
    }

    /// The message [`Pair::next`] asked for is written; `new`: the key it says,
    /// if it is a new one.
    pub fn said(&mut self, new: Option<(u64, K)>, now: u64) {
        let of_itself = !self.again && self.above == 0;
        if self.above > 0 {
            self.made_anew = Some(now);
        } else if self.again && self.mine.is_some() {
            self.said_again = Some(now);
        }
        if of_itself || self.theirs.is_none() {
            self.sought = self.sought.saturating_add(1);
            self.sought_at = Some(now);
        }
        if new.is_some() {
            self.mine = new;
            self.above = 0;
        }
        self.again = false;
        self.told = Told::OnWay;
    }

    /// The last message with my key arrived.
    pub fn arrived(&mut self, now: u64) {
        if self.told == Told::OnWay {
            self.told = Told::At(now);
        }
    }

    /// It never will.
    pub fn lost(&mut self) {
        if self.told == Told::OnWay {
            self.told = Told::Never;
        }
    }

    /// The other one says its key with a number, and the highest number of mine
    /// that it holds (0: none).
    pub fn heard(&mut self, number: u64, key: K, holds: u64, now: u64) -> Heard {
        let mut out = Heard::default();
        // the same number with another key: a copy from before its first key,
        // with a clock that is behind. The later one is in use there
        let newer = match &self.theirs {
            Some((n, k)) => number > *n || (number == *n && key != *k),
            None => true,
        };
        if newer {
            self.theirs = Some((number, key));
            out.key = true;
        }
        self.without = false;
        self.sought = 0;
        self.sought_at = None;
        let mine = self.mine.as_ref().map_or(0, |m| m.0);
        if holds > mine {
            out.mine_is_old = true;
            if holds < MAX_NUMBER {
                self.above = self.above.max(holds);
            } else {
                out.no_number = true;
            }
        } else if self.mine.is_none() || holds < mine {
            self.again |= match self.told {
                Told::Never => true,
                Told::OnWay => false,
                Told::At(t) => passed(Some(t), LATELY_MS, now),
            };
        }
        // (one that says it holds my key takes nothing back: it may be older
        // than the one that asked for it)
        out
    }

    /// A connection was refused for the key: one of us holds another one than
    /// the other uses.
    pub fn refused(&mut self) {
        self.again |= self.mine.is_some() && matches!(self.told, Told::At(_));
    }

    /// The other one's `HELLO` names streams, or does not. Whether that is
    /// news.
    pub fn hello(&mut self, streams: bool) -> bool {
        let before = (self.without, self.sought);
        self.without = !streams;
        if streams && self.theirs.is_none() {
            // sooner than after a day, but no more than once an hour
            self.sought = self.sought.min(1);
        }
        before != (self.without, self.sought)
    }
}

#[cfg(test)]
mod tests;

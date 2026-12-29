//! Every state two nodes can get into that give each other stream keys, found
//! with the rules the node itself uses (rows NK1, NK1b of
//! docs/plans/e13-node.md §4).

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use super::*;

/// A number, and which of the keys with this number.
type Key = (u64, u8);
/// What is on its way: a key, and the highest number of the other one's held.
type Msg = (Key, u64);
type Side = Pair<u8>;

/// Two kinds of time are enough: just now, and long ago.
const NOW: u64 = 1_000 * LIMIT_MS;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct State {
    n: [Side; 2],
    /// Messages of each, in any order, and the acknowledgements for each.
    way: [Vec<Msg>; 2],
    acks: [Vec<Key>; 2],
    /// The backup of each.
    copy: [Option<Side>; 2],
    /// How many may still come back.
    left: u8,
    /// Whose message arrived first, if both did within a minute.
    first: Option<usize>,
}

/// What is tried. All as the node does it, or with one rule left out, as proof
/// that the search finds what that rule is there for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rules {
    All,
    /// Whoever holds no key of the other one waits to be told.
    WaitsForIt,
    /// Another key with the same number changes nothing.
    FirstCounts,
}

fn of(k: &Option<(u64, u8)>) -> Key {
    k.unwrap_or_default()
}

impl State {
    /// Numbers count only by their order, and keys by whether they are the
    /// same: two states that differ in nothing else are one.
    fn plain(mut self) -> State {
        for i in 0..2 {
            let j = 1 - i;
            let mut keys: Vec<Key> = vec![of(&self.n[i].mine), of(&self.n[j].theirs)];
            keys.extend(self.way[i].iter().map(|m| m.0));
            keys.extend(&self.acks[i]);
            keys.extend(self.copy[i].iter().map(|c| of(&c.mine)));
            keys.extend(self.copy[j].iter().map(|c| of(&c.theirs)));
            keys.retain(|k| k.0 > 0);
            keys.sort_unstable();
            keys.dedup();
            let mut nums: Vec<u64> = keys.iter().map(|k| k.0).collect();
            nums.extend(self.way[j].iter().map(|m| m.1));
            nums.extend([
                self.n[i].above,
                self.copy[i].as_ref().map_or(0, |c| c.above),
            ]);
            nums.retain(|n| *n > 0);
            nums.sort_unstable();
            nums.dedup();
            // (one apart, for a number that fits in between)
            let num = |n: u64| nums.binary_search(&n).map_or(0, |p| 2 * (p as u64 + 1));
            let key = |k: Key| {
                let same = keys.iter().filter(|x| x.0 == k.0).position(|x| *x == k);
                (num(k.0), same.unwrap_or(0) as u8)
            };
            for s in [Some(&mut self.n[i]), self.copy[i].as_mut()]
                .into_iter()
                .flatten()
            {
                s.mine = s.mine.map(key);
                s.above = num(s.above);
            }
            for s in [Some(&mut self.n[j]), self.copy[j].as_mut()]
                .into_iter()
                .flatten()
            {
                s.theirs = s.theirs.map(key);
            }
            self.way[i].iter_mut().for_each(|m| m.0 = key(m.0));
            self.way[j].iter_mut().for_each(|m| m.1 = num(m.1));
            self.acks[i].iter_mut().for_each(|k| *k = key(*k));
        }
        for i in 0..2 {
            self.way[i].sort_unstable();
            self.acks[i].sort_unstable();
        }
        if self.n.iter().any(|s| s.told != Told::At(NOW)) {
            self.first = None;
        }
        self
    }

    /// The numbers a new key of `i` can get: above `above`, and with a clock
    /// that may be behind below, at or above any other there is.
    fn numbers(&self, i: usize, above: u64) -> Vec<Key> {
        let j = 1 - i;
        let mut keys = vec![of(&self.n[i].mine), of(&self.n[j].theirs)];
        keys.extend(self.way[i].iter().map(|m| m.0));
        keys.extend(&self.acks[i]);
        keys.extend(self.copy[i].iter().map(|c| of(&c.mine)));
        keys.extend(self.copy[j].iter().map(|c| of(&c.theirs)));
        let mut nums: Vec<u64> = keys.iter().map(|k| k.0).collect();
        nums.extend(self.way[j].iter().map(|m| m.1));
        nums.push(above);
        let mut out = Vec::new();
        for n in nums {
            if n >= above {
                out.push((n + 1, 0));
            }
            if n > above {
                let next = keys.iter().filter(|k| k.0 == n).map(|k| k.1 + 1).max();
                out.push((n, next.unwrap_or(0)));
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    fn fits(&self) -> bool {
        let [a, b] = &self.n;
        a.ready() && b.ready() && a.theirs == b.mine && b.theirs == a.mine
    }

    /// Everything that can happen next, each on its own; `faults`: also that a
    /// copy comes back. What may be said is said at once.
    fn next(&self, rules: Rules, faults: bool) -> Vec<State> {
        let mut out = Vec::new();
        let mut put = |s: State| out.push(s.plain());
        let mut says = false;
        for i in 0..2 {
            let me = &self.n[i];
            let by_itself = rules != Rules::WaitsForIt || me.mine.is_none();
            let Some(say) = me.next(NOW, by_itself).filter(|_| self.way[i].len() < 3) else {
                continue;
            };
            says = true;
            let new = match say {
                Say::Mine => vec![None],
                Say::New { above } => {
                    let above = above.max(of(&me.mine).0);
                    self.numbers(i, above).into_iter().map(Some).collect()
                }
            };
            for k in new {
                let mut s = self.clone();
                s.n[i].said(k, NOW);
                let m = (of(&s.n[i].mine), of(&s.n[i].theirs).0);
                s.way[i].push(m);
                put(s);
            }
        }
        if !says {
            for i in 0..2 {
                self.passes(i, &mut put);
                self.arrives(i, rules, &mut put);
            }
            let [a, b] = &self.n;
            if a.ready() && b.ready() && !self.fits() {
                // somebody opens a stream, and both are refused
                let mut s = self.clone();
                s.n.iter_mut().for_each(Pair::refused);
                put(s);
            }
        }
        if faults && self.left > 0 {
            for i in 0..2 {
                self.comes_back(i, &mut put);
            }
        }
        out.retain(|s| s != self);
        out
    }

    /// Time goes by for `i`. An hour is longer than a minute, for both, and of
    /// two minutes the one that began first ends first.
    fn passes(&self, i: usize, put: &mut dyn FnMut(State)) {
        let me = &self.n[i];
        let long_ago = |s: &mut Side| {
            if s.told == Told::At(NOW) {
                s.told = Told::At(0);
            }
        };
        type Over = fn(&mut Side);
        let hour: [(bool, Over); 3] = [
            (me.said_again.is_some(), |s| s.said_again = None),
            (me.made_anew.is_some(), |s| s.made_anew = None),
            (me.sought > 0, |s| (s.sought, s.sought_at) = (0, None)),
        ];
        for (any, over) in hour {
            if any {
                let mut s = self.clone();
                over(&mut s.n[i]);
                s.n.iter_mut().for_each(long_ago);
                put(s);
            }
        }
        if me.told == Told::At(NOW) {
            let mut s = self.clone();
            long_ago(&mut s.n[i]);
            if self.first == Some(1 - i) {
                long_ago(&mut s.n[1 - i]);
            }
            put(s);
        }
    }

    /// Something arrives at `i`.
    fn arrives(&self, i: usize, rules: Rules, put: &mut dyn FnMut(State)) {
        let j = 1 - i;
        for x in 0..self.acks[i].len() {
            let mut s = self.clone();
            let k = s.acks[i].remove(x);
            if s.n[i].mine == Some(k) && s.n[i].told == Told::OnWay {
                s.n[i].arrived(NOW);
                s.first = (s.n[j].told == Told::At(NOW)).then_some(j);
            }
            put(s);
        }
        for x in 0..self.way[j].len() {
            let mut s = self.clone();
            let (key, holds) = s.way[j].remove(x);
            // (an acknowledgement says something only of the key in use)
            if s.n[j].mine == Some(key) && !s.acks[j].contains(&key) {
                s.acks[j].push(key);
            }
            let known = of(&s.n[i].theirs);
            let was = s.n[i].theirs;
            s.n[i].heard(key.0, key.1, holds, NOW);
            if rules == Rules::FirstCounts && known.0 == key.0 {
                s.n[i].theirs = was;
            }
            put(s);
        }
    }

    /// `i` makes a backup, or is what its backup was. That takes longer than a
    /// minute; what was on its way from it may be gone, or arrive.
    fn comes_back(&self, i: usize, put: &mut dyn FnMut(State)) {
        let j = 1 - i;
        let Some(copy) = &self.copy[i] else {
            let mut s = self.clone();
            s.copy[i] = Some(s.n[i].clone());
            put(s);
            return;
        };
        for keep in [true, false] {
            let mut s = self.clone();
            s.n[i] = copy.clone();
            s.left -= 1;
            if !keep {
                s.way[i].clear();
            }
            if copy.told == Told::OnWay {
                s.way[i].push((of(&copy.mine), of(&copy.theirs).0));
            }
            // what `i` acknowledged before it went is known at the other one
            if s.n[j].told == Told::OnWay && s.acks[j].iter().any(|k| Some(*k) == s.n[j].mine) {
                s.n[j].told = Told::At(NOW);
            }
            s.acks[j].clear();
            for n in &mut s.n {
                if n.told == Told::At(NOW) {
                    n.told = Told::At(0);
                }
            }
            if s.way[i].len() <= 3 {
                put(s);
            }
        }
    }
}

/// All states with `left` copies that come back, those that follow from them
/// without any more of that, how many of these have no way to an end, and how
/// many are an end at which the keys do not fit.
fn search(rules: Rules, left: u8) -> (usize, usize, usize, usize) {
    let start = State {
        n: [Side::default(), Side::default()],
        way: [vec![], vec![]],
        acks: [vec![], vec![]],
        copy: [None, None],
        left,
        first: None,
    };
    // (128 bits of each are enough to know it again)
    let print = |s: &State| {
        [0u8, 1].map(|n| {
            let mut h = DefaultHasher::new();
            (n, s).hash(&mut h);
            h.finish()
        })
    };
    let mut seen = HashSet::from([print(&start)]);
    let mut todo = vec![start];
    // each as it is when nothing goes wrong any more
    let mut id: HashMap<State, usize> = HashMap::new();
    let mut all: Vec<State> = Vec::new();
    while let Some(s) = todo.pop() {
        for n in s.next(rules, true) {
            if seen.insert(print(&n)) {
                todo.push(n);
            }
        }
        let calm = State {
            copy: [None, None],
            left: 0,
            ..s
        }
        .plain();
        if !id.contains_key(&calm) {
            id.insert(calm.clone(), all.len());
            all.push(calm);
        }
    }
    let visited = seen.len();
    let (mut from, mut ends, mut wrong): (Vec<Vec<usize>>, _, _) = (vec![], vec![], 0);
    from.resize(all.len(), vec![]);
    let mut x = 0;
    while x < all.len() {
        let next = all[x].next(rules, false);
        if next.is_empty() {
            ends.push(x);
            wrong += usize::from(!all[x].fits());
        }
        for n in next {
            let k = *id.entry(n.clone()).or_insert_with(|| {
                all.push(n);
                from.push(vec![]);
                all.len() - 1
            });
            from[k].push(x);
        }
        x += 1;
    }
    // whoever can always still get to an end gets there
    let mut ok = vec![false; all.len()];
    while let Some(k) = ends.pop() {
        if !std::mem::replace(&mut ok[k], true) {
            ends.extend(&from[k]);
        }
    }
    let never = ok.iter().filter(|o| !**o).count();
    (visited, all.len(), never, wrong)
}

/// NK1: whatever happens, with a copy of either that comes back and a clock that
/// may be behind, the exchange ends, and each holds the key the other one uses.
/// With a rule left out the search finds the fault it was made for.
#[test]
fn nk1_every_state() {
    let (visited, after, never, wrong) = search(Rules::All, 1);
    println!(
        "NK1 {visited} states, {after} without faults: {never} never end, {wrong} end wrongly"
    );
    assert!(visited > 100_000, "{visited}");
    assert_eq!((never, wrong), (0, 0));
    for rules in [Rules::WaitsForIt, Rules::FirstCounts] {
        let (_, _, never, wrong) = search(rules, 1);
        assert!(never + wrong > 0, "the search sees nothing");
    }
}

/// NK1 with two copies that come back (minutes, and some gigabytes).
#[test]
#[ignore = "minutes and gigabytes: before a change of the rules"]
fn nk1_every_state_twice() {
    let r = search(Rules::All, 2);
    println!("NK1 twice: {r:?}");
    assert_eq!((r.2, r.3), (0, 0));
}

fn told(n: u64) -> Pair<u8> {
    let mut p = Pair::default();
    p.said(Some((n, 1)), 0);
    p.arrived(0);
    p
}

/// NK1b: a contact that never says anything of streams hears less and less.
#[test]
fn nk1b_who_does_not_answer() {
    let mut p: Pair<u8> = Pair::default();
    let mut at = Vec::new();
    for h in 0..24 * 30 {
        let now = h * LIMIT_MS;
        if let Some(say) = p.next(now, true) {
            let new = matches!(say, Say::New { .. }).then_some((now, 0));
            p.said(new, now);
            p.arrived(now);
            at.push(h);
        }
    }
    assert_eq!(at[..7], [0, 1, 3, 7, 15, 31, 55]);
    assert_eq!(at.len(), 5 + 29, "{at:?}");
    // its `HELLO` says that it cannot: not at all, until one says that it can
    p.hello(false);
    assert_eq!(p.next(9_000 * LIMIT_MS, true), None);
    p.hello(true);
    assert_eq!(p.next(9_000 * LIMIT_MS, true), Some(Say::Mine));
    // in a group nobody says it unasked
    assert_eq!(Pair::<u8>::default().next(0, false), None);
}

/// NK1c: the limits, the last number there is, and a clock that was ahead.
#[test]
fn nk1c_limits() {
    let day = 24 * LIMIT_MS;
    let mut p = told(5);
    assert!(p.heard(7, 0, 5, day).key);
    assert_eq!(p.next(day, true), None, "all is well");
    // asked for again and again: once an hour, and a new one once an hour
    p.heard(7, 0, 0, day);
    assert_eq!(p.next(day, true), Some(Say::Mine));
    p.said(None, day);
    p.arrived(day);
    p.heard(7, 0, 0, day + LATELY_MS - 1);
    assert_eq!(p.next(day + LIMIT_MS, true), None, "it crossed mine");
    p.heard(7, 0, 0, day + LATELY_MS);
    assert_eq!(
        (p.next(day + LIMIT_MS - 1, true), p.wake()),
        (None, Some(day + LIMIT_MS))
    );
    let h = p.heard(7, 0, 90, day + LATELY_MS);
    assert!(h.mine_is_old && !h.key);
    let new = Say::New { above: 90 };
    assert_eq!(
        p.next(day + LATELY_MS, true),
        Some(new),
        "a limit of its own"
    );
    p.said(Some((number(90, 80), 2)), day + LATELY_MS);
    assert_eq!(p.mine, Some((91, 2)));
    p.heard(7, 0, 100, day + 2 * LATELY_MS);
    assert_eq!(p.next(day + LIMIT_MS, true), None);
    assert_eq!(
        p.next(day + LIMIT_MS + LATELY_MS, true),
        Some(Say::New { above: 100 })
    );
    // nothing goes above the last number
    let h = p.heard(MAX_NUMBER, 0, MAX_NUMBER, 2 * day);
    assert!(h.no_number && h.key);
    assert_eq!(p.above, 100);
    assert_eq!(number(MAX_NUMBER - 1, 5), MAX_NUMBER);
    assert_eq!(number(u64::MAX, u64::MAX), MAX_NUMBER);
    // a time that lies ahead holds up nothing
    let mut p = told(5);
    p.theirs = Some((7, 0));
    p.said_again = Some(9 * day);
    p.refused();
    assert_eq!(p.next(day, true), Some(Say::Mine));
    // refused while mine is on its way: it is known by then
    p.said(None, day);
    p.refused();
    assert_eq!(p.next(9 * day, true), None);
    // it never arrived
    p.lost();
    assert_eq!(p.next(9 * day, true), Some(Say::Mine));
}

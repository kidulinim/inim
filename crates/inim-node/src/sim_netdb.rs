//! The network database of the simulated network (ADR-024, patch D10):
//! floodfills of both kinds with the rules measured on the real code
//! (ADR-024 "Facts"), their nearness to a slot, their loss, and what an
//! attacker who can compute the slot keys does to them.
//!
//! - **i2pd** (2.61.0 with INIM's patches, 3.0.0, `master` fbae70ef): keeps
//!   the record with the largest `published`, whatever it is, and gives it
//!   out until `published + expires`; no look at the day.
//! - **Java I2P** (2.14.1): the same, but takes no record that was published
//!   10 minutes ago or earlier, or ends more than 16 minutes ahead.
//!
//! A seed stands for its slot: the model has no blinding and no outer layer,
//! which are the transport's (ADR-025 A8, A9).

use std::collections::{BTreeMap, BTreeSet};

use inim_transport_api::{FloodfillKind, NetdbAction, NetdbCopy, NetdbEvent};
use sha2::{Digest, Sha256};

use crate::sim::Rng;

/// Java: `MAX_LEASE_FUTURE` 15 min and `CLOCK_FUDGE_FACTOR` 1 min.
const JAVA_AHEAD_S: u64 = 16 * 60;
/// Java: "Old leaseSet! not storing it".
const JAVA_OLD_S: u64 = 10 * 60;

#[derive(Debug, Clone)]
pub struct Record {
    pub published: u32,
    pub expires: u16,
    pub payload: Vec<u8>,
}

impl Record {
    fn ends(&self) -> u64 {
        u64::from(self.published) + u64::from(self.expires)
    }
}

#[derive(Debug, Clone)]
struct Floodfill {
    id: u64,
    records: BTreeMap<([u8; 32], u32), Record>,
}

/// What a node asked of the network database, without its secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetdbRecord {
    pub at: u64,
    pub node: usize,
    pub publish: bool,
    pub kind: FloodfillKind,
    pub seeds: Vec<[u8; 32]>,
    pub day: u32,
    pub floodfills: u8,
}

/// The floodfills.
#[derive(Debug)]
pub struct SimNetdb {
    i2pd: Vec<Floodfill>,
    java: Vec<Floodfill>,
    next_id: u64,
    /// A later i2pd that takes no record published more than this ahead (s).
    pub i2pd_max_ahead_s: Option<u64>,
    /// A later i2pd that takes no record that ends more than this ahead (s).
    pub i2pd_max_term_s: Option<u64>,
    /// No floodfill can be reached.
    pub down: bool,
    /// Nodes whose router can reach none (it has no tunnels yet).
    pub cut_off: BTreeSet<usize>,
    /// Floodfills are asked and say nothing.
    pub silent: bool,
    /// Until an action is answered; it takes effect then.
    pub delay_ms: u64,
    pub jitter_ms: u64,
    pub log: Vec<NetdbRecord>,
}

impl Default for SimNetdb {
    fn default() -> Self {
        SimNetdb::new(60, 40)
    }
}

impl SimNetdb {
    pub fn new(i2pd: usize, java: usize) -> SimNetdb {
        let mut db = SimNetdb {
            i2pd: Vec::new(),
            java: Vec::new(),
            next_id: 0,
            i2pd_max_ahead_s: None,
            i2pd_max_term_s: None,
            down: false,
            cut_off: BTreeSet::new(),
            silent: false,
            delay_ms: 3_000,
            jitter_ms: 4_000,
            log: Vec::new(),
        };
        for _ in 0..i2pd {
            let f = db.fresh();
            db.i2pd.push(f);
        }
        for _ in 0..java {
            let f = db.fresh();
            db.java.push(f);
        }
        db
    }

    fn fresh(&mut self) -> Floodfill {
        self.next_id += 1;
        Floodfill {
            id: self.next_id,
            records: BTreeMap::new(),
        }
    }

    fn set(&self, kind: FloodfillKind) -> &Vec<Floodfill> {
        match kind {
            FloodfillKind::I2pd => &self.i2pd,
            FloodfillKind::Java => &self.java,
        }
    }

    /// The indexes of the `n` floodfills nearest to a slot on a day.
    pub fn nearest(&self, kind: FloodfillKind, seed: &[u8; 32], day: u32, n: usize) -> Vec<usize> {
        let mut v: Vec<([u8; 32], usize)> = self
            .set(kind)
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let mut h = Sha256::new();
                h.update(f.id.to_be_bytes());
                h.update(seed);
                h.update(day.to_be_bytes());
                (h.finalize().into(), i)
            })
            .collect();
        v.sort();
        v.into_iter().take(n).map(|(_, i)| i).collect()
    }

    fn takes(&self, kind: FloodfillKind, r: &Record, now_s: u64) -> bool {
        match kind {
            FloodfillKind::I2pd => {
                r.ends() > now_s
                    && self
                        .i2pd_max_ahead_s
                        .is_none_or(|m| u64::from(r.published) <= now_s + m)
                    && self.i2pd_max_term_s.is_none_or(|m| r.ends() <= now_s + m)
            }
            FloodfillKind::Java => {
                u64::from(r.published) + JAVA_OLD_S > now_s
                    && r.ends() + 60 > now_s
                    && r.ends() <= now_s + JAVA_AHEAD_S
            }
        }
    }

    /// Hands a record to the `n` nearest floodfills, as anyone can who knows
    /// the npub; how many of them keep it.
    #[allow(clippy::too_many_arguments)]
    pub fn store(
        &mut self,
        kind: FloodfillKind,
        n: usize,
        seed: &[u8; 32],
        day: u32,
        r: &Record,
        now_ms: u64,
    ) -> usize {
        let now_s = now_ms / 1000;
        if !self.takes(kind, r, now_s) {
            return 0;
        }
        let at = self.nearest(kind, seed, day, n);
        let set = match kind {
            FloodfillKind::I2pd => &mut self.i2pd,
            FloodfillKind::Java => &mut self.java,
        };
        let mut kept = 0;
        for i in at {
            let slot = set[i].records.entry((*seed, day));
            match slot {
                std::collections::btree_map::Entry::Occupied(mut e) => {
                    if r.published > e.get().published || e.get().ends() <= now_s {
                        e.insert(r.clone());
                        kept += 1;
                    }
                }
                std::collections::btree_map::Entry::Vacant(e) => {
                    e.insert(r.clone());
                    kept += 1;
                }
            }
        }
        kept
    }

    /// What the `n` nearest floodfills hold: the different copies, and how
    /// many hold none.
    pub fn read(
        &self,
        kind: FloodfillKind,
        n: usize,
        seed: &[u8; 32],
        day: u32,
        now_ms: u64,
    ) -> (Vec<NetdbCopy>, u8) {
        let mut copies: Vec<NetdbCopy> = Vec::new();
        let mut none = 0;
        for i in self.nearest(kind, seed, day, n) {
            match self.set(kind)[i].records.get(&(*seed, day)) {
                Some(r) if r.ends() > now_ms / 1000 => {
                    let c = NetdbCopy {
                        published: r.published,
                        payload: r.payload.clone(),
                    };
                    if !copies.contains(&c) {
                        copies.push(c);
                    }
                }
                _ => none += 1,
            }
        }
        (copies, none)
    }

    /// Carries out an action of node `node` and gives its answers.
    pub fn carry_out(&mut self, node: usize, a: &NetdbAction, now_ms: u64) -> Vec<NetdbEvent> {
        let down = self.down || self.cut_off.contains(&node);
        match a {
            NetdbAction::Publish {
                token,
                seed,
                published,
                expires,
                payload,
                kind,
                floodfills,
            } => {
                let day = published / 86_400;
                self.log.push(NetdbRecord {
                    at: now_ms,
                    node,
                    publish: true,
                    kind: *kind,
                    seeds: vec![*seed],
                    day,
                    floodfills: *floodfills,
                });
                let mut sent = 0;
                if !down {
                    let r = Record {
                        published: *published,
                        expires: *expires,
                        payload: payload.clone(),
                    };
                    self.store(*kind, usize::from(*floodfills), seed, day, &r, now_ms);
                    // sent, whatever the floodfills made of it
                    sent = *floodfills;
                }
                vec![NetdbEvent::Published {
                    token: *token,
                    sent,
                }]
            }
            NetdbAction::Fetch {
                token,
                seeds,
                day,
                kind,
                floodfills,
            } => {
                self.log.push(NetdbRecord {
                    at: now_ms,
                    node,
                    publish: false,
                    kind: *kind,
                    seeds: seeds.clone(),
                    day: *day,
                    floodfills: *floodfills,
                });
                seeds
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let (copies, answered_none) = if down || self.silent {
                            (Vec::new(), 0)
                        } else {
                            self.read(*kind, usize::from(*floodfills), s, *day, now_ms)
                        };
                        NetdbEvent::Fetched {
                            token: *token,
                            slot: i as u8,
                            day: *day,
                            copies,
                            asked: if down { 0 } else { *floodfills },
                            answered_none,
                        }
                    })
                    .collect()
            }
        }
    }

    /// Each floodfill leaves with probability `p` and another comes in its
    /// place, empty and near other slots.
    pub fn churn(&mut self, p: f64, rng: &mut Rng) {
        for kind in [FloodfillKind::I2pd, FloodfillKind::Java] {
            for i in 0..self.set(kind).len() {
                if rng.unit() < p {
                    let f = self.fresh();
                    match kind {
                        FloodfillKind::I2pd => self.i2pd[i] = f,
                        FloodfillKind::Java => self.java[i] = f,
                    }
                }
            }
        }
    }

    /// Takes out what no floodfill gives out any more.
    pub fn sweep(&mut self, now_ms: u64) {
        for f in self.i2pd.iter_mut().chain(self.java.iter_mut()) {
            f.records.retain(|_, r| r.ends() > now_ms / 1000);
        }
    }
}

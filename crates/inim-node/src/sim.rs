//! The in-process simulated network of the Phase 3 tests (feature `sim`):
//! virtual time shared with the engines' convergence clock, seeded faults
//! (loss, duplication, delay and so reordering, partitions), per-datagram
//! drop filters, crash and restart of nodes, and the router limits E-10
//! measured (a datagram from 62 608 B is dropped silently, above 62 686 B
//! refused). Every datagram handed to it is logged with its size (G0).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use inim_core::Key32;
use inim_mls::cgka_engine::{ConvergenceClock, ManualConvergenceClock};
use inim_wire::{GARLIC_SILENT_DROP_FROM, I2CP_MAX_PAYLOAD};
use sha2::{Digest, Sha256};

use crate::{DatagramKind, Dest, Node, NodeError, NodeEvent, NodeOptions, Npub, Result};

/// One-way delay of every datagram unless a test sets other faults (an
/// order of magnitude of a tunnel hop chain; E-3 measured RTTs of 0.5–2 s).
pub const DEFAULT_ONE_WAY_MS: u64 = 250;

/// Deterministic key material for test identities.
pub fn key_of(label: &str) -> Key32 {
    let d = Sha256::digest(label.as_bytes());
    let mut b = [0u8; 32];
    b.copy_from_slice(&d);
    Key32::from_bytes(b)
}

/// splitmix64: the fault schedule's generator.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9e37_79b9_7f4a_7c15)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next_u64() % n }
    }
}

/// Per-datagram faults.
#[derive(Debug, Clone, Default)]
pub struct Faults {
    pub loss: f64,
    pub dup: f64,
    /// Every datagram takes `base_delay_ms` plus up to `jitter_ms`.
    pub base_delay_ms: u64,
    pub jitter_ms: u64,
}

/// Nodes in `side` cannot reach the others (both ways) in `[from, until)`.
#[derive(Debug, Clone)]
pub struct Partition {
    pub from_ms: u64,
    pub until_ms: u64,
    pub side: BTreeSet<usize>,
}

/// A monotonic clock that advances `step` at every reading
/// ([`SimNet::slow_engine`]).
#[derive(Debug)]
pub struct SteppingClock {
    readings: std::sync::atomic::AtomicU64,
    step_ms: u64,
}

impl SteppingClock {
    pub fn new(step_ms: u64) -> Self {
        SteppingClock {
            readings: std::sync::atomic::AtomicU64::new(0),
            step_ms,
        }
    }
}

impl inim_mls::cgka_traits::maintenance::MonotonicClock for SteppingClock {
    fn elapsed(&self) -> std::time::Duration {
        let n = self
            .readings
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::time::Duration::from_millis(n.saturating_mul(self.step_ms))
    }
}

/// One datagram handed to the network.
#[derive(Debug, Clone)]
pub struct Sent {
    pub at: u64,
    pub from: usize,
    pub to: Option<usize>,
    pub kind: DatagramKind,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub struct SimNode {
    pub name: String,
    pub opts: NodeOptions,
    pub dest: Dest,
    pub npub: Npub,
    pub node: Option<Node>,
    pub events: Vec<NodeEvent>,
    pub crashes: u32,
}

type DropFilter = Box<dyn FnMut(&Sent) -> bool>;

pub struct SimNet {
    pub dir: PathBuf,
    _tmp: Option<tempfile::TempDir>,
    pub clock: ManualConvergenceClock,
    pub start_ms: u64,
    pub now: u64,
    pub nodes: Vec<SimNode>,
    queue: BTreeMap<(u64, u64), (usize, usize, Vec<u8>)>,
    seq: u64,
    pub rng: Rng,
    pub faults: Faults,
    pub partitions: Vec<Partition>,
    pub log: Vec<Sent>,
    pub keep_log: bool,
    pub max_unit: usize,
    pub silent_drops: u64,
    pub refused: u64,
    pub lost: u64,
    /// Returns `true` to drop a datagram (tests that drop one fragment).
    pub drop_filter: Option<DropFilter>,
    /// `(owner, contact)`: the owner's router no longer holds the contact's
    /// key in its F-4 allowlist (E-5, fork patch 0021). The owner's sends to
    /// the contact get I2CP `MessageStatus` 5 (the owner's node is told,
    /// [`Node::on_send_refused`]); the contact's datagrams to the owner are
    /// dropped silently.
    pub revoked: BTreeSet<(usize, usize)>,
    /// Datagrams refused with `MessageStatus` 5.
    pub status5: u64,
}

impl std::fmt::Debug for SimNet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SimNet")
            .field("now", &self.now)
            .field("nodes", &self.nodes.len())
            .finish_non_exhaustive()
    }
}

fn wall_now_ms() -> u64 {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    ms - ms % 1000
}

impl SimNet {
    /// A network of fresh nodes under a temporary directory, every node a
    /// peer of every other.
    pub fn new(names: &[&str], seed: u64) -> Result<SimNet> {
        let tmp = tempfile::tempdir().map_err(|e| NodeError::Db(e.to_string()))?;
        let dir = tmp.path().to_owned();
        let mut net = SimNet::in_dir(&dir, names, seed, wall_now_ms())?;
        net._tmp = Some(tmp);
        Ok(net)
    }

    /// A network whose node files live in `dir` (kept), starting at wall
    /// time `start_ms`. Reopening the same `dir` reopens the same nodes.
    pub fn in_dir(dir: &Path, names: &[&str], seed: u64, start_ms: u64) -> Result<SimNet> {
        let clock = ManualConvergenceClock::new(1_000, start_ms);
        let mut net = SimNet {
            dir: dir.to_owned(),
            _tmp: None,
            clock,
            start_ms,
            now: start_ms,
            nodes: Vec::new(),
            queue: BTreeMap::new(),
            seq: 0,
            rng: Rng::new(seed),
            faults: Faults {
                base_delay_ms: DEFAULT_ONE_WAY_MS,
                ..Faults::default()
            },
            partitions: Vec::new(),
            log: Vec::new(),
            keep_log: true,
            max_unit: 0,
            silent_drops: 0,
            refused: 0,
            lost: 0,
            drop_filter: None,
            revoked: BTreeSet::new(),
            status5: 0,
        };
        for name in names {
            net.add_node(name)?;
        }
        let all: Vec<(Npub, Dest)> = net.nodes.iter().map(|n| (n.npub, n.dest)).collect();
        for i in 0..net.nodes.len() {
            for (npub, dest) in &all {
                if *npub != net.nodes[i].npub {
                    let now = net.now;
                    net.node(i).add_peer(*npub, *dest, now)?;
                }
            }
        }
        Ok(net)
    }

    fn add_node(&mut self, name: &str) -> Result<usize> {
        let nostr = key_of(&format!("nostr/{name}"));
        let signer =
            inim_mls::NostrProofSigner::new(&nostr).map_err(|_| NodeError::Refused("key"))?;
        let npub: Npub = signer
            .member_id()
            .as_slice()
            .try_into()
            .map_err(|_| NodeError::Refused("key"))?;
        let dest: Dest = Sha256::digest(format!("dest/{name}").as_bytes()).into();
        let clock: Arc<dyn ConvergenceClock> = Arc::new(self.clock.clone());
        let opts = NodeOptions {
            inim_db: self.dir.join(format!("{name}.inim.db")),
            engine_db: self.dir.join(format!("{name}.engine.db")),
            root: key_of(&format!("root/{name}")),
            nostr_secret: nostr,
            clock: Some(clock),
            monotonic: None,
        };
        self.nodes.push(SimNode {
            name: name.to_owned(),
            opts,
            dest,
            npub,
            node: None,
            events: Vec::new(),
            crashes: 0,
        });
        let i = self.nodes.len() - 1;
        self.start(i)?;
        Ok(i)
    }

    pub fn idx(&self, name: &str) -> usize {
        self.nodes
            .iter()
            .position(|n| n.name == name)
            .unwrap_or_else(|| panic!("no node {name}"))
    }

    pub fn npub(&self, name: &str) -> Npub {
        self.nodes[self.idx(name)].npub
    }

    /// The running node `i`.
    pub fn node(&mut self, i: usize) -> &mut Node {
        self.nodes[i]
            .node
            .as_mut()
            .unwrap_or_else(|| panic!("node {i} is down"))
    }

    pub fn n(&mut self, name: &str) -> &mut Node {
        let i = self.idx(name);
        self.node(i)
    }

    pub fn is_up(&self, i: usize) -> bool {
        self.nodes[i].node.is_some()
    }

    /// Opens node `i` from its files (H4 resume happens inside).
    pub fn start(&mut self, i: usize) -> Result<()> {
        let node = Node::open(&self.nodes[i].opts, self.now)?;
        self.nodes[i].node = Some(node);
        self.collect(i);
        Ok(())
    }

    /// Drops node `i` and every handle it holds, finishing nothing.
    pub fn crash(&mut self, i: usize) {
        if let Some(mut n) = self.nodes[i].node.take() {
            self.nodes[i].events.extend(n.take_events());
        }
        self.nodes[i].crashes += 1;
    }

    pub fn restart(&mut self, i: usize) -> Result<()> {
        self.crash(i);
        self.start(i)
    }

    /// Restarts node `name` with an engine whose monotonic clock advances
    /// `step_ms` at every reading: each of MDK's work budgets (500 ms per
    /// background slice, 250 ms per foreground peel) runs out after a few
    /// readings, as on a slow or loaded machine (row V13).
    pub fn slow_engine(&mut self, name: &str, step_ms: u64) -> Result<()> {
        let i = self.idx(name);
        self.nodes[i].opts.monotonic = Some(Arc::new(SteppingClock::new(step_ms)));
        self.restart(i)
    }

    fn dest_index(&self, d: &Dest) -> Option<usize> {
        self.nodes.iter().position(|n| &n.dest == d)
    }

    fn partitioned(&self, a: usize, b: usize) -> bool {
        self.partitions.iter().any(|p| {
            self.now >= p.from_ms
                && self.now < p.until_ms
                && (p.side.contains(&a) != p.side.contains(&b))
        })
    }

    /// Takes node `i`'s datagrams and events into the network.
    pub fn collect(&mut self, i: usize) {
        let Some(node) = self.nodes[i].node.as_mut() else {
            return;
        };
        let out = node.take_datagrams();
        let evs = node.take_events();
        self.nodes[i].events.extend(evs);
        let mut status5: Vec<Dest> = Vec::new();
        for d in out {
            let to = self.dest_index(&d.to);
            self.max_unit = self.max_unit.max(d.bytes.len());
            let sent = Sent {
                at: self.now,
                from: i,
                to,
                kind: d.kind,
                bytes: d.bytes,
            };
            if self.keep_log {
                self.log.push(sent.clone());
            }
            if sent.bytes.len() > I2CP_MAX_PAYLOAD {
                self.refused += 1;
                continue;
            }
            if sent.bytes.len() >= GARLIC_SILENT_DROP_FROM {
                self.silent_drops += 1;
                continue;
            }
            let Some(to) = to else {
                self.lost += 1;
                continue;
            };
            if self.revoked.contains(&(i, to)) {
                self.status5 += 1;
                status5.push(self.nodes[to].dest);
                continue;
            }
            if self.revoked.contains(&(to, i)) {
                self.lost += 1;
                continue;
            }
            if let Some(f) = self.drop_filter.as_mut()
                && f(&sent)
            {
                self.lost += 1;
                continue;
            }
            if self.partitioned(i, to) || self.rng.unit() < self.faults.loss {
                self.lost += 1;
                continue;
            }
            let copies = if self.rng.unit() < self.faults.dup {
                2
            } else {
                1
            };
            for _ in 0..copies {
                let delay = self.faults.base_delay_ms + self.rng.below(self.faults.jitter_ms + 1);
                self.seq += 1;
                self.queue
                    .insert((self.now + delay, self.seq), (i, to, sent.bytes.clone()));
            }
        }
        // The router answers a refused send at once; the node may stop
        // sending to that peer (and emits nothing more to it).
        status5.dedup();
        for dest in status5 {
            if self.nodes[i].node.is_none() {
                break;
            }
            let now = self.now;
            let r = self.node(i).on_send_refused(dest, now);
            let _ = self.after_call(i, r);
        }
    }

    /// `owner`'s router stops accepting `contact` (allowlist entry removed,
    /// E-5). The owner's node is not told: it learns from `MessageStatus` 5.
    pub fn revoke(&mut self, owner: &str, contact: &str) {
        let (o, c) = (self.idx(owner), self.idx(contact));
        self.revoked.insert((o, c));
    }

    /// `owner` allows `contact` again: its router accepts the key and its
    /// node is told (a local event, [`Node::set_access`]).
    pub fn allow(&mut self, owner: &str, contact: &str) -> Result<()> {
        let (o, c) = (self.idx(owner), self.idx(contact));
        self.revoked.remove(&(o, c));
        let npub = self.nodes[c].npub;
        self.call(owner, |n, now| n.set_access(npub, true, now))
    }

    /// Sends a datagram as if from `from` (a Destination that may not be a
    /// node: a stranger).
    pub fn inject(&mut self, from: Dest, to: usize, bytes: &[u8]) -> Result<()> {
        let now = self.now;
        let r = self.node(to).on_datagram(from, bytes, now);
        self.after_call(to, r)
    }

    fn after_call(&mut self, i: usize, r: Result<()>) -> Result<()> {
        match r {
            Ok(()) => {
                self.collect(i);
                Ok(())
            }
            Err(NodeError::Crashed(p)) => {
                self.collect(i);
                self.crash(i);
                Err(NodeError::Crashed(p))
            }
            Err(e) => Err(e),
        }
    }

    /// Runs a user operation on node `name` and collects its output.
    pub fn call<R>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut Node, u64) -> Result<R>,
    ) -> Result<R> {
        let i = self.idx(name);
        let now = self.now;
        let r = f(self.node(i), now);
        match r {
            Ok(v) => {
                self.collect(i);
                Ok(v)
            }
            Err(NodeError::Crashed(p)) => {
                self.collect(i);
                self.crash(i);
                Err(NodeError::Crashed(p))
            }
            Err(e) => {
                self.collect(i);
                Err(e)
            }
        }
    }

    fn advance_to(&mut self, t: u64) {
        if t > self.now {
            self.clock.advance_ms(t - self.now);
            self.now = t;
        }
    }

    /// The next moment something happens: a datagram arrives or a node
    /// wakes.
    pub fn next_event(&self) -> Option<u64> {
        let mut t = self.queue.keys().next().map(|(t, _)| *t);
        for n in &self.nodes {
            if let Some(w) = n.node.as_ref().and_then(|n| n.next_wake()) {
                t = Some(t.map_or(w, |x| x.min(w)));
            }
        }
        t.map(|t| t.max(self.now))
    }

    /// Advances to the next event and processes everything due then.
    /// Returns `false` when nothing is pending. A crash point reached
    /// during the step crashes that node (it stays down) and the step goes
    /// on; any other node error is returned.
    pub fn step(&mut self) -> Result<bool> {
        let Some(t) = self.next_event() else {
            return Ok(false);
        };
        self.advance_to(t);
        while let Some((&(at, seq), _)) = self.queue.iter().next() {
            if at > self.now {
                break;
            }
            let Some((from, to, bytes)) = self.queue.remove(&(at, seq)) else {
                break;
            };
            if self.nodes[to].node.is_none() {
                self.lost += 1; // the receiver is down: the datagram is gone
                continue;
            }
            let src = self.nodes[from].dest;
            let now = self.now;
            let r = self.node(to).on_datagram(src, &bytes, now);
            match self.after_call(to, r) {
                Ok(()) | Err(NodeError::Crashed(_)) => {}
                Err(e) => return Err(e),
            }
        }
        for i in 0..self.nodes.len() {
            let due = self.nodes[i]
                .node
                .as_ref()
                .and_then(|n| n.next_wake())
                .is_some_and(|w| w <= self.now);
            if due {
                let now = self.now;
                let r = self.node(i).on_tick(now);
                match self.after_call(i, r) {
                    Ok(()) | Err(NodeError::Crashed(_)) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(true)
    }

    /// Runs until `now ≥ until` (time jumps over quiet stretches).
    pub fn run_until(&mut self, until: u64) -> Result<()> {
        while let Some(t) = self.next_event() {
            if t > until {
                break;
            }
            self.step()?;
        }
        self.advance_to(until);
        Ok(())
    }

    pub fn run_for(&mut self, ms: u64) -> Result<()> {
        let until = self.now + ms;
        self.run_until(until)
    }

    /// Every running node idle and nothing in flight.
    pub fn quiet(&self) -> bool {
        self.queue.is_empty()
            && self
                .nodes
                .iter()
                .all(|n| n.node.as_ref().is_none_or(|n| n.is_idle()))
    }

    /// Runs until [`Self::quiet`] or `max_ms` of virtual time passed.
    /// Returns whether it became quiet.
    pub fn settle(&mut self, max_ms: u64) -> Result<bool> {
        let until = self.now + max_ms;
        loop {
            if self.quiet() {
                return Ok(true);
            }
            match self.next_event() {
                Some(t) if t <= until => {
                    self.step()?;
                }
                _ => return Ok(self.quiet()),
            }
        }
    }

    /// Events of node `name` collected so far (taken).
    pub fn events(&mut self, name: &str) -> Vec<NodeEvent> {
        let i = self.idx(name);
        if let Some(n) = self.nodes[i].node.as_mut() {
            let e = n.take_events();
            self.nodes[i].events.extend(e);
        }
        std::mem::take(&mut self.nodes[i].events)
    }
}

//! The fork stand's shared code (Phase 4): a profile is an `inim-node`
//! with `inim-transport`, driven as `inimd` will drive it; the stand's
//! control (`e1-stand.sh`), its session options, rows, the transport's
//! contract over a window. Used by `stand.rs` (WP3, rows TS1 … TS23),
//! `stand_wp4.rs` (WP4 patch D2, rows SD1 … SDn), `stand_netdb.rs` (TN) and
//! `stand_box.rs` (WP4 patch D10.2, rows SB); each takes the part it needs,
//! hence `dead_code` allowed here.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use inim_core::Key32;
use inim_i2cp::base::b64_encode;
use inim_i2cp::client::I2cp;
use inim_i2cp::control::Control;
use inim_i2cp::keys::{LocalKeys, x25519_generate, x25519_public};
use inim_i2cp::ls2::{create_leaseset2_body, now_secs};
use inim_i2cp::msg::{FromRouter, Lookup, ToRouter, session_config};
use inim_mls::cgka_engine::ConvergenceClock;
use inim_mls::cgka_engine::convergence_clock::ConvergenceTime;
use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_node::db::Direction;
use inim_node::{InviteOptions, LANE_KEYS, Node, NodeEvent, NodeOptions, Npub};
use inim_transport::{Config, Output, Transport};
use inim_transport_api::{
    Action, ActionKind, DestHash, EncKey, Event, FloodfillKind, LocalId, NetdbAction, NetdbEvent,
    Refusal, RemoteRef, Role,
};
use inim_wire::contact::ContactCard;
use sha2::{Digest, Sha256};
use tokio::net::UnixStream;
use zeroize::Zeroizing;

pub fn env(k: &str) -> String {
    std::env::var(k)
        .unwrap_or_else(|_| panic!("{k} is not set (run through crates/ci/p4-stand.sh)"))
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn random32() -> [u8; 32] {
    *x25519_generate().expect("random")
}

/// A router's identity hash from its `router.info` (identity = 387 bytes
/// plus the certificate payload).
pub fn router_hash(path: &PathBuf) -> [u8; 32] {
    let d = std::fs::read(path).expect("router.info");
    let n = 387 + usize::from(u16::from_be_bytes([d[385], d[386]]));
    Sha256::digest(&d[..n]).into()
}

// ------------------------------------------------------------- profiles

/// An action as handed to the transport (patch 1c reads the order and the
/// contents of a revocation's actions).
#[derive(Debug, Clone)]
pub struct Act {
    pub at: u64,
    pub kind: ActionKind,
    pub id: LocalId,
    pub version: Option<u64>,
    /// A5: the remote's hash; A6: the remote hash; A7: the target.
    pub remote: Option<DestHash>,
    /// A3: the client keys; A4: the statics.
    pub keys: Vec<[u8; 32]>,
    /// A1: the role.
    pub role: Option<Role>,
}

impl Act {
    pub fn of(at: u64, a: &Action) -> Act {
        let (remote, keys) = match a {
            Action::SetClients { keys, .. } => (None, keys.clone()),
            Action::SetAllowlist { statics, .. } => (None, statics.clone()),
            Action::SetCredential { remote, .. } => (Some(remote.hash()), vec![]),
            Action::ClearCredential { remote_hash, .. } => (Some(*remote_hash), vec![]),
            Action::Send { to, .. } => (Some(*to), vec![]),
            _ => (None, vec![]),
        };
        let role = match a {
            Action::OpenDestination { role, .. } => Some(*role),
            _ => None,
        };
        Act {
            at,
            kind: a.kind(),
            id: a.id(),
            version: a.version(),
            remote,
            keys,
            role,
        }
    }
}

/// TS10, TS17, TS22: the Destinations that went up (E5) since `since` and
/// had no E3 since then. A Destination the node itself closed (A2) after its
/// last E5 up is listed apart and does not count: an enrollment Destination
/// reopened at a restart shortly before its closing time can go away before
/// its E3 (owner decision 2026-12-20, CI run 50551344883). Returns
/// (missing, closed by the node before E3).
pub fn up_without_e3(
    name: &str,
    seen: &[(u64, Event)],
    acts: &[Act],
    since: u64,
) -> (Vec<String>, Vec<String>) {
    let mut last_up: BTreeMap<LocalId, u64> = BTreeMap::new();
    for (at, e) in seen.iter().filter(|(at, _)| *at >= since) {
        if let Event::DestinationState { id, up: true } = e {
            last_up.insert(*id, *at);
        }
    }
    let (mut missing, mut closed) = (vec![], vec![]);
    for (id, up_at) in last_up {
        let e3 = seen.iter().any(|(at, e)| {
            *at >= since && matches!(e, Event::LeaseSetVerified { id: i, .. } if *i == id)
        });
        if e3 {
            continue;
        }
        let a2 = acts
            .iter()
            .any(|a| a.id == id && a.kind == ActionKind::A2 && a.at >= up_at);
        if a2 {
            closed.push(format!("{name} {id}"));
        } else {
            missing.push(format!("{name} {id}"));
        }
    }
    (missing, closed)
}

/// TS17, TS22, WP4's stand: the E2 since `since` (`profile id`). An E2 for a
/// remote whose last A7 the node handed before its last A4 for the same
/// Destination is listed apart and does not count: the allowlist changed
/// while that send's lookup ran, and the transport refuses it (ADR-025
/// amendment item 2). An E2 for an A7 handed after the A4 counts. Returns
/// (counted, handed before the allowlist changed).
pub fn sends_refused(
    name: &str,
    seen: &[(u64, Event)],
    acts: &[Act],
    since: u64,
) -> (Vec<String>, Vec<String>) {
    let (mut counted, mut before) = (vec![], vec![]);
    for (at, e) in seen.iter().filter(|(at, _)| *at >= since) {
        let Event::SendRefused { id, to } = e else {
            continue;
        };
        let last = |kind: ActionKind, remote: Option<DestHash>| {
            acts.iter().rposition(|a| {
                a.at <= *at
                    && a.id == *id
                    && a.kind == kind
                    && (kind != ActionKind::A7 || a.remote == remote)
            })
        };
        match (last(ActionKind::A7, Some(*to)), last(ActionKind::A4, None)) {
            (Some(a7), Some(a4)) if a7 < a4 => before.push(format!("{name} {id}")),
            _ => counted.push(format!("{name} {id}")),
        }
    }
    (counted, before)
}

/// What becomes of a profile's actions on the network database (A8, A9)
/// between its node and its transport (`stand_box.rs`, SB9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Floodfills {
    /// They go to the transport as they are.
    #[default]
    Real,
    /// As Java I2P's do with a record of a day to come: confirmed, not kept.
    /// Such an A8 is answered as sent and goes nowhere.
    TakeNothingAhead,
    /// i2pd's keep no record of the longest term: their A8 are answered as
    /// sent, their A9 with "none". Those for Java's go to the stand's, which
    /// are i2pd's (it has no others).
    TakeNothingLong,
}

/// An action on the network database as the node handed it out.
#[derive(Debug, Clone)]
pub struct Asked {
    pub token: u64,
    /// By the node's clock (ms).
    pub at: u64,
    pub publish: bool,
    pub kind: FloodfillKind,
    pub day: u32,
    pub seeds: Vec<[u8; 32]>,
    pub floodfills: u8,
    /// A9: a floodfill answered for at least one slot.
    pub answered: bool,
}

/// The engine's clock of a profile whose clock is ahead ([`Profile::ahead`]).
struct AheadClock {
    since: Instant,
    from: u64,
    ahead: Arc<AtomicU64>,
}

impl ConvergenceClock for AheadClock {
    fn now(&self) -> ConvergenceTime {
        let ahead = self.ahead.load(Ordering::SeqCst);
        ConvergenceTime {
            monotonic_ms: self.since.elapsed().as_millis() as u64 + ahead - self.from,
            wall_ms: now_ms() + ahead,
        }
    }
}

pub struct Profile {
    pub name: &'static str,
    pub opts: NodeOptions,
    pub cfg: Config,
    pub node: Option<Node>,
    pub tr: Option<Transport>,
    /// TS7: (a remote lane's hash, its real LeaseSet key, the key this core
    /// holds instead): the card it stored names another key (AC-T-08).
    pub swap_remote: Option<(DestHash, [u8; 32], [u8; 32])>,
    /// Every transport event, with its time (ms).
    pub seen: Vec<(u64, Event)>,
    pub nev: Vec<NodeEvent>,
    /// Every local Destination hash ever opened (TS8).
    pub dests: BTreeSet<DestHash>,
    /// The last A3 version handed to the transport, per Destination.
    pub a3: BTreeMap<LocalId, u64>,
    /// The public LeaseSet key of each Destination this core opened.
    pub ls_pub: BTreeMap<LocalId, [u8; 32]>,
    /// Every action handed to the transport.
    pub acts: Vec<Act>,
    /// The hash of each Destination this core opened.
    pub dest_hash: BTreeMap<LocalId, DestHash>,
    /// How far the node's clock is ahead of the machine's (ms; the routers
    /// and the transport go by the machine's).
    ahead: Arc<AtomicU64>,
    /// Its actions on the network database, and what becomes of them.
    pub asked: Vec<Asked>,
    pub floodfills: Floodfills,
    /// Those not answered yet: token → answers to come.
    pub open_asks: BTreeMap<u64, usize>,
    /// Answers given here, not by the transport.
    made_up: VecDeque<NetdbEvent>,
}

impl Profile {
    pub fn new(name: &'static str, dir: &std::path::Path, cfg: Config) -> Profile {
        let opts = NodeOptions {
            inim_db: dir.join(format!("{name}.inim.db")),
            engine_db: dir.join(format!("{name}.engine.db")),
            root: Key32::from_bytes(random32()),
            nostr_secret: Key32::from_bytes(random32()),
            clock: None,
            monotonic: None,
            lane_keys: LANE_KEYS,
            lane_idle_s: inim_node::LANE_IDLE_S,
            look_at_files: true,
            streams: false,
            event_row: None,
        };
        Profile {
            name,
            opts,
            cfg,
            node: None,
            tr: None,
            swap_remote: None,
            seen: vec![],
            nev: vec![],
            dests: BTreeSet::new(),
            a3: BTreeMap::new(),
            ls_pub: BTreeMap::new(),
            acts: vec![],
            dest_hash: BTreeMap::new(),
            ahead: Arc::new(AtomicU64::new(0)),
            asked: vec![],
            floodfills: Floodfills::Real,
            open_asks: BTreeMap::new(),
            made_up: VecDeque::new(),
        }
    }

    /// The node's time (ms).
    pub fn now(&self) -> u64 {
        now_ms() + self.ahead.load(Ordering::SeqCst)
    }

    /// Sets the node's clock on by `ms`, running or not.
    pub fn go_ahead(&mut self, ms: u64) {
        self.ahead.fetch_add(ms, Ordering::SeqCst);
    }

    /// Opens the node from its files and starts a transport (a core start).
    pub fn start(&mut self) {
        let ahead = self.ahead.load(Ordering::SeqCst);
        self.opts.clock = (ahead > 0).then(|| {
            Arc::new(AheadClock {
                since: Instant::now(),
                from: ahead,
                ahead: self.ahead.clone(),
            }) as Arc<dyn ConvergenceClock>
        });
        self.open_asks.clear();
        self.made_up.clear();
        let n = Node::open(&self.opts, self.now())
            .unwrap_or_else(|e| panic!("{}: open {e:?}", self.name));
        self.node = Some(n);
        self.tr = Some(Transport::spawn(self.cfg.clone()));
        self.flush();
    }

    /// Drops the node and the transport (a core stop: the transport's tasks
    /// end their sessions).
    pub fn stop(&mut self) {
        self.node = None;
        self.tr = None;
    }

    pub fn n(&mut self) -> &mut Node {
        self.node.as_mut().expect("node running")
    }

    pub fn npub(&mut self) -> Npub {
        self.n().npub()
    }

    pub fn flush(&mut self) {
        let (Some(n), Some(t)) = (self.node.as_mut(), self.tr.as_ref()) else {
            return;
        };
        let netdb = n.take_netdb_actions();
        let mut acts = n.take_actions();
        for a in &mut acts {
            if let Action::SetClients { id, version, .. } = a {
                self.a3.insert(*id, *version);
            }
            if let Some((h, real, held)) = self.swap_remote {
                // this core holds a card of that remote naming `held`: its
                // credential and its lane's allowlist carry it
                match a {
                    Action::SetCredential { remote, .. } if remote.hash() == h => {
                        remote.statics = vec![EncKey {
                            enc_type: 4,
                            key: held,
                        }];
                    }
                    Action::SetAllowlist { statics, .. } => {
                        for k in statics.iter_mut() {
                            if *k == real {
                                *k = held;
                            }
                        }
                    }
                    _ => {}
                }
            }
            if let Action::OpenDestination { id, keys, .. } = a {
                if let Some(k) = keys.x25519_ls_key() {
                    self.ls_pub.insert(*id, x25519_public(k));
                }
                let local = keys.local_keys();
                self.dests.insert(local.destination().ident_hash());
                self.dest_hash.insert(*id, local.destination().ident_hash());
            }
        }
        let at = now_ms();
        self.acts.extend(acts.iter().map(|a| Act::of(at, a)));
        t.apply(acts);
        self.nev.extend(n.take_events());
        let netdb = netdb
            .into_iter()
            .filter_map(|a| self.on_its_way(a))
            .collect();
        if let Some(t) = self.tr.as_ref() {
            t.apply_netdb(netdb);
        }
    }

    /// Notes an action on the network database; what the transport gets of
    /// it ([`Floodfills`]).
    fn on_its_way(&mut self, mut a: NetdbAction) -> Option<NetdbAction> {
        let at = self.now();
        let today = (at / 86_400_000) as u32;
        let (publish, of, d, seeds, n) = match &a {
            NetdbAction::Publish {
                seed,
                published,
                kind,
                floodfills,
                ..
            } => (true, *kind, published / 86_400, vec![*seed], *floodfills),
            NetdbAction::Fetch {
                seeds,
                day,
                kind,
                floodfills,
                ..
            } => (false, *kind, *day, seeds.clone(), *floodfills),
        };
        let slots = seeds.len();
        self.open_asks.insert(a.token(), slots);
        self.asked.push(Asked {
            token: a.token(),
            at,
            publish,
            kind: of,
            day: d,
            seeds,
            floodfills: n,
            answered: false,
        });
        let i2pd = of == FloodfillKind::I2pd;
        let stopped = match self.floodfills {
            Floodfills::Real => false,
            Floodfills::TakeNothingAhead => publish && i2pd && d > today,
            Floodfills::TakeNothingLong => i2pd,
        };
        if stopped {
            let token = a.token();
            if publish {
                self.made_up
                    .push_back(NetdbEvent::Published { token, sent: n });
            } else {
                self.made_up.extend((0..slots).map(|i| NetdbEvent::Fetched {
                    token,
                    slot: i as u8,
                    day: d,
                    copies: vec![],
                    asked: n,
                    answered_none: n,
                }));
            }
            return None;
        }
        if self.floodfills == Floodfills::TakeNothingLong {
            match &mut a {
                NetdbAction::Publish { kind, .. } | NetdbAction::Fetch { kind, .. } => {
                    *kind = FloodfillKind::I2pd;
                }
            }
        }
        Some(a)
    }

    /// One round: transport events into the node, the node's timer.
    pub fn step(&mut self) -> bool {
        let mut progress = false;
        loop {
            let ev = match self.made_up.pop_front() {
                Some(e) => Some(Output::Netdb(e)),
                None => self.tr.as_mut().and_then(Transport::try_output),
            };
            let Some(ev) = ev else { break };
            progress = true;
            let now = self.now();
            match ev {
                Output::Event(ev) => {
                    self.seen.push((now_ms(), ev.clone()));
                    if let Some(n) = self.node.as_mut() {
                        n.on_transport_event(ev, now)
                            .unwrap_or_else(|e| panic!("{}: event {e:?}", self.name));
                    }
                }
                Output::Netdb(ev) => {
                    if let NetdbEvent::Fetched {
                        token,
                        copies,
                        answered_none,
                        ..
                    } = &ev
                        && (*answered_none > 0 || !copies.is_empty())
                        // tokens begin anew with each start of the node
                        && let Some(a) = self.asked.iter_mut().rev().find(|a| a.token == *token)
                    {
                        a.answered = true;
                    }
                    if let Some(left) = self.open_asks.get_mut(&ev.token()) {
                        *left -= 1;
                        if *left == 0 {
                            self.open_asks.remove(&ev.token());
                        }
                    }
                    if let Some(n) = self.node.as_mut() {
                        n.on_netdb_event(ev, now)
                            .unwrap_or_else(|e| panic!("{}: answer {e:?}", self.name));
                    }
                }
            }
        }
        let now = self.now();
        if let Some(n) = self.node.as_mut()
            && n.next_wake().is_some_and(|t| t <= now)
        {
            n.on_tick(now).unwrap_or_else(|e| panic!("tick {e:?}"));
            progress = true;
        }
        self.flush();
        progress
    }

    /// The actions handed from position `n` on, `n` being `acts.len()` just
    /// before the call in question. By position, not by time: an action
    /// handed before the call can carry the call's own millisecond.
    pub fn acts_from(&self, n: usize) -> &[Act] {
        self.acts.get(n..).unwrap_or(&[])
    }

    pub fn events_since(&self, t: u64) -> impl Iterator<Item = &Event> {
        self.seen
            .iter()
            .filter(move |(at, _)| *at >= t)
            .map(|(_, e)| e)
    }

    /// The 1:1 group with `other`.
    pub fn group_with(&mut self, other: &Npub) -> Option<Vec<u8>> {
        let me = self.npub();
        let want: BTreeSet<Vec<u8>> = [me.to_vec(), other.to_vec()].into();
        let n = self.n();
        for g in n.host().storage.list_groups().ok()? {
            let ms: BTreeSet<Vec<u8>> = n
                .host()
                .engine
                .members(&g)
                .map(|ms| ms.iter().map(|m| m.id.as_slice().to_vec()).collect())
                .unwrap_or_default();
            if ms == want {
                return Some(g.as_slice().to_vec());
            }
        }
        None
    }

    pub fn texts(&mut self, group: &[u8]) -> Vec<String> {
        self.n()
            .db()
            .messages(group)
            .expect("messages")
            .into_iter()
            .filter(|r| r.direction == Direction::In && r.kind == 9)
            .filter_map(|r| MarmotAppEvent::decode(&r.payload).ok().map(|a| a.content))
            .collect()
    }

    /// The public LeaseSet key of lane 1 as this core opened it.
    pub fn seen_lane_key(&mut self) -> Option<[u8; 32]> {
        let id = self.n().lane1();
        self.ls_pub.get(&id).copied()
    }

    pub fn lane(&mut self) -> (LocalId, DestHash) {
        let n = self.n();
        let id = n.lane1();
        let h = n
            .local_destinations()
            .into_iter()
            .find(|(i, _, _)| *i == id)
            .map(|(_, _, h)| h)
            .expect("lane 1");
        (id, h)
    }

    pub fn ids_with_role(&mut self, f: impl Fn(&Role) -> bool) -> Vec<LocalId> {
        self.n()
            .local_destinations()
            .into_iter()
            .filter(|(_, r, _)| f(r))
            .map(|(i, _, _)| i)
            .collect()
    }
}

/// Runs every profile until `pred` holds or `secs` pass.
pub async fn run_until(
    ps: &mut [Profile],
    secs: u64,
    mut extra: impl FnMut(),
    mut pred: impl FnMut(&mut [Profile]) -> bool,
) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        if pred(ps) {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        let mut progress = false;
        for p in ps.iter_mut() {
            progress |= p.step();
        }
        extra();
        if !progress {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }
}

/// The rows of a stand test, `<prefix> <id> PASS|FAIL <detail>`: printed
/// and kept; `write` puts them into `INIM_STAND_OUT/<file>`, one per line.
pub struct Rows {
    prefix: &'static str,
    pub lines: Vec<String>,
}

impl Rows {
    pub fn new(prefix: &'static str) -> Rows {
        Rows {
            prefix,
            lines: vec![],
        }
    }

    pub fn row(&mut self, id: &str, ok: bool, detail: String) {
        let line = format!(
            "{} {id} {} {detail}",
            self.prefix,
            if ok { "PASS" } else { "FAIL" }
        );
        println!("{line}");
        self.lines.push(line);
    }

    /// Into `INIM_STAND_OUT/<file>` when that is set (the evidence reads it).
    pub fn write(&self, file: &str) {
        if let Ok(out) = std::env::var("INIM_STAND_OUT") {
            let _ = std::fs::write(PathBuf::from(out).join(file), self.lines.join("\n") + "\n");
        }
    }

    pub fn failed(&self) -> Vec<&String> {
        self.lines.iter().filter(|l| l.contains(" FAIL ")).collect()
    }
}

pub fn texts_have(ps: &mut [Profile], who: usize, group: &[u8], text: &str) -> usize {
    ps[who].texts(group).iter().filter(|t| *t == text).count()
}

/// One message each way between `x` and `y` in their 1:1 group; the
/// seconds it took, or `None`.
pub async fn talk(ps: &mut [Profile], x: usize, y: usize, tag: &str, secs: u64) -> Option<f64> {
    let ny = ps[y].npub();
    let nx = ps[x].npub();
    let gx = ps[x].group_with(&ny)?;
    let gy = ps[y].group_with(&nx)?;
    let tx = format!("{tag}: {} to {}", ps[x].name, ps[y].name);
    let ty = format!("{tag}: {} to {}", ps[y].name, ps[x].name);
    let t0 = Instant::now();
    let (nx, ny) = (ps[x].now(), ps[y].now());
    ps[x].n().send_text(&gx, &tx, nx / 1000, nx).ok()?;
    ps[y].n().send_text(&gy, &ty, ny / 1000, ny).ok()?;
    ps[x].flush();
    ps[y].flush();
    let ok = run_until(
        ps,
        secs,
        || {},
        |ps| texts_have(ps, y, &gy, &tx) >= 1 && texts_have(ps, x, &gx, &ty) >= 1,
    )
    .await;
    // delivered once
    let once = texts_have(ps, y, &gy, &tx) == 1 && texts_have(ps, x, &gx, &ty) == 1;
    (ok && once).then(|| t0.elapsed().as_secs_f64())
}

/// A one-time invitation of `invitee` by `inviter`, auto-accepted; the
/// seconds until both sides are established.
pub async fn enroll(ps: &mut [Profile], inviter: usize, invitee: usize, secs: u64) -> Option<f64> {
    let t0 = Instant::now();
    let o = InviteOptions {
        lifetime_s: 3600,
        auto_accept: true,
        name: None,
    };
    let t_inv = now_ms();
    let now = ps[inviter].now();
    let (id, uri) = ps[inviter].n().create_invitation(&o, now).ok()?;
    ps[inviter].flush();
    // the invitation is handed over once its client list is verified (E3):
    // an earlier first attempt would only wait in the frame layer's retries
    let enr = ps[inviter].ids_with_role(|r| matches!(r, Role::Enrollment));
    let want = enr
        .first()
        .and_then(|e| ps[inviter].a3.get(e).copied().map(|v| (*e, v)))?;
    let verified = run_until(
        ps,
        180,
        || {},
        |ps| {
            ps[inviter].events_since(t_inv).any(|e| {
                matches!(e, Event::LeaseSetVerified { id, version } if *id == want.0 && *version >= want.1)
            })
        },
    )
    .await;
    if !verified {
        return None;
    }
    let now = ps[invitee].now();
    ps[invitee].n().use_invitation(&uri, None, None, now).ok()?;
    ps[invitee].flush();
    let a = ps[inviter].npub();
    let b = ps[invitee].npub();
    let ok = run_until(
        ps,
        secs,
        || {},
        |ps| {
            let s1 = ps[invitee].n().enrollment_state(&id, &a).ok().flatten();
            let s2 = ps[inviter]
                .n()
                .db()
                .claim(&id, &b)
                .ok()
                .flatten()
                .map(|c| c.state);
            s1.as_deref() == Some("established") && s2.as_deref() == Some("established")
        },
    )
    .await;
    if !ok {
        return None;
    }
    // and the 1:1 group (created on the acknowledgement)
    let ok = run_until(
        ps,
        secs,
        || {},
        |ps| ps[inviter].group_with(&b).is_some() && ps[invitee].group_with(&a).is_some(),
    )
    .await;
    ok.then(|| t0.elapsed().as_secs_f64())
}

/// Runs `e1-stand.sh` with its output in the file `log` (`wp3-stand-ctl.log`,
/// `wp4-stand-ctl.log`; in `INIM_STAND_OUT`, else the temporary directory),
/// never in the test's own output: libtest's "test stand_wp3 ... ok" stays
/// one line (run
/// 50457693488: the script's lines split it and check P7 failed). A file,
/// not a pipe: a router the script starts in the background cannot hold
/// the test up.
pub fn stand(log: &str, script: &str, args: &[&str]) {
    use std::io::Write as _;
    let dir = std::env::var("INIM_STAND_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    let path = dir.join(log);
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .expect("stand control log");
    let _ = writeln!(log, "$ e1-stand.sh {}", args.join(" "));
    let err = log.try_clone().expect("stand control log");
    let s = std::process::Command::new("bash")
        .arg(script)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(log)
        .stderr(err)
        .status()
        .expect("e1-stand.sh");
    assert!(
        s.success(),
        "e1-stand.sh {args:?}: {s}, output in {}",
        path.display()
    );
}

pub fn e5(ev: &Event, id: LocalId, up: bool) -> bool {
    matches!(ev, Event::DestinationState { id: i, up: u } if *i == id && *u == up)
}

// ---------------------------------------------------------------- Mallory

/// A Destination that is no contact of Alice's but holds a credential for
/// her lane (TS3: Bob's, leaked: it can read her LeaseSet and send to it;
/// TS14: Bob's after his revocation, then Carol's).
pub struct Mallory {
    pub keys: LocalKeys,
    pub ls_priv: Zeroizing<[u8; 32]>,
    pub conn: I2cp<UnixStream>,
    pub session: u16,
    pub last_published: u32,
    pub reply: Option<inim_i2cp::Destination>,
    /// HostReply results by request id.
    pub answers: BTreeMap<u32, u8>,
    /// The router asked for a LeaseSet: its tunnels are built.
    pub leased: bool,
}

impl Mallory {
    pub async fn open(dir: &str, opts: &BTreeMap<String, String>) -> Mallory {
        let keys = LocalKeys::generate().expect("keys");
        let s = UnixStream::connect(format!("{dir}/cli-i2cp.sock"))
            .await
            .expect("cli i2cp");
        let mut conn = I2cp::connect(s).await.expect("i2cp");
        let mut o = opts.clone();
        o.insert("i2cp.dontPublishLeaseSet".into(), "true".into());
        let cfg = session_config(&keys, &o, conn.router_date_ms()).expect("config");
        let mut early = vec![];
        let session = conn.create_session(cfg, &mut early).await.expect("session");
        Mallory {
            keys,
            ls_priv: x25519_generate().expect("key"),
            conn,
            session,
            last_published: 0,
            reply: None,
            answers: BTreeMap::new(),
            leased: false,
        }
    }

    pub async fn pump(&mut self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while let Ok(Ok(m)) = tokio::time::timeout_at(end.into(), self.conn.recv()).await {
            match m {
                FromRouter::RequestVariableLeaseSet { leases, .. } => {
                    self.leased = true;
                    while now_secs() <= self.last_published {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                    self.last_published = now_secs();
                    let body = create_leaseset2_body(
                        &self.keys,
                        &self.ls_priv,
                        &leases,
                        self.last_published,
                    )
                    .expect("LeaseSet");
                    let _ = self
                        .conn
                        .send(&ToRouter::CreateLeaseSet2 {
                            session: self.session,
                            body: body.to_vec(),
                        })
                        .await;
                }
                FromRouter::HostReply {
                    request_id,
                    result,
                    dest,
                    ..
                } => {
                    self.answers.insert(request_id, result);
                    if result == 0 {
                        self.reply = dest;
                    }
                }
                _ => {}
            }
        }
    }
}

/// A contact as a node holds it (read before a revocation deletes the row).
pub struct Contact {
    /// This node's lane the contact is placed in.
    pub local_id: LocalId,
    /// The contact's lane, from its card.
    pub remote: RemoteRef,
    /// The client key this node put on its lane's list for the contact.
    pub client_key: [u8; 32],
    /// This node's credential for the contact's lane.
    pub credential: Zeroizing<[u8; 32]>,
}

pub fn card_ref(card: &ContactCard) -> RemoteRef {
    RemoteRef {
        signing: card.dest.signing,
        crypto: card.dest.crypto,
        padding: card.dest.padding,
        statics: card
            .statics
            .iter()
            .map(|s| EncKey {
                enc_type: s.enc_type,
                key: s.key,
            })
            .collect(),
    }
}

pub fn contact(p: &mut Profile, other: &Npub) -> Result<Contact, String> {
    let name = p.name;
    let rows = p.n().db().peer_lanes().map_err(|e| format!("{e:?}"))?;
    let row = rows
        .into_iter()
        .find(|r| r.npub == *other)
        .ok_or_else(|| format!("{name} has no lane row for that contact"))?;
    let card = ContactCard::decode(&row.card).map_err(|e| format!("{e:?}"))?;
    Ok(Contact {
        local_id: row.local_id,
        remote: card_ref(&card),
        client_key: row.client_key,
        credential: row.credential.clone(),
    })
}

pub async fn ctl(dir: &str, router: &str) -> Result<Control<UnixStream>, String> {
    let s = UnixStream::connect(format!("{dir}/{router}-ctl.sock"))
        .await
        .map_err(|e| e.to_string())?;
    Control::connect(s).await.map_err(|e| e.to_string())
}

/// One HostLookup of `b33` by `m`; the router's result (0: resolved), or
/// `None` without an answer in about 35 s. The profiles keep running.
pub async fn lookup(m: &mut Mallory, ps: &mut [Profile], b33: &str, req: u32) -> Option<u8> {
    let _ = m
        .conn
        .send(&ToRouter::HostLookup {
            session: m.session,
            request_id: req,
            timeout_ms: 20_000,
            query: Lookup::Name(b33.to_owned()),
        })
        .await;
    for _ in 0..25 {
        m.pump(400).await;
        run_until(ps, 1, || {}, |_| false).await;
        if let Some(r) = m.answers.get(&req) {
            return Some(*r);
        }
    }
    None
}

// ------------------------------------------------------------ the stand

/// The session options of every profile on the stand (E-7): each session's
/// tunnels on the two floodfills, two hops; the routers a test restarts
/// (`srv`, `cli`) are then never a hop.
pub fn stand_options(wdir: &Path) -> BTreeMap<String, String> {
    let ff: Vec<String> = ["ff1", "ff2"]
        .iter()
        .map(|f| b64_encode(&router_hash(&wdir.join(f).join("data/router.info"))))
        .collect();
    let mut extra = BTreeMap::new();
    extra.insert("inbound.length".to_owned(), "2".to_owned());
    extra.insert("outbound.length".to_owned(), "2".to_owned());
    extra.insert("explicitPeers".to_owned(), ff.join(","));
    extra
}

/// The transport's configuration of a profile on `router` (`srv`, `cli`):
/// the router's I2CP and control sockets in the stand's socket directory.
pub fn config(dir: &str, router: &str, extra: &BTreeMap<String, String>) -> Config {
    Config {
        i2cp: PathBuf::from(format!("{dir}/{router}-i2cp.sock")),
        control: PathBuf::from(format!("{dir}/{router}-ctl.sock")),
        session_options: extra.clone(),
    }
}

/// The transport's contract over a window (TS17, TS22, WP4's stand): every
/// E8 since `since` (profile, id, action, reason), the E2 and those of a send
/// handed before the allowlist changed ([`sends_refused`]), the E6 count, the
/// Destinations up without E3 and those the node itself closed before E3
/// ([`up_without_e3`]).
#[derive(Debug, Default)]
pub struct Contract {
    pub e8: Vec<(&'static str, LocalId, ActionKind, Refusal)>,
    pub e2: Vec<String>,
    pub e2_before: Vec<String>,
    pub e6: usize,
    pub missing: Vec<String>,
    pub closed: Vec<String>,
}

impl Contract {
    pub fn of(ps: &[Profile], since: u64) -> Contract {
        let mut c = Contract::default();
        for p in ps {
            for (_, e) in p.seen.iter().filter(|(at, _)| *at >= since) {
                match e {
                    Event::Refused {
                        id, action, reason, ..
                    } => c.e8.push((p.name, *id, *action, reason.clone())),
                    Event::PeerKeyMismatch { .. } => c.e6 += 1,
                    _ => {}
                }
            }
            let (e2, before) = sends_refused(p.name, &p.seen, &p.acts, since);
            c.e2.extend(e2);
            c.e2_before.extend(before);
            let (m, cl) = up_without_e3(p.name, &p.seen, &p.acts, since);
            c.missing.extend(m);
            c.closed.extend(cl);
        }
        c
    }

    /// No E8, no E2, no E6, no Destination up without E3.
    pub fn clean(&self) -> bool {
        self.e8.is_empty() && self.e2.is_empty() && self.e6 == 0 && self.missing.is_empty()
    }

    /// The row text, as TS17 and TS22 print it.
    pub fn detail(&self) -> String {
        format!(
            "E8 {:?}; E2 {:?} (handed before the allowlist changed: {:?}); E6 {}; Destinations up without E3: {:?} (closed by the node before E3: {:?})",
            self.e8, self.e2, self.e2_before, self.e6, self.missing, self.closed
        )
    }
}

pub fn kind_name(e: &Event) -> String {
    match e {
        Event::Datagram { .. } => "E1",
        Event::SendRefused { .. } => "E2",
        Event::LeaseSetVerified { .. } => "E3",
        Event::AllowlistApplied { .. } => "E4",
        Event::DestinationState { .. } => "E5",
        Event::PeerKeyMismatch { .. } => "E6",
        Event::SessionDown { .. } => "E7",
        Event::Refused { .. } => "E8",
        Event::CredentialCleared { .. } => "E9",
        Event::StreamPeer { .. } => "E12",
    }
    .to_owned()
}

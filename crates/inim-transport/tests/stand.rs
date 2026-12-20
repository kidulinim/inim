//! Phase 4 WP3 patches 1b, 1c and 2 on the fork stand (four loopback
//! routers, `e1-stand.sh`, started by `crates/ci/p4-stand.sh`): profiles —
//! Alice on `srv`, Bob, Carol and (from TS18) Dave on `cli` — each an
//! `inim-node` with `inim-transport`, driven as `inimd` will drive them.
//! Rows TS1 … TS10 (patch 1b), TS11 … TS17 (patch 1c: Alice revokes Bob)
//! and TS18 … TS22 (patch 2: Dave in Alice's lane 2) of
//! docs/plans/p4-test-matrix.md. Ignored by default; needs
//!
//! - `INIM_STAND_SOCKDIR`: the stand's socket directory;
//! - `INIM_STAND_WDIR`: the stand's directory (router.info files, logs);
//! - `INIM_STAND_SCRIPT`: `e1-stand.sh` (halt / relaunch of a router);
//! - optional `INIM_STAND_OUT`: directory for `p4-wp3.txt`, one line per row.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use inim_core::Key32;
use inim_i2cp::base::b64_encode;
use inim_i2cp::client::I2cp;
use inim_i2cp::control::Control;
use inim_i2cp::datagram::{self, PROTOCOL_DATAGRAM2};
use inim_i2cp::keys::{LocalKeys, x25519_generate, x25519_public};
use inim_i2cp::ls2::{create_leaseset2_body, now_secs};
use inim_i2cp::msg::{FromRouter, Lookup, ToRouter, session_config};
use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::cgka_traits::storage::GroupStorage;
use inim_node::db::Direction;
use inim_node::{
    InviteOptions, LANE_KEYS, Node, NodeError, NodeEvent, NodeOptions, Npub, RevocationState,
};
use inim_transport::{Config, Transport};
use inim_transport_api::{
    Action, ActionKind, DestHash, DownReason, EncKey, Event, Kind, LocalId, Refusal, RemoteRef,
    Role,
};
use inim_wire::contact::ContactCard;
use sha2::{Digest, Sha256};
use tokio::net::UnixStream;
use zeroize::Zeroizing;

fn env(k: &str) -> String {
    std::env::var(k)
        .unwrap_or_else(|_| panic!("{k} is not set (run through crates/ci/p4-stand.sh)"))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn random32() -> [u8; 32] {
    *x25519_generate().expect("random")
}

/// A router's identity hash from its `router.info` (identity = 387 bytes
/// plus the certificate payload).
fn router_hash(path: &PathBuf) -> [u8; 32] {
    let d = std::fs::read(path).expect("router.info");
    let n = 387 + usize::from(u16::from_be_bytes([d[385], d[386]]));
    Sha256::digest(&d[..n]).into()
}

// ------------------------------------------------------------- profiles

/// An action as handed to the transport (patch 1c reads the order and the
/// contents of a revocation's actions).
#[derive(Debug, Clone)]
struct Act {
    at: u64,
    kind: ActionKind,
    id: LocalId,
    version: Option<u64>,
    /// A5: the remote's hash; A6: the remote hash; A7: the target.
    remote: Option<DestHash>,
    /// A3: the client keys; A4: the statics.
    keys: Vec<[u8; 32]>,
    /// A1: the role.
    role: Option<Role>,
}

impl Act {
    fn of(at: u64, a: &Action) -> Act {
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
fn up_without_e3(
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

#[test]
fn up_without_e3_rule() {
    let up = |at, id| (at, Event::DestinationState { id, up: true });
    let e3 = |at, id| (at, Event::LeaseSetVerified { id, version: 1 });
    let a2 = |at, id| Act {
        at,
        kind: ActionKind::A2,
        id,
        version: None,
        remote: None,
        keys: vec![],
        role: None,
    };
    // 1: up, E3 · 2: up, closed by the node · 3: up, nothing · 4: closed,
    // then up again without E3 · 5: up before `since` only · 6: E3 before
    // `since`, up after
    let seen = vec![
        up(50, 5),
        e3(60, 6),
        up(100, 1),
        e3(110, 1),
        up(100, 2),
        up(100, 3),
        up(120, 4),
        up(130, 6),
    ];
    let acts = vec![a2(105, 2), a2(110, 4)];
    let (missing, closed) = up_without_e3("alice", &seen, &acts, 100);
    assert_eq!(missing, ["alice 3", "alice 4", "alice 6"]);
    assert_eq!(closed, ["alice 2"]);
    let (missing, closed) = up_without_e3("alice", &seen, &[], 0);
    assert_eq!(missing, ["alice 2", "alice 3", "alice 4", "alice 5"]);
    assert!(closed.is_empty());
}

struct Profile {
    name: &'static str,
    opts: NodeOptions,
    cfg: Config,
    node: Option<Node>,
    tr: Option<Transport>,
    /// TS7: (a remote lane's hash, its real LeaseSet key, the key this core
    /// holds instead): the card it stored names another key (AC-T-08).
    swap_remote: Option<(DestHash, [u8; 32], [u8; 32])>,
    /// Every transport event, with its time (ms).
    seen: Vec<(u64, Event)>,
    nev: Vec<NodeEvent>,
    /// Every local Destination hash ever opened (TS8).
    dests: BTreeSet<DestHash>,
    /// The last A3 version handed to the transport, per Destination.
    a3: BTreeMap<LocalId, u64>,
    /// The public LeaseSet key of each Destination this core opened.
    ls_pub: BTreeMap<LocalId, [u8; 32]>,
    /// Every action handed to the transport.
    acts: Vec<Act>,
    /// The hash of each Destination this core opened.
    dest_hash: BTreeMap<LocalId, DestHash>,
}

impl Profile {
    fn new(name: &'static str, dir: &std::path::Path, cfg: Config) -> Profile {
        let opts = NodeOptions {
            inim_db: dir.join(format!("{name}.inim.db")),
            engine_db: dir.join(format!("{name}.engine.db")),
            root: Key32::from_bytes(random32()),
            nostr_secret: Key32::from_bytes(random32()),
            clock: None,
            monotonic: None,
            lane_keys: LANE_KEYS,
            lane_idle_s: inim_node::LANE_IDLE_S,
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
        }
    }

    /// Opens the node from its files and starts a transport (a core start).
    fn start(&mut self) {
        let n = Node::open(&self.opts, now_ms())
            .unwrap_or_else(|e| panic!("{}: open {e:?}", self.name));
        self.node = Some(n);
        self.tr = Some(Transport::spawn(self.cfg.clone()));
        self.flush();
    }

    /// Drops the node and the transport (a core stop: the transport's tasks
    /// end their sessions).
    fn stop(&mut self) {
        self.node = None;
        self.tr = None;
    }

    fn n(&mut self) -> &mut Node {
        self.node.as_mut().expect("node running")
    }

    fn npub(&mut self) -> Npub {
        self.n().npub()
    }

    fn flush(&mut self) {
        let (Some(n), Some(t)) = (self.node.as_mut(), self.tr.as_ref()) else {
            return;
        };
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
    }

    /// One round: transport events into the node, the node's timer.
    fn step(&mut self) -> bool {
        let mut progress = false;
        loop {
            let ev = match self.tr.as_mut() {
                Some(t) => t.try_event(),
                None => None,
            };
            let Some(ev) = ev else { break };
            progress = true;
            self.seen.push((now_ms(), ev.clone()));
            if let Some(n) = self.node.as_mut() {
                n.on_transport_event(ev, now_ms())
                    .unwrap_or_else(|e| panic!("{}: event {e:?}", self.name));
            }
        }
        if let Some(n) = self.node.as_mut()
            && n.next_wake().is_some_and(|t| t <= now_ms())
        {
            n.on_tick(now_ms()).unwrap_or_else(|e| panic!("tick {e:?}"));
            progress = true;
        }
        self.flush();
        progress
    }

    fn events_since(&self, t: u64) -> impl Iterator<Item = &Event> {
        self.seen
            .iter()
            .filter(move |(at, _)| *at >= t)
            .map(|(_, e)| e)
    }

    /// The 1:1 group with `other`.
    fn group_with(&mut self, other: &Npub) -> Option<Vec<u8>> {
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

    fn texts(&mut self, group: &[u8]) -> Vec<String> {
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
    fn seen_lane_key(&mut self) -> Option<[u8; 32]> {
        let id = self.n().lane1();
        self.ls_pub.get(&id).copied()
    }

    fn lane(&mut self) -> (LocalId, DestHash) {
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

    fn ids_with_role(&mut self, f: impl Fn(&Role) -> bool) -> Vec<LocalId> {
        self.n()
            .local_destinations()
            .into_iter()
            .filter(|(_, r, _)| f(r))
            .map(|(i, _, _)| i)
            .collect()
    }
}

/// Runs every profile until `pred` holds or `secs` pass.
async fn run_until(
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

struct Rows(Vec<String>);

impl Rows {
    fn row(&mut self, id: &str, ok: bool, detail: String) {
        let line = format!("WP3 {id} {} {detail}", if ok { "PASS" } else { "FAIL" });
        println!("{line}");
        self.0.push(line);
    }
}

const A: usize = 0;
const B: usize = 1;
const C: usize = 2;
const D: usize = 3;
/// The lane idle time of TS18 … TS21 (s).
const LANE_IDLE_TEST_S: u64 = 60;

fn texts_have(ps: &mut [Profile], who: usize, group: &[u8], text: &str) -> usize {
    ps[who].texts(group).iter().filter(|t| *t == text).count()
}

/// One message each way between `x` and `y` in their 1:1 group; the
/// seconds it took, or `None`.
async fn talk(ps: &mut [Profile], x: usize, y: usize, tag: &str, secs: u64) -> Option<f64> {
    let ny = ps[y].npub();
    let nx = ps[x].npub();
    let gx = ps[x].group_with(&ny)?;
    let gy = ps[y].group_with(&nx)?;
    let tx = format!("{tag}: {} to {}", ps[x].name, ps[y].name);
    let ty = format!("{tag}: {} to {}", ps[y].name, ps[x].name);
    let t0 = Instant::now();
    let s = now_ms() / 1000;
    ps[x].n().send_text(&gx, &tx, s, now_ms()).ok()?;
    ps[y].n().send_text(&gy, &ty, s, now_ms()).ok()?;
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
async fn enroll(ps: &mut [Profile], inviter: usize, invitee: usize, secs: u64) -> Option<f64> {
    let t0 = Instant::now();
    let o = InviteOptions {
        lifetime_s: 3600,
        auto_accept: true,
        name: None,
    };
    let t_inv = now_ms();
    let (id, uri) = ps[inviter].n().create_invitation(&o, now_ms()).ok()?;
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
    ps[invitee]
        .n()
        .use_invitation(&uri, None, None, now_ms())
        .ok()?;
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

/// Runs `e1-stand.sh` with its output in `wp3-stand-ctl.log` (in
/// `INIM_STAND_OUT`, else the temporary directory), never in the test's
/// own output: libtest's "test stand_wp3 ... ok" stays one line (run
/// 50457693488: the script's lines split it and check P7 failed). A file,
/// not a pipe: a router the script starts in the background cannot hold
/// the test up.
fn stand(script: &str, args: &[&str]) {
    use std::io::Write as _;
    let dir = std::env::var("INIM_STAND_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    let path = dir.join("wp3-stand-ctl.log");
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .expect("wp3-stand-ctl.log");
    let _ = writeln!(log, "$ e1-stand.sh {}", args.join(" "));
    let err = log.try_clone().expect("wp3-stand-ctl.log");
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

fn e5(ev: &Event, id: LocalId, up: bool) -> bool {
    matches!(ev, Event::DestinationState { id: i, up: u } if *i == id && *u == up)
}

// ---------------------------------------------------------------- Mallory

/// A Destination that is no contact of Alice's but holds a credential for
/// her lane (TS3: Bob's, leaked: it can read her LeaseSet and send to it;
/// TS14: Bob's after his revocation, then Carol's).
struct Mallory {
    keys: LocalKeys,
    ls_priv: Zeroizing<[u8; 32]>,
    conn: I2cp<UnixStream>,
    session: u16,
    last_published: u32,
    reply: Option<inim_i2cp::Destination>,
    /// HostReply results by request id.
    answers: BTreeMap<u32, u8>,
    /// The router asked for a LeaseSet: its tunnels are built.
    leased: bool,
}

impl Mallory {
    async fn open(dir: &str, opts: &BTreeMap<String, String>) -> Mallory {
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

    async fn pump(&mut self, ms: u64) {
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

// ------------------------------------------------------------------- test

#[tokio::test(flavor = "current_thread")]
#[ignore = "needs the fork stand: crates/ci/p4-stand.sh"]
async fn stand_wp3() {
    let dir = env("INIM_STAND_SOCKDIR");
    let wdir = PathBuf::from(env("INIM_STAND_WDIR"));
    let script = env("INIM_STAND_SCRIPT");
    let tmp = std::env::temp_dir().join(format!("inim-p4-wp3-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).expect("tmp");

    // E-7: every session's tunnels on the two floodfills, two hops; the
    // routers restarted here are then never a hop
    let ff: Vec<String> = ["ff1", "ff2"]
        .iter()
        .map(|f| b64_encode(&router_hash(&wdir.join(f).join("data/router.info"))))
        .collect();
    let mut extra = BTreeMap::new();
    extra.insert("inbound.length".to_owned(), "2".to_owned());
    extra.insert("outbound.length".to_owned(), "2".to_owned());
    extra.insert("explicitPeers".to_owned(), ff.join(","));
    let cfg = |r: &str| Config {
        i2cp: PathBuf::from(format!("{dir}/{r}-i2cp.sock")),
        control: PathBuf::from(format!("{dir}/{r}-ctl.sock")),
        session_options: extra.clone(),
    };
    let mut ps = vec![
        Profile::new("alice", &tmp, cfg("srv")),
        Profile::new("bob", &tmp, cfg("cli")),
        Profile::new("carol", &tmp, cfg("cli")),
        // started at TS18 (patch 2)
        Profile::new("dave", &tmp, cfg("cli")),
    ];
    for p in ps.iter_mut().take(D) {
        p.start();
    }
    let mut rows = Rows(vec![]);
    let r = run(&mut ps, &mut rows, &dir, &wdir, &script, &extra).await;
    if let Ok(out) = std::env::var("INIM_STAND_OUT") {
        let _ = std::fs::write(
            PathBuf::from(out).join("p4-wp3.txt"),
            rows.0.join("\n") + "\n",
        );
    }
    for p in ps.iter_mut() {
        let s = p.tr.as_ref().map(Transport::stats).unwrap_or_default();
        println!("stats {}: {s:?}", p.name);
        p.stop();
    }
    let _ = std::fs::remove_dir_all(&tmp);
    if let Err(e) = r {
        panic!("{e}");
    }
    let failed: Vec<&String> = rows.0.iter().filter(|l| l.contains(" FAIL ")).collect();
    assert!(failed.is_empty(), "failed rows: {failed:?}");
}

async fn run(
    ps: &mut [Profile],
    rows: &mut Rows,
    dir: &str,
    wdir: &std::path::Path,
    script: &str,
    extra: &BTreeMap<String, String>,
) -> Result<(), String> {
    let t_start = now_ms();

    // TS1: enrollment over the stand (one-time invitations, auto-accept)
    let ab = enroll(ps, A, B, 420).await;
    let ac = enroll(ps, A, C, 420).await;
    rows.row(
        "TS1",
        ab.is_some() && ac.is_some(),
        format!("alice-bob {ab:?} s, alice-carol {ac:?} s"),
    );
    if ab.is_none() || ac.is_none() {
        return Err("TS1 failed: no contacts for the rows after it".into());
    }

    // TS2: messages both ways, delivered once (AC-T-06: authorized connects)
    let t_ab = talk(ps, A, B, "ts2", 300).await;
    let t_ac = talk(ps, A, C, "ts2", 300).await;
    rows.row(
        "TS2",
        t_ab.is_some() && t_ac.is_some(),
        format!("alice-bob {t_ab:?} s, alice-carol {t_ac:?} s"),
    );

    // TS3: a Destination that is not a contact (with a leaked credential of
    // Alice's lane) reaches nothing; the router's allowlist is the node's
    let a_npub = ps[A].npub();
    let row = ps[B]
        .n()
        .db()
        .peer_lanes()
        .map_err(|e| format!("{e:?}"))?
        .into_iter()
        .find(|r| r.npub == a_npub)
        .ok_or("bob has no lane row for alice")?;
    let card = ContactCard::decode(&row.card).map_err(|e| format!("{e:?}"))?;
    let alice_lane = RemoteRef {
        signing: card.dest.signing,
        crypto: card.dest.crypto,
        padding: card.dest.padding,
        statics: card
            .statics
            .iter()
            .map(|s| inim_transport_api::EncKey {
                enc_type: s.enc_type,
                key: s.key,
            })
            .collect(),
    };
    let (a_lane, a_lane_hash) = ps[A].lane();
    if a_lane_hash != alice_lane.hash() {
        return Err("bob's card of alice is not alice's lane 1".into());
    }
    let mut sctl = Control::connect(
        UnixStream::connect(format!("{dir}/srv-ctl.sock"))
            .await
            .map_err(|e| e.to_string())?,
    )
    .await
    .map_err(|e| e.to_string())?;
    let st0 = sctl.status(&a_lane_hash).await.map_err(|e| e.to_string())?;
    let node_allow = ps[A]
        .n()
        .allowlist_of(a_lane)
        .map_err(|e| format!("{e:?}"))?;
    let mut m = Mallory::open(dir, extra).await;
    let mut mctl = Control::connect(
        UnixStream::connect(format!("{dir}/cli-ctl.sock"))
            .await
            .map_err(|e| e.to_string())?,
    )
    .await
    .map_err(|e| e.to_string())?;
    let m_hash = m.keys.destination().ident_hash();
    mctl.keyring_set(&m_hash, &alice_lane.keyring_id(), &row.credential, &[])
        .await
        .map_err(|e| e.to_string())?;
    let t3 = now_ms();
    let mut sent = 0;
    for i in 0..30u32 {
        m.pump(1000).await;
        run_until(ps, 1, || {}, |_| false).await;
        if m.reply.is_none() && i % 5 == 0 {
            let _ = m
                .conn
                .send(&ToRouter::HostLookup {
                    session: m.session,
                    request_id: i + 1,
                    timeout_ms: 20_000,
                    query: Lookup::Name(alice_lane.b33()),
                })
                .await;
        }
        if let Some(d) = m.reply.clone()
            && sent < 3
            && i % 3 == 0
        {
            let dg = datagram::gzip_wrap(
                PROTOCOL_DATAGRAM2,
                0,
                0,
                &datagram::datagram2(&m.keys, &a_lane_hash, b"mallory"),
            );
            let _ = m
                .conn
                .send(&ToRouter::SendMessage {
                    session: m.session,
                    to: d,
                    payload: dg,
                    nonce: i + 1,
                })
                .await;
            sent += 1;
        }
    }
    run_until(ps, 20, || {}, |_| false).await;
    let st1 = sctl.status(&a_lane_hash).await.map_err(|e| e.to_string())?;
    let from_m = ps[A]
        .events_since(t3)
        .filter(|e| matches!(e, Event::Datagram { from, .. } if *from == m_hash))
        .count();
    rows.row(
        "TS3",
        m.reply.is_some()
            && sent == 3
            && from_m == 0
            && st1.drops_not_allowlisted > st0.drops_not_allowlisted
            && st0.allowlist_keys == node_allow.len() as u64
            && st0.allowlist_enabled,
        format!(
            "resolved={} sent={sent} delivered_to_node={from_m} not_allowlisted {}→{} router_allowlist={} node_allowlist={}",
            m.reply.is_some(),
            st0.drops_not_allowlisted,
            st1.drops_not_allowlisted,
            st0.allowlist_keys,
            node_allow.len()
        ),
    );
    drop(m);

    // TS4: router restart (srv, SIGTERM): E5 down then up for Alice's
    // Destinations, the desired state applied again, delivery resumes
    let a_ids = ps[A].ids_with_role(|r| matches!(r, Role::Lane { .. }));
    let t4 = now_ms();
    stand(script, &["halt", "srv", "term"]);
    let down = run_until(
        ps,
        60,
        || {},
        |ps| {
            a_ids
                .iter()
                .all(|id| ps[A].events_since(t4).any(|e| e5(e, *id, false)))
        },
    )
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    stand(script, &["relaunch", "srv"]);
    let up = run_until(
        ps,
        240,
        || {},
        |ps| {
            a_ids
                .iter()
                .all(|id| ps[A].events_since(t4).any(|e| e5(e, *id, true)))
        },
    )
    .await;
    let up_s = (now_ms() - t4) as f64 / 1000.0;
    let t_after = talk(ps, A, B, "ts4", 420).await;
    rows.row(
        "TS4",
        down && up && t_after.is_some(),
        format!(
            "e5_down={down} e5_up={up} after {up_s:.1} s, alice-bob delivered in {t_after:?} s"
        ),
    );

    // TS5: router restart (cli, SIGKILL): Bob's and Carol's side
    let b_ids = ps[B].ids_with_role(|r| matches!(r, Role::Lane { .. }));
    let t5 = now_ms();
    stand(script, &["halt", "cli", "kill"]);
    let down = run_until(
        ps,
        60,
        || {},
        |ps| {
            b_ids
                .iter()
                .all(|id| ps[B].events_since(t5).any(|e| e5(e, *id, false)))
        },
    )
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    stand(script, &["relaunch", "cli"]);
    let up = run_until(
        ps,
        240,
        || {},
        |ps| {
            b_ids
                .iter()
                .all(|id| ps[B].events_since(t5).any(|e| e5(e, *id, true)))
        },
    )
    .await;
    let t_after = talk(ps, A, B, "ts5", 420).await;
    rows.row(
        "TS5",
        down && up && t_after.is_some(),
        format!("e5_down={down} e5_up={up}, alice-bob delivered in {t_after:?} s"),
    );

    // TS6: core restart (Alice's node and transport): the node gives the
    // whole desired state again, delivery resumes
    let t6 = now_ms();
    ps[A].stop();
    tokio::time::sleep(Duration::from_secs(2)).await;
    ps[A].start();
    let up = run_until(
        ps,
        240,
        || {},
        |ps| {
            a_ids
                .iter()
                .all(|id| ps[A].events_since(t6).any(|e| e5(e, *id, true)))
        },
    )
    .await;
    let t_after = talk(ps, A, B, "ts6", 420).await;
    rows.row(
        "TS6",
        up && t_after.is_some(),
        format!("e5_up={up}, alice-bob delivered in {t_after:?} s"),
    );

    // TS7: AC-T-08 — Alice's core starts again holding a card of Carol that
    // names another LeaseSet key than the one Carol publishes; Alice sends:
    // E6 (peer_key_mismatch), nothing sent
    let c_npub = ps[C].npub();
    let (_, c_lane_hash) = ps[C].lane();
    let c_real = ps[C].seen_lane_key().ok_or("carol's lane key unknown")?;
    let g_ac = ps[A].group_with(&c_npub).ok_or("no alice-carol group")?;
    let t7s = now_ms();
    ps[A].stop();
    ps[A].swap_remote = Some((c_lane_hash, c_real, x25519_public(&random32())));
    ps[A].start();
    let a_up = run_until(
        ps,
        240,
        || {},
        |ps| {
            a_ids
                .iter()
                .all(|id| ps[A].events_since(t7s).any(|e| e5(e, *id, true)))
        },
    )
    .await;
    let t7 = now_ms();
    let text = "ts7: alice to carol";
    ps[A]
        .n()
        .send_text(&g_ac, text, t7 / 1000, now_ms())
        .map_err(|e| format!("{e:?}"))?;
    ps[A].flush();
    let e6 = run_until(
        ps,
        180,
        || {},
        |ps| {
            ps[A].events_since(t7).any(|e| {
            matches!(e, Event::PeerKeyMismatch { remote_hash, .. } if *remote_hash == c_lane_hash)
        })
        },
    )
    .await;
    run_until(ps, 20, || {}, |_| false).await;
    let node_saw = ps[A]
        .nev
        .iter()
        .any(|e| matches!(e, NodeEvent::PeerKeyMismatch { remote, .. } if *remote == c_lane_hash));
    let a_hashes: BTreeSet<DestHash> = ps[A].dests.clone();
    let at_carol = ps[C]
        .events_since(t7)
        .filter(|e| matches!(e, Event::Datagram { from, .. } if a_hashes.contains(from)))
        .count();
    let stats = ps[A].tr.as_ref().map(Transport::stats).unwrap_or_default();
    let refused = stats.get("outbound_refused").copied().unwrap_or(0);
    let e6n = ps[A]
        .events_since(t7)
        .filter(|e| matches!(e, Event::PeerKeyMismatch { .. }))
        .count();
    rows.row(
        "TS7",
        a_up && e6 && node_saw && at_carol == 0 && refused >= 1 && e6n == 1,
        format!("alice_up={a_up} e6={e6} (count {e6n}) node_event={node_saw} outbound_refused={refused} datagrams_at_carol_from_alice={at_carol}"),
    );

    // TS8: no lookup of any local Destination's identity hash reached a
    // floodfill during the whole run (E-7 finding 3; §7.10)
    let mut hashes: BTreeSet<DestHash> = BTreeSet::new();
    for p in ps.iter() {
        hashes.extend(p.dests.iter().copied());
    }
    let mut hits = 0usize;
    for f in ["ff1", "ff2"] {
        let log = std::fs::read(wdir.join(format!("{f}.stdout"))).unwrap_or_default();
        let log = String::from_utf8_lossy(&log);
        for h in &hashes {
            hits += log
                .matches(&format!("DatabaseLookup for {} received", b64_encode(h)))
                .count();
        }
    }
    let lookups: u64 = ps
        .iter()
        .map(|p| {
            p.tr.as_ref()
                .map(Transport::stats)
                .unwrap_or_default()
                .get("lookups")
                .copied()
                .unwrap_or(0)
        })
        .sum();
    rows.row(
        "TS8",
        hits == 0 && lookups > 0 && !hashes.is_empty(),
        format!("identity-hash lookups at the floodfills: {hits} (over {} Destinations); b33 lookups by the transports: {lookups}", hashes.len()),
    );

    // TS9: the contract held: no E8 anywhere; E2 none; E6 only TS7's
    let mut e8 = vec![];
    let mut e2 = 0;
    let mut e6_other = 0;
    for p in ps.iter() {
        for (at, e) in p.seen.iter().filter(|(at, _)| *at >= t_start) {
            match e {
                Event::Refused { action, reason, .. } => {
                    e8.push(format!("{} {action:?} {reason:?}", p.name))
                }
                Event::SendRefused { .. } => e2 += 1,
                Event::PeerKeyMismatch { .. } if !(p.name == "alice" && *at >= t7) => e6_other += 1,
                _ => {}
            }
        }
    }
    rows.row(
        "TS9",
        e8.is_empty() && e2 == 0 && e6_other == 0,
        format!("E8 {e8:?}; E2 {e2}; E6 outside TS7 {e6_other}"),
    );

    // TS10: E3 for every Destination's client list after each (re)start
    let mut missing = vec![];
    let mut closed = vec![];
    for p in ps.iter() {
        let (m, c) = up_without_e3(p.name, &p.seen, &p.acts, 0);
        missing.extend(m);
        closed.extend(c);
    }
    let kinds: BTreeMap<String, usize> =
        ps.iter()
            .flat_map(|p| p.seen.iter())
            .fold(BTreeMap::new(), |mut m, (_, e)| {
                *m.entry(kind_name(e)).or_default() += 1;
                m
            });
    rows.row(
        "TS10",
        missing.is_empty(),
        format!(
            "Destinations up without E3: {missing:?} (closed by the node before E3: {closed:?}); events {kinds:?}"
        ),
    );

    revocation(ps, rows, dir, extra, &a_ids).await?;
    lanes(ps, rows, dir, &a_ids).await
}

// ------------------------------------------------------------ patch 1c

/// A contact as a node holds it (read before a revocation deletes the row).
struct Contact {
    /// This node's lane the contact is placed in.
    local_id: LocalId,
    /// The contact's lane, from its card.
    remote: RemoteRef,
    /// The client key this node put on its lane's list for the contact.
    client_key: [u8; 32],
    /// This node's credential for the contact's lane.
    credential: Zeroizing<[u8; 32]>,
}

fn card_ref(card: &ContactCard) -> RemoteRef {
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

fn contact(p: &mut Profile, other: &Npub) -> Result<Contact, String> {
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

async fn ctl(dir: &str, router: &str) -> Result<Control<UnixStream>, String> {
    let s = UnixStream::connect(format!("{dir}/{router}-ctl.sock"))
        .await
        .map_err(|e| e.to_string())?;
    Control::connect(s).await.map_err(|e| e.to_string())
}

/// One HostLookup of `b33` by `m`; the router's result (0: resolved), or
/// `None` without an answer in about 35 s. The profiles keep running.
async fn lookup(m: &mut Mallory, ps: &mut [Profile], b33: &str, req: u32) -> Option<u8> {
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

fn lanes_up(ps: &[Profile], ids: &[LocalId], since: u64) -> bool {
    ids.iter()
        .all(|id| ps[A].events_since(since).any(|e| e5(e, *id, true)))
}

/// Rows TS11 … TS17 (patch 1c): Alice revokes Bob (spec §7.9 B).
async fn revocation(
    ps: &mut [Profile],
    rows: &mut Rows,
    dir: &str,
    extra: &BTreeMap<String, String>,
    a_ids: &[LocalId],
) -> Result<(), String> {
    // TS11: Alice's core starts again with Carol's real card (TS7 undone)
    let t11 = now_ms();
    ps[A].stop();
    ps[A].swap_remote = None;
    tokio::time::sleep(Duration::from_secs(2)).await;
    ps[A].start();
    let up = run_until(ps, 240, || {}, |ps| lanes_up(ps, a_ids, t11)).await;
    let t_ab = talk(ps, A, B, "ts11", 420).await;
    let t_ac = talk(ps, A, C, "ts11", 420).await;
    let ok11 = up && t_ab.is_some() && t_ac.is_some();
    rows.row(
        "TS11",
        ok11,
        format!("e5_up={up}, alice-bob {t_ab:?} s, alice-carol {t_ac:?} s"),
    );
    if !ok11 {
        return Err("TS11 failed: no two working contacts for the revocation".into());
    }

    // TS12: the revocation, its order, its answers, the sessions it closed
    let a_npub = ps[A].npub();
    let b_npub = ps[B].npub();
    let c_npub = ps[C].npub();
    let (a_lane, a_lane_hash) = ps[A].lane();
    let bob = contact(&mut ps[A], &b_npub)?;
    let carol = contact(&mut ps[A], &c_npub)?;
    let alice_at_bob = contact(&mut ps[B], &a_npub)?;
    let alice_at_carol = contact(&mut ps[C], &a_npub)?;
    if alice_at_bob.remote.hash() != a_lane_hash || alice_at_carol.remote.hash() != a_lane_hash {
        return Err("bob's or carol's card of alice is not alice's lane 1".into());
    }
    let b_hash = bob.remote.hash();
    let b_statics = bob.remote.x25519_statics();
    let c_hash = carol.remote.hash();
    let c_statics = carol.remote.x25519_statics();
    let g_ab = ps[A].group_with(&b_npub).ok_or("no alice-bob group")?;
    let g_ba = ps[B].group_with(&a_npub).ok_or("no bob-alice group")?;
    let mut sctl = ctl(dir, "srv").await?;

    let talk12 = talk(ps, A, B, "ts12", 300).await;
    let st0 = sctl.status(&a_lane_hash).await.map_err(|e| e.to_string())?;
    let a3_before = ps[A]
        .acts
        .iter()
        .rev()
        .find(|a| a.id == a_lane && a.kind == ActionKind::A3)
        .map(|a| a.keys.len());
    let n_act = ps[A].acts.len();
    let n_nev = ps[A].nev.len();
    let t12 = now_ms();
    ps[A]
        .n()
        .revoke_contact(&b_npub, now_ms())
        .map_err(|e| format!("revoke_contact: {e:?}"))?;
    ps[A].flush();
    let handed: Vec<Act> = ps[A].acts[n_act..]
        .iter()
        .filter(|a| a.id == a_lane)
        .cloned()
        .collect();
    let kinds: Vec<ActionKind> = handed.iter().map(|a| a.kind).collect();
    let order_ok = kinds == [ActionKind::A4, ActionKind::A6, ActionKind::A3]
        && handed[1].remote == Some(b_hash);
    let a4 = handed.iter().find(|a| a.kind == ActionKind::A4).cloned();
    let a3 = handed.iter().find(|a| a.kind == ActionKind::A3).cloned();
    let carol_in = match (&a4, &a3) {
        (Some(a4), Some(a3)) => {
            c_statics.iter().all(|k| a4.keys.contains(k)) && a3.keys.contains(&carol.client_key)
        }
        _ => false,
    };
    let contents_ok = match (&a4, &a3, a3_before) {
        (Some(a4), Some(a3), Some(n0)) => {
            !b_statics.iter().any(|k| a4.keys.contains(k))
                && !a3.keys.contains(&bob.client_key)
                && a3.keys.len() + 1 == n0
                && carol_in
        }
        _ => false,
    };
    let a4v = a4.as_ref().and_then(|a| a.version).unwrap_or(u64::MAX);
    let a3v = a3.as_ref().and_then(|a| a.version).unwrap_or(u64::MAX);
    let applied = run_until(
        ps,
        30,
        || {},
        |ps| {
            let e4 = ps[A].events_since(t12).any(|e| {
                matches!(e, Event::AllowlistApplied { id, version, .. } if *id == a_lane && *version >= a4v)
            });
            let e9 = ps[A].events_since(t12).any(|e| {
                matches!(e, Event::CredentialCleared { id, remote_hash, .. } if *id == a_lane && *remote_hash == b_hash)
            });
            e4 && e9
        },
    )
    .await;
    let st1 = sctl.status(&a_lane_hash).await.map_err(|e| e.to_string())?;
    let allow1 = ps[A]
        .n()
        .allowlist_of(a_lane)
        .map_err(|e| format!("{e:?}"))?
        .len() as u64;

    // TS13 begins: the sends after the revocation (its window is 180 s)
    let a_send = ps[A]
        .n()
        .send_text(&g_ab, "ts13: alice to bob", now_ms() / 1000, now_ms());
    let a_refused = matches!(a_send, Err(NodeError::AccessRevoked));
    ps[A].flush();
    let t_inj = now_ms();
    if let Some(t) = ps[A].tr.as_ref() {
        t.apply(vec![Action::Send {
            id: a_lane,
            to: b_hash,
            kind: Kind::D2,
            bytes: b"ts13".to_vec(),
        }]);
    }
    let e8 = run_until(
        ps,
        5,
        || {},
        |ps| {
            ps[A].events_since(t_inj).any(|e| {
                matches!(e, Event::Refused { id, action: ActionKind::A7, reason: Refusal::UnknownRemote, .. } if *id == a_lane)
            })
        },
    )
    .await;
    let b_text = "ts13: bob to alice";
    let b_sent = ps[B]
        .n()
        .send_text(&g_ba, b_text, now_ms() / 1000, now_ms())
        .is_ok();
    ps[B].flush();

    // TS12 continued: E3 for the client list without Bob's key; the typed
    // result is router_confirmed only from then on
    let mut t_confirmed: Option<u64> = None;
    let confirmed = run_until(
        ps,
        180,
        || {},
        |ps| {
            let st = ps[A].n().revocation_status(&b_npub).ok().flatten();
            if t_confirmed.is_none()
                && st.is_some_and(|s| s.state == RevocationState::RouterConfirmed)
            {
                t_confirmed = Some(now_ms());
            }
            ps[A].events_since(t12).any(|e| {
                matches!(e, Event::LeaseSetVerified { id, version } if *id == a_lane && *version >= a3v)
            })
        },
    )
    .await;
    run_until(ps, 2, || {}, |_| false).await;
    if t_confirmed.is_none()
        && ps[A]
            .n()
            .revocation_status(&b_npub)
            .ok()
            .flatten()
            .is_some_and(|s| s.state == RevocationState::RouterConfirmed)
    {
        t_confirmed = Some(now_ms());
    }
    let mut t_e4 = None;
    let mut t_e9 = None;
    let mut t_e3 = None;
    let mut closed = 0u64;
    let mut existed = false;
    let mut e7_bob = 0usize;
    for (at, e) in ps[A].seen.iter().filter(|(at, _)| *at >= t12) {
        match e {
            Event::AllowlistApplied {
                id,
                version,
                sessions_closed,
            } if *id == a_lane && *version >= a4v && t_e4.is_none() => {
                t_e4 = Some(*at);
                closed += sessions_closed;
            }
            Event::CredentialCleared {
                id,
                remote_hash,
                existed: x,
                sessions_closed,
            } if *id == a_lane && *remote_hash == b_hash && t_e9.is_none() => {
                t_e9 = Some(*at);
                closed += sessions_closed;
                existed = *x;
            }
            Event::LeaseSetVerified { id, version }
                if *id == a_lane && *version >= a3v && t_e3.is_none() =>
            {
                t_e3 = Some(*at);
            }
            Event::SessionDown {
                id,
                static_key,
                reason: DownReason::Revoked,
            } if *id == a_lane && b_statics.contains(static_key) => e7_bob += 1,
            _ => {}
        }
    }
    let times_ok = matches!((t_e4, t_e9, t_e3), (Some(x), Some(y), Some(z)) if x <= y && y <= z);
    let rs = ps[A]
        .n()
        .revocation_status(&b_npub)
        .map_err(|e| format!("{e:?}"))?;
    let rs_closed = rs.map(|r| r.sessions_closed).unwrap_or(0);
    let final_ok = rs.is_some_and(|r| {
        r.state == RevocationState::RouterConfirmed && r.router_confirmed && r.applied && !r.pending
    });
    let sessions_ok = closed >= 1 && closed == rs_closed && st1.ecies_sessions < st0.ecies_sessions;
    let allow_ok = st1.allowlist_keys == allow1
        && st1.allowlist_keys + b_statics.len() as u64 == st0.allowlist_keys;
    let seq: Vec<RevocationState> = ps[A].nev[n_nev..]
        .iter()
        .filter_map(|e| match e {
            NodeEvent::RevocationChanged { npub, status } if *npub == b_npub => Some(status.state),
            _ => None,
        })
        .collect();
    let seq_ok = seq
        == [
            RevocationState::Pending,
            RevocationState::Applied,
            RevocationState::RouterConfirmed,
        ];
    let conf_ok = matches!((t_confirmed, t_e3), (Some(c), Some(e)) if c >= e);
    let row12 = (
        talk12.is_some()
            && order_ok
            && contents_ok
            && applied
            && existed
            && confirmed
            && times_ok
            && sessions_ok
            && e7_bob >= 1
            && allow_ok
            && seq_ok
            && conf_ok
            && final_ok,
        format!(
            "talk {talk12:?} s; actions {kinds:?} a6_bob={} contents={contents_ok}; e4 {:?} ms e9 {:?} ms existed={existed} e3 {:?} ms after the call; sessions_closed {closed} (node {rs_closed}), router ecies_sessions {}→{}, e7_revoked_bob={e7_bob}; router allowlist {}→{} node {allow1}; states {seq:?}, confirmed at {:?} ms; final {:?}",
            handed.get(1).is_some_and(|a| a.remote == Some(b_hash)),
            t_e4.map(|t| t - t12),
            t_e9.map(|t| t - t12),
            t_e3.map(|t| t - t12),
            st0.ecies_sessions,
            st1.ecies_sessions,
            st0.allowlist_keys,
            st1.allowlist_keys,
            t_confirmed.map(|t| t - t12),
            rs.map(|r| r.state),
        ),
    );

    // TS14: Bob's credential reads nothing of the new LeaseSet; Carol's does
    run_until(ps, 5, || {}, |_| false).await;
    let b33 = alice_at_bob.remote.b33();
    let mut probe = Mallory::open(dir, extra).await;
    let mut cctl = ctl(dir, "cli").await?;
    let p_hash = probe.keys.destination().ident_hash();
    let mut waited = 0;
    while !probe.leased && waited < 60 {
        probe.pump(1000).await;
        run_until(ps, 1, || {}, |_| false).await;
        waited += 2;
    }
    cctl.keyring_set(
        &p_hash,
        &alice_at_bob.remote.keyring_id(),
        &alice_at_bob.credential,
        &[],
    )
    .await
    .map_err(|e| e.to_string())?;
    let mut bob_r = vec![];
    for i in 0..3u32 {
        bob_r.push(lookup(&mut probe, ps, &b33, 101 + i).await);
    }
    cctl.keyring_set(
        &p_hash,
        &alice_at_carol.remote.keyring_id(),
        &alice_at_carol.credential,
        &[],
    )
    .await
    .map_err(|e| e.to_string())?;
    let mut carol_r = vec![];
    for i in 0..3u32 {
        let r = lookup(&mut probe, ps, &b33, 201 + i).await;
        carol_r.push(r);
        if r == Some(0) {
            break;
        }
    }
    let leased = probe.leased;
    drop(probe);
    let bob_none = bob_r.iter().all(|r| r.is_some_and(|x| x != 0));
    let carol_ok = carol_r.last() == Some(&Some(0));
    let row14 = (
        leased && bob_none && carol_ok,
        format!(
            "tunnels={leased} after {waited} s; bob's credential: lookups {bob_r:?} (Some(0) = resolved); carol's credential: lookups {carol_r:?}"
        ),
    );

    // TS15: Carol is not touched
    let t_ac15 = talk(ps, A, C, "ts15", 300).await;
    let a6_carol = ps[A]
        .acts
        .iter()
        .filter(|a| a.at >= t12 && a.kind == ActionKind::A6 && a.remote == Some(c_hash))
        .count();
    let e7_carol = ps[A]
        .events_since(t12)
        .filter(|e| {
            matches!(e, Event::SessionDown { static_key, reason: DownReason::Revoked, .. } if c_statics.contains(static_key))
        })
        .count();
    let row15 = (
        t_ac15.is_some() && a6_carol == 0 && e7_carol == 0 && carol_in && carol_ok,
        format!(
            "alice-carol {t_ac15:?} s; a6_carol={a6_carol} e7_revoked_carol={e7_carol} carol_in_allowlist_and_list={carol_in} carol_credential_resolves={carol_ok}"
        ),
    );

    // TS13 ends 180 s after the call
    let left = (t12 + 180_000).saturating_sub(now_ms()) / 1000;
    run_until(ps, left, || {}, |_| false).await;
    let st13 = sctl.status(&a_lane_hash).await.map_err(|e| e.to_string())?;
    // owner decision 2026-12-20: counted from 1 s after E4. A datagram the
    // router decrypted just before `allowlist.remove` comes over the I2CP
    // connection, E4 over the control connection; their order at the
    // transport is not fixed (seen once, 2026-12-20). Every E1 from Bob
    // after the call is reported with its time against E4.
    let e4_at = t_e4.unwrap_or(t12);
    let bob_e1: Vec<i64> = ps[A]
        .seen
        .iter()
        .filter(|(at, e)| {
            *at >= t12 && matches!(e, Event::Datagram { from, .. } if *from == b_hash)
        })
        .map(|(at, _)| *at as i64 - e4_at as i64)
        .collect();
    let e1_bob = bob_e1.iter().filter(|d| **d >= 1000).count();
    let at_alice = texts_have(ps, A, &g_ab, b_text);
    let a7_bob = ps[A]
        .acts
        .iter()
        .filter(|a| a.at >= t12 && a.kind == ActionKind::A7 && a.remote == Some(b_hash))
        .count();
    let row13 = (
        a_refused && a7_bob == 0 && e8 && b_sent && e1_bob == 0 && at_alice == 0,
        format!(
            "alice's send refused={a_refused} a7_to_bob={a7_bob} injected_a7_e8={e8}; bob sent={b_sent}, over {} s: e1_from_bob={e1_bob} (every E1 from bob after the call, ms against E4: {bob_e1:?}) at_alice={at_alice}; router not_allowlisted {}→{}",
            (now_ms() - t12) / 1000,
            st1.drops_not_allowlisted,
            st13.drops_not_allowlisted
        ),
    );
    for (id, (ok, detail)) in [
        ("TS12", row12),
        ("TS13", row13),
        ("TS14", row14),
        ("TS15", row15),
    ] {
        rows.row(id, ok, detail);
    }

    // TS16: the revocation survives a restart of Alice's core
    let t16 = now_ms();
    ps[A].stop();
    tokio::time::sleep(Duration::from_secs(2)).await;
    ps[A].start();
    let up16 = run_until(ps, 240, || {}, |ps| lanes_up(ps, a_ids, t16)).await;
    let since: Vec<Act> = ps[A].acts.iter().filter(|a| a.at >= t16).cloned().collect();
    let a5_bob = since
        .iter()
        .filter(|a| a.kind == ActionKind::A5 && a.remote == Some(b_hash))
        .count();
    let a6_bob = since
        .iter()
        .filter(|a| a.kind == ActionKind::A6 && a.remote == Some(b_hash))
        .count();
    let a4_16 = since
        .iter()
        .rev()
        .find(|a| a.id == a_lane && a.kind == ActionKind::A4);
    let a3_16 = since
        .iter()
        .rev()
        .find(|a| a.id == a_lane && a.kind == ActionKind::A3);
    let lists_ok = a4_16.is_some_and(|a| !b_statics.iter().any(|k| a.keys.contains(k)))
        && a3_16.is_some_and(|a| !a.keys.contains(&bob.client_key));
    let t_ac16 = talk(ps, A, C, "ts16", 420).await;
    let st16 = sctl.status(&a_lane_hash).await.map_err(|e| e.to_string())?;
    let allow16 = ps[A]
        .n()
        .allowlist_of(a_lane)
        .map_err(|e| format!("{e:?}"))?
        .len() as u64;
    let rs16 = ps[A]
        .n()
        .revocation_status(&b_npub)
        .map_err(|e| format!("{e:?}"))?
        .map(|r| r.state);
    rows.row(
        "TS16",
        up16 && a5_bob == 0
            && lists_ok
            && st16.allowlist_keys == allow16
            && rs16 == Some(RevocationState::RouterConfirmed)
            && t_ac16.is_some(),
        format!(
            "e5_up={up16}; a5_bob={a5_bob} a6_bob={a6_bob} lists_without_bob={lists_ok}; router allowlist {} node {allow16}; revocation {rs16:?}; alice-carol {t_ac16:?} s",
            st16.allowlist_keys
        ),
    );

    // TS17: the contract during TS11 … TS16
    let mut e8s = vec![];
    let mut e2 = 0;
    let mut e6 = 0;
    let mut missing = vec![];
    let mut closed = vec![];
    for p in ps.iter() {
        for (_, e) in p.seen.iter().filter(|(at, _)| *at >= t11) {
            match e {
                Event::Refused {
                    id, action, reason, ..
                } => e8s.push((p.name, *id, *action, reason.clone())),
                Event::SendRefused { .. } => e2 += 1,
                Event::PeerKeyMismatch { .. } => e6 += 1,
                _ => {}
            }
        }
        let (m, c) = up_without_e3(p.name, &p.seen, &p.acts, t11);
        missing.extend(m);
        closed.extend(c);
    }
    let only_ts13 = e8s.len() == 1
        && e8s[0].0 == "alice"
        && e8s[0].1 == a_lane
        && e8s[0].2 == ActionKind::A7
        && e8s[0].3 == Refusal::UnknownRemote;
    rows.row(
        "TS17",
        only_ts13 && e2 == 0 && e6 == 0 && missing.is_empty(),
        format!(
            "E8 {e8s:?}; E2 {e2}; E6 {e6}; Destinations up without E3: {missing:?} (closed by the node before E3: {closed:?})"
        ),
    );
    Ok(())
}

// ------------------------------------------------------------- patch 2

/// Rows TS18 … TS22 (patch 2): Dave in Alice's lane 2 (ADR-023).
async fn lanes(
    ps: &mut [Profile],
    rows: &mut Rows,
    dir: &str,
    a_ids: &[LocalId],
) -> Result<(), String> {
    let l1 = *a_ids.first().ok_or("alice has no lane")?;
    if a_ids.len() != 1 {
        return Err(format!("alice has lanes {a_ids:?} before TS18"));
    }
    let mut sctl = ctl(dir, "srv").await?;

    // TS18: a lane of one key; Dave opens lane 2
    let t18 = now_ms();
    ps[A].stop();
    ps[A].opts.lane_keys = 1;
    ps[A].opts.lane_idle_s = LANE_IDLE_TEST_S;
    tokio::time::sleep(Duration::from_secs(2)).await;
    ps[A].start();
    let up1 = run_until(ps, 240, || {}, |ps| lanes_up(ps, &[l1], t18)).await;
    ps[D].start();
    let n_act = ps[A].acts.len();
    let t_enr = now_ms();
    let ad = enroll(ps, A, D, 420).await;
    let l2 = ps[A].acts[n_act..]
        .iter()
        .find(|a| a.kind == ActionKind::A1 && a.role == Some(Role::Lane { n: 2 }))
        .map(|a| a.id);
    let Some(l2) = l2 else {
        rows.row(
            "TS18",
            false,
            format!("e5_up_lane1={up1}, alice-dave {ad:?} s; no A1 for lane 2"),
        );
        return Err("TS18 failed: no lane 2".into());
    };
    let up2 = run_until(
        ps,
        60,
        || {},
        |ps| {
            ps[A].events_since(t_enr).any(|e| e5(e, l2, true))
                && ps[A]
                    .events_since(t_enr)
                    .any(|e| matches!(e, Event::LeaseSetVerified { id, .. } if *id == l2))
        },
    )
    .await;
    let a_npub = ps[A].npub();
    let d_npub = ps[D].npub();
    let c_npub = ps[C].npub();
    let l2_hash = *ps[A].dest_hash.get(&l2).ok_or("no hash of lane 2")?;
    let l2_ls = *ps[A].ls_pub.get(&l2).ok_or("no LeaseSet key of lane 2")?;
    let alice_at_dave = contact(&mut ps[D], &a_npub)?;
    let dave = contact(&mut ps[A], &d_npub)?;
    let carol = contact(&mut ps[A], &c_npub)?;
    let d_hash = dave.remote.hash();
    let d_statics = dave.remote.x25519_statics();
    let c_hash = carol.remote.hash();
    let c_statics = carol.remote.x25519_statics();
    let card_ok = alice_at_dave.remote.hash() == l2_hash
        && alice_at_dave.remote.x25519_statics() == vec![l2_ls]
        && alice_at_dave.remote.statics.len() == 1;
    let placed = dave.local_id == l2 && carol.local_id == l1;
    let since: Vec<Act> = ps[A].acts[n_act..].to_vec();
    let a5_on_l2 = since
        .iter()
        .any(|a| a.kind == ActionKind::A5 && a.id == l2 && a.remote == Some(d_hash));
    let a4_l2: BTreeSet<[u8; 32]> = since
        .iter()
        .rev()
        .find(|a| a.kind == ActionKind::A4 && a.id == l2)
        .map(|a| a.keys.iter().copied().collect())
        .unwrap_or_default();
    let a4_ok = a4_l2 == d_statics.iter().copied().collect::<BTreeSet<_>>();
    let l1_quiet = !since
        .iter()
        .any(|a| a.id == l1 && matches!(a.kind, ActionKind::A3 | ActionKind::A4));
    let st1 = sctl
        .status(&ps[A].lane().1)
        .await
        .map_err(|e| e.to_string())?;
    let st2 = sctl.status(&l2_hash).await.map_err(|e| e.to_string())?;
    let router_ok = st2.allowlist_keys == d_statics.len() as u64
        && st1.allowlist_keys == c_statics.len() as u64;
    rows.row(
        "TS18",
        up1 && ad.is_some()
            && up2
            && card_ok
            && placed
            && a5_on_l2
            && a4_ok
            && l1_quiet
            && router_ok,
        format!(
            "e5_up_lane1={up1}; alice-dave {ad:?} s; lane 2 opened (A1 Lane 2), up and E3={up2}; dave's card names lane 2={card_ok}; dave in lane 2, carol in lane 1={placed}; A5 for dave's lane on lane 2={a5_on_l2}; lane 2 A4 = dave's statics={a4_ok}; lane 1 no A3/A4={l1_quiet}; router allowlist lane1 {} lane2 {}",
            st1.allowlist_keys, st2.allowlist_keys
        ),
    );
    if ad.is_none() {
        return Err("TS18 failed: dave not established".into());
    }

    // TS19: both lanes, both ways
    let t19 = now_ms();
    let t_ac = talk(ps, A, C, "ts19", 420).await;
    let t_ad = talk(ps, A, D, "ts19", 420).await;
    let mut wrong_in = 0usize;
    let mut right_in = (0usize, 0usize);
    for (_, e) in ps[A].seen.iter().filter(|(at, _)| *at >= t19) {
        if let Event::Datagram { id, from, .. } = e {
            if *from == d_hash {
                if *id == l2 {
                    right_in.1 += 1;
                } else {
                    wrong_in += 1;
                }
            } else if *from == c_hash {
                if *id == l1 {
                    right_in.0 += 1;
                } else {
                    wrong_in += 1;
                }
            }
        }
    }
    let mut wrong_out = 0usize;
    let mut right_out = (0usize, 0usize);
    for a in ps[A]
        .acts
        .iter()
        .filter(|a| a.at >= t19 && a.kind == ActionKind::A7)
    {
        if a.remote == Some(d_hash) {
            if a.id == l2 {
                right_out.1 += 1;
            } else {
                wrong_out += 1;
            }
        } else if a.remote == Some(c_hash) {
            if a.id == l1 {
                right_out.0 += 1;
            } else {
                wrong_out += 1;
            }
        }
    }
    rows.row(
        "TS19",
        t_ac.is_some()
            && t_ad.is_some()
            && wrong_in == 0
            && wrong_out == 0
            && right_in.0 > 0
            && right_in.1 > 0
            && right_out.0 > 0
            && right_out.1 > 0,
        format!(
            "alice-carol {t_ac:?} s, alice-dave {t_ad:?} s; at alice in (lane1 carol, lane2 dave) {right_in:?}, on a wrong lane {wrong_in}; out (lane1, lane2) {right_out:?}, wrong {wrong_out}"
        ),
    );

    // TS20: Dave revoked: lane 2 only
    let st1_before = sctl
        .status(&ps[A].lane().1)
        .await
        .map_err(|e| e.to_string())?;
    let n_act = ps[A].acts.len();
    let t20 = now_ms();
    ps[A]
        .n()
        .revoke_contact(&d_npub, now_ms())
        .map_err(|e| format!("revoke_contact: {e:?}"))?;
    ps[A].flush();
    let handed: Vec<Act> = ps[A].acts[n_act..]
        .iter()
        .filter(|a| a.id == l2)
        .cloned()
        .collect();
    let kinds: Vec<ActionKind> = handed.iter().map(|a| a.kind).collect();
    let order_ok = kinds == [ActionKind::A4, ActionKind::A6, ActionKind::A3]
        && handed[1].remote == Some(d_hash);
    let a3v = handed
        .iter()
        .find(|a| a.kind == ActionKind::A3)
        .and_then(|a| a.version)
        .unwrap_or(u64::MAX);
    let e3 = run_until(
        ps,
        180,
        || {},
        |ps| {
            ps[A].events_since(t20).any(|e| {
                matches!(e, Event::LeaseSetVerified { id, version } if *id == l2 && *version >= a3v)
            })
        },
    )
    .await;
    let t_e3 = ps[A]
        .seen
        .iter()
        .find(|(at, e)| {
            *at >= t20
                && matches!(e, Event::LeaseSetVerified { id, version } if *id == l2 && *version >= a3v)
        })
        .map(|(at, _)| *at);
    let l1_touched = ps[A]
        .acts
        .iter()
        .filter(|a| {
            a.at >= t20
                && t_e3.is_none_or(|t| a.at <= t)
                && a.id == l1
                && matches!(
                    a.kind,
                    ActionKind::A3 | ActionKind::A4 | ActionKind::A5 | ActionKind::A6
                )
        })
        .count();
    run_until(ps, 2, || {}, |_| false).await;
    let st2_after = sctl.status(&l2_hash).await.map_err(|e| e.to_string())?;
    let st1_after = sctl
        .status(&ps[A].lane().1)
        .await
        .map_err(|e| e.to_string())?;
    let rs = ps[A]
        .n()
        .revocation_status(&d_npub)
        .map_err(|e| format!("{e:?}"))?
        .map(|r| r.state);
    let t_ac20 = talk(ps, A, C, "ts20", 300).await;
    rows.row(
        "TS20",
        order_ok
            && e3
            && l1_touched == 0
            && st2_after.allowlist_keys == 0
            && st1_after.allowlist_keys == st1_before.allowlist_keys
            && rs == Some(RevocationState::RouterConfirmed)
            && t_ac20.is_some(),
        format!(
            "lane 2 actions {kinds:?}; e3 {:?} ms after the call; lane 1 A3/A4/A5/A6 meanwhile {l1_touched}; router allowlist lane2 {} lane1 {}→{}; revocation {rs:?}; alice-carol {t_ac20:?} s",
            t_e3.map(|t| t - t20),
            st2_after.allowlist_keys,
            st1_before.allowlist_keys,
            st1_after.allowlist_keys
        ),
    );

    // TS21: lane 2, empty, closes after its idle time; not opened again
    let from = t_e3.unwrap_or(t20);
    let closed = run_until(
        ps,
        (from + 90_000).saturating_sub(now_ms()) / 1000 + 1,
        || {},
        |ps| {
            ps[A]
                .acts
                .iter()
                .any(|a| a.at >= t20 && a.id == l2 && a.kind == ActionKind::A2)
        },
    )
    .await;
    let a2_at = ps[A]
        .acts
        .iter()
        .find(|a| a.at >= t20 && a.id == l2 && a.kind == ActionKind::A2)
        .map(|a| a.at);
    let in_window = a2_at.is_some_and(|t| {
        t >= from + LANE_IDLE_TEST_S * 1000 && t <= from + LANE_IDLE_TEST_S * 1000 + 30_000
    });
    run_until(ps, 3, || {}, |_| false).await;
    let router_gone = sctl.status(&l2_hash).await.is_err();
    let row_gone = !ps[A]
        .n()
        .db()
        .local_dests()
        .map_err(|e| format!("{e:?}"))?
        .iter()
        .any(|d| d.role == Role::Lane { n: 2 });
    let t21 = now_ms();
    ps[A].stop();
    tokio::time::sleep(Duration::from_secs(2)).await;
    ps[A].start();
    let up21 = run_until(ps, 240, || {}, |ps| lanes_up(ps, &[l1], t21)).await;
    let a1_l2 = ps[A]
        .acts
        .iter()
        .filter(|a| a.at >= t21 && a.id == l2)
        .count();
    let t_ac21 = talk(ps, A, C, "ts21", 420).await;
    rows.row(
        "TS21",
        closed && in_window && router_gone && row_gone && up21 && a1_l2 == 0 && t_ac21.is_some(),
        format!(
            "A2 for lane 2 {:?} ms after the confirmation (idle {LANE_IDLE_TEST_S} s); router knows lane 2={}; lane 2 in alice's database={}; after a restart: e5_up_lane1={up21}, actions for lane 2 {a1_l2}, alice-carol {t_ac21:?} s",
            a2_at.map(|t| t.saturating_sub(from)),
            !router_gone,
            !row_gone
        ),
    );

    // TS22: the contract during TS18 … TS21
    let mut e8s = vec![];
    let mut e2 = 0;
    let mut e6 = 0;
    let mut missing = vec![];
    let mut closed = vec![];
    for p in ps.iter() {
        for (_, e) in p.seen.iter().filter(|(at, _)| *at >= t18) {
            match e {
                Event::Refused {
                    id, action, reason, ..
                } => e8s.push((p.name, *id, *action, reason.clone())),
                Event::SendRefused { .. } => e2 += 1,
                Event::PeerKeyMismatch { .. } => e6 += 1,
                _ => {}
            }
        }
        let (m, c) = up_without_e3(p.name, &p.seen, &p.acts, t18);
        missing.extend(m);
        closed.extend(c);
    }
    rows.row(
        "TS22",
        e8s.is_empty() && e2 == 0 && e6 == 0 && missing.is_empty(),
        format!(
            "E8 {e8s:?}; E2 {e2}; E6 {e6}; Destinations up without E3: {missing:?} (closed by the node before E3: {closed:?})"
        ),
    );
    Ok(())
}

fn kind_name(e: &Event) -> String {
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
    }
    .to_owned()
}

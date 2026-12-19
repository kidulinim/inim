//! Phase 4 WP3 patch 1b on the fork stand (four loopback routers,
//! `e1-stand.sh`, started by `crates/ci/p4-stand.sh`): three profiles —
//! Alice on `srv`, Bob and Carol on `cli` — each an `inim-node` with
//! `inim-transport`, driven as `inimd` will drive them. Rows TS1 … TS10 of
//! docs/plans/p4-test-matrix.md (WP3 patch 1b). Ignored by default; needs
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
use inim_node::{InviteOptions, LANE_KEYS, Node, NodeEvent, NodeOptions, Npub};
use inim_transport::{Config, Transport};
use inim_transport_api::{Action, DestHash, EncKey, Event, LocalId, RemoteRef, Role};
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
            }
        }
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
/// her lane (Bob's, leaked): it can read her LeaseSet and send to it.
struct Mallory {
    keys: LocalKeys,
    ls_priv: Zeroizing<[u8; 32]>,
    conn: I2cp<UnixStream>,
    session: u16,
    last_published: u32,
    reply: Option<inim_i2cp::Destination>,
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
        }
    }

    async fn pump(&mut self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while let Ok(Ok(m)) = tokio::time::timeout_at(end.into(), self.conn.recv()).await {
            match m {
                FromRouter::RequestVariableLeaseSet { leases, .. } => {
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
                    result: 0, dest, ..
                } => self.reply = dest,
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
    ];
    for p in ps.iter_mut() {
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
    for p in ps.iter() {
        let ids: BTreeSet<LocalId> = p
            .seen
            .iter()
            .filter_map(|(_, e)| match e {
                Event::DestinationState { id, up: true } => Some(*id),
                _ => None,
            })
            .collect();
        for id in ids {
            if !p
                .seen
                .iter()
                .any(|(_, e)| matches!(e, Event::LeaseSetVerified { id: i, .. } if *i == id))
            {
                missing.push(format!("{} {id}", p.name));
            }
        }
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
        format!("Destinations up without E3: {missing:?}; events {kinds:?}"),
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

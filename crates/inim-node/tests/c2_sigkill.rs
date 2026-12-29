//! C2 (AC-P3-D06; = §15.1 "Engine crash safety"): a child process runs
//! three nodes on encrypted files with a file-backed network; the parent
//! kills it with SIGKILL at seeded times 15 times during the workload, then
//! lets it finish. docs/plans/p3-test-matrix.md.
mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use inim_mls::cgka_traits::CgkaEngine;
use inim_mls::cgka_traits::types::GroupId;
use inim_node::db::Direction;
use inim_node::sim::key_of;
use inim_node::{Dest, GroupStatus, Node, NodeEvent, NodeOptions, Npub};
use sha2::{Digest, Sha256};

const STEPS: u64 = 60;
const KILLS: usize = 15;
const DIR_ENV: &str = "INIM_P3_KILL_DIR";
const PHASE_ENV: &str = "INIM_P3_KILL_PHASE";
const NAMES: [&str; 3] = ["alice", "bob", "carol"];

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_millis() as u64
}

fn dest(name: &str) -> Dest {
    Sha256::digest(format!("dest/{name}").as_bytes()).into()
}

fn opts(dir: &Path, name: &str) -> NodeOptions {
    NodeOptions {
        inim_db: dir.join(format!("{name}.inim.db")),
        engine_db: dir.join(format!("{name}.engine.db")),
        root: key_of(&format!("root/{name}")),
        nostr_secret: key_of(&format!("nostr/{name}")),
        clock: None,
        monotonic: None,
        lane_keys: inim_node::LANE_KEYS,
        lane_idle_s: inim_node::LANE_IDLE_S,
        look_at_files: false,
        streams: false,
        event_row: Some(inim_node::sim::event_row()),
    }
}

fn npub(name: &str) -> Npub {
    inim_mls::NostrProofSigner::new(&key_of(&format!("nostr/{name}")))
        .expect("key")
        .member_id()
        .as_slice()
        .try_into()
        .expect("32 bytes")
}

/// The file-backed network: one file per datagram, renamed into place.
struct Bus {
    dir: PathBuf,
    seq: u64,
}

impl Bus {
    fn put(&mut self, from: &Dest, to: &Dest, bytes: &[u8]) {
        self.seq += 1;
        let name = format!(
            "{:024}-{:08}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("time")
                .as_nanos(),
            self.seq
        );
        let mut b = Vec::with_capacity(64 + bytes.len());
        b.extend_from_slice(from);
        b.extend_from_slice(to);
        b.extend_from_slice(bytes);
        let tmp = self.dir.join(format!(".tmp-{name}"));
        fs::write(&tmp, &b).expect("write");
        fs::rename(&tmp, self.dir.join(name)).expect("rename");
    }

    fn files(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = fs::read_dir(&self.dir)
            .expect("bus")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                !p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(".tmp"))
            })
            .collect();
        v.sort();
        v
    }
}

struct World {
    dir: PathBuf,
    nodes: Vec<Node>,
    bus: Bus,
    max_unit: usize,
}

impl World {
    fn open(dir: &Path) -> World {
        let bus_dir = dir.join("bus");
        fs::create_dir_all(&bus_dir).expect("bus");
        let now = now_ms();
        let mut nodes = Vec::new();
        for n in NAMES {
            let mut node = Node::open(&opts(dir, n), now).expect("open");
            for p in NAMES.iter().filter(|p| **p != n) {
                node.add_peer(npub(p), dest(p), now).expect("peer");
            }
            // its lane is open: the bus takes what is sent from it
            node.on_destination_state(node.lane1(), true, now)
                .expect("E5");
            nodes.push(node);
        }
        let mut w = World {
            dir: dir.to_owned(),
            nodes,
            bus: Bus {
                dir: bus_dir,
                seq: 0,
            },
            max_unit: 0,
        };
        w.flush();
        w
    }

    fn i(name: &str) -> usize {
        NAMES.iter().position(|n| *n == name).expect("name")
    }

    fn flush(&mut self) {
        for (i, n) in NAMES.iter().enumerate() {
            // The datagrams (A7) of the node's actions; its local
            // Destinations' state actions have no network to apply to here.
            for a in self.nodes[i].take_actions() {
                if let inim_transport_api::Action::Send { to, bytes, .. } = a {
                    assert!(bytes.len() <= inim_wire::FRAME_SIZE, "G0");
                    self.max_unit = self.max_unit.max(bytes.len());
                    self.bus.put(&dest(n), &to, &bytes);
                }
            }
        }
    }

    /// Delivers what is on the bus and ticks due nodes, once.
    fn round(&mut self) -> bool {
        let mut did = false;
        for f in self.bus.files() {
            let Ok(b) = fs::read(&f) else { continue };
            if b.len() < 64 {
                let _ = fs::remove_file(&f);
                continue;
            }
            let from: Dest = b[..32].try_into().expect("from");
            let to: Dest = b[32..64].try_into().expect("to");
            if let Some(i) = NAMES.iter().position(|n| dest(n) == to) {
                let lane = self.nodes[i].lane1();
                self.nodes[i]
                    .on_datagram(lane, from, &b[64..], now_ms())
                    .expect("datagram");
            }
            fs::remove_file(&f).expect("consume");
            self.flush();
            did = true;
        }
        let now = now_ms();
        for i in 0..NAMES.len() {
            if self.nodes[i].next_wake().is_some_and(|w| w <= now) {
                self.nodes[i].on_tick(now).expect("tick");
                did = true;
            }
        }
        self.flush();
        did
    }

    fn quiet(&self) -> bool {
        self.bus.files().is_empty() && self.nodes.iter().all(Node::is_idle)
    }

    fn run(&mut self, ms: u64) {
        let until = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < until {
            if !self.round() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn settle(&mut self, max_ms: u64) -> bool {
        let until = Instant::now() + Duration::from_millis(max_ms);
        while Instant::now() < until {
            if self.quiet() {
                return true;
            }
            if !self.round() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        self.quiet()
    }
}

fn read_u64(p: &Path) -> Option<u64> {
    fs::read_to_string(p).ok()?.trim().parse().ok()
}

fn write_durable(p: &Path, s: &str) {
    let tmp = p.with_extension("tmp");
    fs::write(&tmp, s).expect("write");
    fs::File::open(&tmp)
        .expect("open")
        .sync_all()
        .expect("sync");
    fs::rename(&tmp, p).expect("rename");
}

fn text(k: u64) -> String {
    if k % 5 == 4 {
        format!("k{k} {}", "p".repeat(10_000 + (k as usize * 137) % 10_000))
    } else {
        format!("k{k}")
    }
}

fn child_setup(dir: &Path) {
    let mut w = World::open(dir);
    let bob = npub("bob");
    let op = w.nodes[0]
        .create_group("kill", &[bob], &[], now_ms())
        .expect("create");
    w.flush();
    let mut group = None;
    let until = Instant::now() + Duration::from_secs(60);
    while Instant::now() < until && (group.is_none() || !w.quiet()) {
        w.round();
        for e in w.nodes[0].take_events() {
            if let NodeEvent::GroupCreated { op: o, group: g } = e
                && o == op
            {
                group = Some(g);
            }
        }
    }
    let g = group.expect("group");
    assert!(w.settle(60_000));
    write_durable(&dir.join("group"), &hex::encode(&g));
    write_durable(&dir.join("base"), &(now_ms() / 1000).to_string());
}

fn has_carol(w: &World, i: usize, g: &GroupId) -> bool {
    let ms = w.nodes[i].host().engine.members(g).expect("members");
    ms.iter().any(|m| m.id.as_slice() == npub("carol"))
}

/// Both who write know Carol as a member: what one writes who has not got her
/// invitation yet is not for her. An operation under way (the KeyPackage asked
/// for, nothing committed) ends with the process: a kill right after step 30
/// loses the invite, and it is made again, as a user would.
fn wait_for_carol(w: &mut World, g: &GroupId) {
    let until = Instant::now() + Duration::from_secs(60);
    while !has_carol(w, 0, g) || !has_carol(w, 1, g) {
        assert!(Instant::now() < until, "Carol invited, not added");
        w.run(500);
        if !has_carol(w, 0, g) {
            let _ = w.nodes[0].invite(g.as_slice(), &[npub("carol")], now_ms());
            w.flush();
        }
    }
}

fn child_run(dir: &Path) {
    let mut w = World::open(dir);
    fs::write(dir.join("ready"), b"").expect("ready");
    let g = hex::decode(fs::read_to_string(dir.join("group")).expect("group").trim()).expect("hex");
    let base = read_u64(&dir.join("base")).expect("base");
    let step_file = dir.join("step");
    let mut k = read_u64(&step_file).unwrap_or(0);
    let gid = GroupId::new(g.clone());
    while k < STEPS {
        if k > 30 {
            wait_for_carol(&mut w, &gid);
        }
        let now = now_ms();
        let who = usize::from(!k.is_multiple_of(2));
        if k % 10 == 9 {
            let _ = w.nodes[0].rename(&g, &format!("rename {k}"), now);
        } else if k == 30 {
            let _ = w.nodes[0].invite(&g, &[npub("carol")], now);
        } else {
            w.nodes[who]
                .send_text(&g, &text(k), base + k, now)
                .expect("send");
        }
        w.flush();
        k += 1;
        write_durable(&step_file, &k.to_string());
        w.run(150);
    }
    fs::write(dir.join("workload.done"), b"").expect("done");
    child_final(dir, &g, &mut w);
}

fn texts_of(w: &World, i: usize, g: &[u8]) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for r in w.nodes[i].db().messages(g).expect("messages") {
        if r.direction == Direction::In && r.kind == 9 {
            let app =
                inim_mls::cgka_traits::app_event::MarmotAppEvent::decode(&r.payload).expect("app");
            *m.entry(app.content).or_insert(0usize) += 1;
        }
    }
    m
}

fn child_final(dir: &Path, g: &[u8], w: &mut World) {
    let settled = w.settle(600_000);
    let mut problems = Vec::new();
    if !settled {
        problems.push("not settled".to_owned());
    }
    // Every logical message exactly once at each receiver of its time.
    let carol_joined_at = 31;
    let (alice, bob, carol) = (World::i("alice"), World::i("bob"), World::i("carol"));
    let (ta, tb, tc) = (
        texts_of(w, alice, g),
        texts_of(w, bob, g),
        texts_of(w, carol, g),
    );
    let mut checked = 0;
    for k in 0..STEPS {
        if k % 10 == 9 || k == 30 {
            continue;
        }
        let t = text(k);
        let receivers: [(&str, &BTreeMap<String, usize>); 2] = if k.is_multiple_of(2) {
            [("bob", &tb), ("carol", &tc)]
        } else {
            [("alice", &ta), ("carol", &tc)]
        };
        for (name, m) in receivers {
            let n = m.get(&t).copied().unwrap_or(0);
            if name == "carol" && k < carol_joined_at {
                if n > 1 {
                    problems.push(format!("{name} k{k} {n} times"));
                }
                continue;
            }
            if n != 1 {
                problems.push(format!("{name} k{k} {n} times"));
            }
            checked += 1;
        }
    }
    let gid = GroupId::new(g.to_vec());
    let snaps: Vec<_> = (0..3)
        .map(|i| {
            w.nodes[i]
                .host()
                .engine
                .conformance_group_snapshot(&gid)
                .expect("snapshot")
        })
        .collect();
    if snaps.iter().any(|s| s != &snaps[0]) {
        problems.push("snapshots differ".into());
    }
    for (i, n) in NAMES.iter().enumerate() {
        if w.nodes[i].group_status(g).expect("status") == GroupStatus::Forked {
            problems.push(format!("{n} forked"));
        }
    }
    // A fresh message from each node arrives.
    let t = now_ms() / 1000 + 1_000;
    for (i, n) in NAMES.iter().enumerate() {
        w.nodes[i]
            .send_text(g, &format!("fresh {n}"), t + i as u64, now_ms())
            .expect("fresh");
        w.flush();
    }
    w.settle(120_000);
    for (i, n) in NAMES.iter().enumerate() {
        let m = texts_of(w, i, g);
        for o in NAMES.iter().filter(|o| *o != n) {
            if m.get(&format!("fresh {o}")).copied().unwrap_or(0) != 1 {
                problems.push(format!("{n} lacks fresh {o}"));
            }
        }
    }
    // The kept events say what the databases say (EV3).
    for (i, n) in NAMES.iter().enumerate() {
        let bad = inim_node::sim::check_events(&w.nodes[i]);
        problems.extend(bad.into_iter().map(|b| format!("events of {n}: {b}")));
    }
    let epoch = snaps[0].epoch;
    let _ = w.nodes[0].host().engine.epoch(&gid);
    let result = if problems.is_empty() {
        format!(
            "PASS: {checked} deliveries checked, each exactly once; snapshots equal at epoch {epoch}; fresh messages from all three; largest datagram {} B",
            w.max_unit
        )
    } else {
        format!("FAIL: {problems:?}")
    };
    write_durable(&w.dir.join("result.txt"), &result);
    let _ = dir;
}

#[test]
#[ignore = "child process of c2_sigkill_stress"]
fn c2_child() {
    let Ok(dir) = std::env::var(DIR_ENV) else {
        return;
    };
    let dir = PathBuf::from(dir);
    match std::env::var(PHASE_ENV).as_deref() {
        Ok("setup") => child_setup(&dir),
        Ok("run") => child_run(&dir),
        other => panic!("unknown phase {other:?}"),
    }
}

fn spawn(dir: &Path, phase: &str, n: usize) -> std::process::Child {
    let log = fs::File::create(dir.join(format!("child-{n:02}-{phase}.log"))).expect("log");
    Command::new(std::env::current_exe().expect("exe"))
        .args([
            "--exact",
            "c2_child",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(DIR_ENV, dir)
        .env(PHASE_ENV, phase)
        .stdout(log.try_clone().expect("log"))
        .stderr(log)
        .stdin(Stdio::null())
        .spawn()
        .expect("spawn child")
}

fn child_log(dir: &Path, n: usize, phase: &str) -> String {
    fs::read_to_string(dir.join(format!("child-{n:02}-{phase}.log"))).unwrap_or_default()
}

#[test]
fn c2_sigkill_stress() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().to_path_buf();
    let status = spawn(&dir, "setup", 0).wait().expect("setup");
    assert!(
        status.success(),
        "setup failed:\n{}",
        child_log(&dir, 0, "setup")
    );
    let mut seed: u64 = 0x1E10_0E0A_5EED_0003;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut kills = Vec::new();
    let mut late = 0;
    let mut n = 1;
    while kills.len() < KILLS && n < 1000 {
        let anywhere = next().is_multiple_of(3);
        let after = Duration::from_millis(if anywhere {
            next() % 1_500
        } else {
            next() % 600
        });
        let _ = fs::remove_file(dir.join("ready"));
        let mut child = spawn(&dir, "run", n);
        let started = Instant::now();
        let mut exited = None;
        let mut armed = if anywhere { Some(started) } else { None };
        loop {
            if let Some(s) = child.try_wait().expect("try_wait") {
                exited = Some(s);
                break;
            }
            if armed.is_none() && dir.join("ready").exists() {
                armed = Some(Instant::now());
            }
            if armed.is_some_and(|t| t.elapsed() >= after) {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(600),
                "run {n} hangs"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        match exited {
            Some(s) => assert!(
                s.success(),
                "run {n} failed:\n{}",
                child_log(&dir, n, "run")
            ),
            None => {
                child.kill().expect("SIGKILL");
                child.wait().expect("reap");
                if dir.join("workload.done").exists() {
                    late += 1;
                } else {
                    let step = read_u64(&dir.join("step")).unwrap_or(0);
                    kills.push(format!(
                        "{}{}@{step}",
                        if anywhere { "s+" } else { "r+" },
                        after.as_millis()
                    ));
                }
            }
        }
        n += 1;
        if dir.join("workload.done").exists() && kills.len() < KILLS {
            break;
        }
    }
    assert_eq!(kills.len(), KILLS, "kills during the workload (runs {n})");
    println!("kills {kills:?}");
    let _ = fs::remove_file(dir.join("result.txt"));
    let started = Instant::now();
    let status = spawn(&dir, "run", n).wait().expect("final run");
    assert!(
        status.success(),
        "final run failed:\n{}",
        child_log(&dir, n, "run")
    );
    let result = fs::read_to_string(dir.join("result.txt")).expect("result");
    support::report(&format!(
        "C2 SIGKILL during the workload (ms after spawn s+ / after open r+, @step) {kills:?}; later kills {late}; runs {n}; final run {:.1}s; {result}",
        started.elapsed().as_secs_f32()
    ));
    assert!(result.starts_with("PASS"), "{result}");
}

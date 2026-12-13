//! E0-4e: SIGKILL stress. A child process runs a scripted Alice–Bob exchange
//! under the host contract H1–H4 on encrypted files with a file bus; the
//! parent kills it at seeded random times, then lets it finish.
//! Criteria: docs/plans/e0-test-matrix.md.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::cgka_traits::engine::{CgkaEngine, CreateGroupRequest, GroupEvent, SendIntent};
use inim_mls::cgka_traits::transport::{TransportEnvelope, TransportMessage};
use inim_mls::cgka_traits::types::{GroupId, MemberId};
use inim_mls::host::{Host, Wire};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use support::key_of;

const STEPS: u64 = 60;

/// Workload length: `STEPS` for the row of record; `INIM_E0_STEPS` for
/// longer exploratory runs (inherited by the child).
fn steps() -> u64 {
    std::env::var("INIM_E0_STEPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(STEPS)
}
const KILLS: usize = 15;
const DIR_ENV: &str = "INIM_E0_KILL_DIR";
const PHASE_ENV: &str = "INIM_E0_KILL_PHASE";

// ---------------------------------------------------------------- child --

#[derive(Serialize, Deserialize)]
struct FileFrame {
    from: String,
    to: String,
    msg: TransportMessage,
}

struct FileWire {
    bus: PathBuf,
}

impl Wire for FileWire {
    fn send(&mut self, from: &MemberId, to: &MemberId, msg: &TransportMessage) {
        let frame = FileFrame {
            from: hex::encode(from.as_slice()),
            to: hex::encode(to.as_slice()),
            msg: msg.clone(),
        };
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let name = format!("{nanos:024}-{}", &hex::encode(msg.id.as_slice())[..12]);
        let tmp = self.bus.join(format!(".tmp-{name}"));
        fs::write(&tmp, serde_json::to_vec(&frame).expect("json")).expect("write frame");
        fs::rename(&tmp, self.bus.join(name)).expect("publish frame");
    }
}

struct Side {
    name: &'static str,
    host: Host,
    db: Connection,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_millis() as u64
}

fn open_side(dir: &Path, name: &'static str) -> Side {
    let host = Host::open(
        &dir.join(format!("{name}.engine.db")),
        &key_of(&format!("root/{name}")),
        &key_of(&format!("nostr/{name}")),
        None, // the engine's system clock, as in production
    )
    .expect("open host");
    let db = Connection::open(dir.join(format!("{name}.inim.db"))).expect("inim db");
    db.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
         CREATE TABLE IF NOT EXISTS msgs(app_id TEXT PRIMARY KEY, author TEXT NOT NULL, content TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS steps(step INTEGER PRIMARY KEY);
         CREATE TABLE IF NOT EXISTS stats(k TEXT PRIMARY KEY, n INTEGER NOT NULL);",
    )
    .expect("schema");
    Side { name, host, db }
}

fn bump(db: &Connection, k: &str) {
    db.execute(
        "INSERT INTO stats(k, n) VALUES (?1, 1) ON CONFLICT(k) DO UPDATE SET n = n + 1",
        params![k],
    )
    .expect("stats");
}

fn stat(db: &Connection, k: &str) -> i64 {
    db.query_row("SELECT n FROM stats WHERE k = ?1", params![k], |r| r.get(0))
        .unwrap_or(0)
}

fn log_events(dir: &Path, side: &mut Side) {
    for e in side.host.engine.drain_events() {
        if matches!(e, GroupEvent::GroupUnrecoverable { .. }) {
            let line = format!("{}: {e:?}\n", side.name);
            let mut old = fs::read_to_string(dir.join("unrecoverable.log")).unwrap_or_default();
            old.push_str(&line);
            fs::write(dir.join("unrecoverable.log"), old).expect("log");
        }
        if matches!(e, GroupEvent::PendingCommitRecovered { .. }) {
            bump(&side.db, "pending_commit_recovered");
        }
    }
}

/// H3 projection into the side's INIM database (idempotent by app event id).
fn project(side: &mut Side) {
    let db = &side.db;
    side.host
        .project(|event| {
            if let GroupEvent::MessageReceived {
                sender, payload, ..
            } = event
            {
                let app = MarmotAppEvent::decode(payload).map_err(|e| e.to_string())?;
                let n = db
                    .execute(
                        "INSERT OR IGNORE INTO msgs(app_id, author, content) VALUES (?1, ?2, ?3)",
                        params![app.id, hex::encode(sender.as_slice()), app.content],
                    )
                    .map_err(|e| e.to_string())?;
                if n == 0 {
                    bump(db, "repeat_projection");
                }
            }
            Ok(())
        })
        .expect("project");
}

fn bus_files(bus: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(bus)
        .expect("bus")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            !p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        })
        .collect();
    v.sort();
    v
}

/// Delivers every bus frame (H3), routes ACKs (H2). Returns frames handled.
fn pump(dir: &Path, sides: &mut [Side; 2], wire: &mut FileWire) -> usize {
    let mut handled = 0;
    for path in bus_files(&wire.bus) {
        let frame: FileFrame =
            serde_json::from_slice(&fs::read(&path).expect("frame")).expect("frame json");
        let r = usize::from(hex::encode(sides[1].host.id.as_slice()) == frame.to);
        let s = 1 - r;
        let to = sides[r].host.id.clone();
        let id = frame.msg.id.clone();
        let welcome = matches!(frame.msg.envelope, TransportEnvelope::Welcome { .. });
        let received = sides[r].host.receive(frame.msg).expect("receive");
        log_events(dir, &mut sides[r]);
        if received.ackable() {
            if welcome {
                sides[s].host.on_welcome_ack(&id).expect("welcome ack");
            } else {
                sides[s].host.on_ack(&id, &to, wire).expect("ack");
            }
            log_events(dir, &mut sides[s]);
        }
        project(&mut sides[r]);
        fs::remove_file(&path).expect("consume frame");
        handled += 1;
    }
    handled
}

/// Step k: who acts and what. Every 10th step (k % 10 == 9) Alice renames.
fn step_plan(k: u64) -> (usize, Option<String>) {
    if k % 10 == 9 {
        (0, None)
    } else if k.is_multiple_of(2) {
        (0, Some(format!("a{k}")))
    } else {
        (1, Some(format!("b{k}")))
    }
}

fn step_done(side: &Side, k: u64) -> bool {
    side.db
        .query_row(
            "SELECT 1 FROM steps WHERE step = ?1",
            params![k as i64],
            |_| Ok(()),
        )
        .is_ok()
}

fn child_setup(dir: &Path) {
    let mut wire = FileWire {
        bus: dir.join("bus"),
    };
    fs::create_dir_all(&wire.bus).expect("bus dir");
    let mut sides = [open_side(dir, "alice"), open_side(dir, "bob")];
    let kp = sides[1].host.engine.fresh_key_package().expect("kp");
    let gid = sides[0]
        .host
        .create_group(
            CreateGroupRequest {
                name: "kill".into(),
                description: String::new(),
                members: vec![kp],
                required_features: vec![],
                app_components: vec![],
                initial_admins: vec![],
            },
            &mut wire,
        )
        .expect("create");
    while pump(dir, &mut sides, &mut wire) > 0 {}
    sides[1].host.engine.epoch(&gid).expect("bob joined");
    fs::write(dir.join("gid"), hex::encode(gid.as_slice())).expect("gid");
}

fn child_run(dir: &Path) {
    let gid =
        GroupId::new(hex::decode(fs::read_to_string(dir.join("gid")).expect("gid")).expect("hex"));
    let mut wire = FileWire {
        bus: dir.join("bus"),
    };
    let mut sides = [open_side(dir, "alice"), open_side(dir, "bob")];
    // H4
    for side in sides.iter_mut() {
        bump(&side.db, "starts");
        log_events(dir, side);
        project(side);
        side.host.resume(now_ms(), &mut wire).expect("resume");
    }
    // Tells the parent that H4 is done and the workload loop starts.
    fs::write(dir.join("ready"), std::process::id().to_string()).expect("ready");
    let deadline = Instant::now() + Duration::from_secs(600);
    loop {
        assert!(Instant::now() < deadline, "child did not finish");
        pump(dir, &mut sides, &mut wire);
        let mut wait: Option<u64> = None;
        for side in sides.iter_mut() {
            let d = side
                .host
                .advance(&gid, now_ms(), &mut wire)
                .expect("advance");
            log_events(dir, side);
            project(side);
            if let Some(d) = d {
                wait = Some(wait.map_or(d, |w| w.min(d)));
            }
        }
        if !bus_files(&wire.bus).is_empty() {
            continue;
        }
        let next = (0..steps()).find(|k| !step_done(&sides[step_plan(*k).0], *k));
        if std::env::var_os("INIM_E0_DEBUG").is_some() {
            use inim_mls::cgka_traits::storage::OutboundIntentStorage;
            let q = sides[1]
                .host
                .storage
                .list_queued_outbound_intents(&gid)
                .map(|v| v.len());
            let fa = sides[0].host.engine.outbound_fanouts().map(|v| v.len());
            let fb = sides[1].host.engine.outbound_fanouts().map(|v| v.len());
            eprintln!("dbg next={next:?} wait={wait:?} bob_queued={q:?} fanouts a={fa:?} b={fb:?}");
        }
        match next {
            Some(k) => {
                let (actor, text) = step_plan(k);
                let side = &mut sides[actor];
                match text {
                    Some(text) => {
                        side.host
                            .send_app(&gid, 1_000 + k, &text, now_ms(), &mut wire)
                            .expect("send");
                    }
                    None => {
                        side.host
                            .commit(
                                &gid,
                                SendIntent::UpdateGroupData {
                                    group_id: gid.clone(),
                                    name: Some(format!("r{k}")),
                                    description: None,
                                },
                                now_ms(),
                                &mut wire,
                            )
                            .expect("rename");
                    }
                }
                log_events(dir, side);
                side.db
                    .execute("INSERT INTO steps(step) VALUES (?1)", params![k as i64])
                    .expect("step");
            }
            None if wait.is_none() => break,
            None => std::thread::sleep(Duration::from_millis(wait.unwrap_or(10).clamp(10, 200))),
        }
    }
    fs::write(dir.join("workload.done"), b"done").expect("marker");
    child_final(dir, &gid, &mut sides, &mut wire);
}

fn contents(side: &Side) -> Vec<String> {
    let mut stmt = side.db.prepare("SELECT content FROM msgs").expect("select");
    let mut v: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .expect("rows")
        .map(|r| r.expect("row"))
        .collect();
    v.sort();
    v
}

fn child_final(dir: &Path, gid: &GroupId, sides: &mut [Side; 2], wire: &mut FileWire) {
    let expect = |actor: usize| -> Vec<String> {
        let mut v: Vec<String> = (0..steps())
            .filter_map(|k| match step_plan(k) {
                (a, Some(t)) if a == actor => Some(t),
                _ => None,
            })
            .collect();
        v.sort();
        v
    };
    // Exactly once: one row per logical message, all present, nothing else.
    let bob_has: Vec<String> = contents(&sides[1])
        .into_iter()
        .filter(|c| !c.starts_with("final"))
        .collect();
    let alice_has: Vec<String> = contents(&sides[0])
        .into_iter()
        .filter(|c| !c.starts_with("final"))
        .collect();
    assert_eq!(bob_has, expect(0), "bob's projection");
    assert_eq!(alice_has, expect(1), "alice's projection");
    let unrec = fs::read_to_string(dir.join("unrecoverable.log")).unwrap_or_default();
    assert!(unrec.is_empty(), "GroupUnrecoverable: {unrec}");
    let ea = sides[0].host.engine.epoch(gid).expect("epoch").0;
    let eb = sides[1].host.engine.epoch(gid).expect("epoch").0;
    assert_eq!(ea, eb, "epochs");
    assert_eq!(
        sides[0].host.exporter(gid).expect("exp"),
        sides[1].host.exporter(gid).expect("exp"),
        "exporter secrets"
    );
    let name_a = sides[0].host.engine.group_record(gid).expect("rec").name;
    let name_b = sides[1].host.engine.group_record(gid).expect("rec").name;
    assert_eq!(name_a, name_b);
    assert_eq!(name_a, format!("r{}", steps() - 1));
    // A fresh message each way.
    sides[0]
        .host
        .send_app(gid, 9_000_001, "final-a", now_ms(), wire)
        .expect("final a");
    sides[1]
        .host
        .send_app(gid, 9_000_002, "final-b", now_ms(), wire)
        .expect("final b");
    for _ in 0..20 {
        pump(dir, sides, wire);
    }
    assert!(contents(&sides[1]).contains(&"final-a".to_owned()));
    assert!(contents(&sides[0]).contains(&"final-b".to_owned()));
    let report = format!(
        "PASS epoch={ea} name={name_a} msgs_to_bob={} msgs_to_alice={} starts_alice={} starts_bob={} \
         repeat_projection_alice={} repeat_projection_bob={} pending_commit_recovered_alice={} pending_commit_recovered_bob={}\n",
        bob_has.len(),
        alice_has.len(),
        stat(&sides[0].db, "starts"),
        stat(&sides[1].db, "starts"),
        stat(&sides[0].db, "repeat_projection"),
        stat(&sides[1].db, "repeat_projection"),
        stat(&sides[0].db, "pending_commit_recovered"),
        stat(&sides[1].db, "pending_commit_recovered"),
    );
    fs::write(dir.join("result.txt"), report).expect("result");
}

/// The child entry point: runs only when the parent sets the environment.
#[test]
#[ignore = "child process of e0_4e_sigkill_stress"]
fn e0_4e_child() {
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

// --------------------------------------------------------------- parent --

fn spawn(dir: &Path, phase: &str, n: usize) -> std::process::Child {
    let log = fs::File::create(dir.join(format!("child-{n:02}-{phase}.log"))).expect("log");
    Command::new(std::env::current_exe().expect("exe"))
        .args([
            "--exact",
            "e0_4e_child",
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
fn e0_4e_sigkill_stress() {
    let tmp = tempfile::tempdir().expect("tempdir");
    // Kept on failure for inspection (the path is in the panic message).
    let keep = tmp.path().to_path_buf();
    let dir = keep.as_path();
    let guard = KeepOnPanic(Some(tmp));
    let status = spawn(dir, "setup", 0).wait().expect("setup");
    assert!(
        status.success(),
        "setup failed:\n{}",
        child_log(dir, 0, "setup")
    );

    // Seeded xorshift: the same kill times on every run of the test.
    // INIM_E0_KILLS / INIM_E0_SEED: longer exploratory runs; the row of
    // record uses the defaults.
    let kills_wanted: usize = std::env::var("INIM_E0_KILLS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(KILLS);
    let mut seed: u64 = std::env::var("INIM_E0_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0x1E10_0E0A_5EED_0004);
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    // Only kills that land before the scripted workload is finished count
    // (a kill during the final check proves nothing about the workload).
    let mut kills = Vec::new();
    let mut late_kills = 0;
    let mut n = 1;
    while kills.len() < kills_wanted && n < 1000 {
        // One kill in three lands anywhere from the start (open, hydrate,
        // H4 included); the others land in the workload loop, a seeded delay
        // after the child reports H4 done.
        let anywhere = next().is_multiple_of(3);
        let after = Duration::from_millis(if anywhere { next() % 250 } else { next() % 150 });
        let _ = fs::remove_file(dir.join("ready"));
        let mut child = spawn(dir, "run", n);
        let started = Instant::now();
        let mut exited = None;
        let mut armed_at = if anywhere { Some(started) } else { None };
        loop {
            if let Some(s) = child.try_wait().expect("try_wait") {
                exited = Some(s);
                break;
            }
            if armed_at.is_none() && dir.join("ready").exists() {
                armed_at = Some(Instant::now());
            }
            if armed_at.is_some_and(|t| t.elapsed() >= after) {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(120),
                "run {n} hangs"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        match exited {
            Some(s) => assert!(s.success(), "run {n} failed:\n{}", child_log(dir, n, "run")),
            None => {
                child.kill().expect("SIGKILL"); // SIGKILL on Unix
                child.wait().expect("reap");
                if dir.join("workload.done").exists() {
                    late_kills += 1;
                } else {
                    kills.push(format!(
                        "{}{}",
                        if anywhere { "s+" } else { "r+" },
                        after.as_millis()
                    ));
                }
            }
        }
        n += 1;
        if dir.join("workload.done").exists() && kills.len() < kills_wanted {
            break;
        }
    }
    assert_eq!(
        kills.len(),
        kills_wanted,
        "kills during the workload (runs {n})"
    );
    let _ = fs::remove_file(dir.join("result.txt"));
    let started = Instant::now();
    let status = spawn(dir, "run", n).wait().expect("final run");
    assert!(
        status.success(),
        "final run failed:\n{}",
        child_log(dir, n, "run")
    );
    let result = fs::read_to_string(dir.join("result.txt")).expect("result");
    support::report(&format!(
        "E0-4e kills during the workload (s+ms after spawn, r+ms after H4) {kills:?}; later kills {late_kills}; runs {n}; final run {:.1}s; {result}",
        started.elapsed().as_secs_f32()
    ));
    assert!(result.starts_with("PASS"));
    drop(guard);
}

struct KeepOnPanic(Option<tempfile::TempDir>);

impl Drop for KeepOnPanic {
    fn drop(&mut self) {
        if std::thread::panicking()
            && let Some(t) = self.0.take()
        {
            eprintln!("E0-4e state kept at {}", t.keep().display());
        }
    }
}

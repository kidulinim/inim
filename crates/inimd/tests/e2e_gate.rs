//! What is left of the MVP gate, on real routers (Phase 5 patch P5.6): rows GT8,
//! GT9 and GF1 … GF3 of docs/plans/p5-test-matrix.md. Ignored: run by
//! crates/ci/p4-stand.sh (part `gate`) on a stand of its own, after the rows of
//! tests/transit.rs:
//!
//!   INIM_STAND_SOCKDIR  the stand's socket directory (Carol is attached to its
//!                       router cli)
//!   INIM_STAND_WDIR     the stand's directory (ff1/, ff2/: explicit peers;
//!                       reseed.zip: the first peers of Alice's and Bob's
//!                       routers)
//!   INIM_STAND_OUT      report directory: p4-gate.txt (one line per row),
//!                       gate/<name>.log and gate/<name>.router.log
//!   INIM_TEST_ROUTER    the fork's router, run by Alice's and Bob's inimd
//!   INIM_CLI            the program `inim`
//!
//! Transit is tried at Alice's router, damage at Bob, side by side: the tunnels
//! of others end while Bob's databases are spoiled and mended.

mod e2e_support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use e2e_support::{
    Daemon, ask_router, both_ways, dests_in, env, kill, known_at, out_dir, router_hash, signal,
    wait,
};
use inim_core::{Core, CoreConfig, Key32, ProfilePaths, UnlockSecret};
use inim_i2cp::client::I2cp;
use inim_i2cp::keys::{LocalKeys, x25519_generate};
use inim_i2cp::ls2::{create_leaseset2_body, now_secs};
use inim_i2cp::msg::{FromRouter, ToRouter, session_config};
use rustix::process::Signal;
use serde_json::{Value, json};
use tokio::net::UnixStream;

const READY_S: u64 = 60;
const CONTACT_S: u64 = 600;
const MESSAGE_S: u64 = 300;
/// A session through Alice's router; and how long one must not get ready.
const SESSION_S: u64 = 90;
const REFUSED_S: u64 = 60;
/// `G` in her RouterInfo, or gone from it.
const MARK_S: u64 = 10;
/// One text between two that have a conversation.
const TEXT_S: u64 = 30;
/// A tunnel lives ten minutes and goes within the one after them.
const TUNNELS_S: u64 = 12 * 60;
const FAILED_S: u64 = 120;
/// A router of the stand whose handshake with another one was cut off takes
/// nobody else from that address (all are at 127.0.0.1) until it clears its
/// list, every 28 to 33 s (`NTCP2_TERMINATION_CHECK_TIMEOUT`). Whoever it
/// turned away takes it for unreachable for minutes, and with two floodfills
/// there is no other way: CI run 52527936931, where his router was started
/// twice within 7 s. So he starts this long after his last router ended.
const LET_GO_S: u64 = 35;

struct Rows(Vec<&'static str>);

impl Rows {
    fn row(&mut self, row: &'static str, ok: bool, facts: &str) {
        e2e_support::report("GATE", "p4-gate.txt", row, ok, facts);
        if !ok {
            self.0.push(row);
        }
    }
}

/// The stand's session options: two hops, the two floodfills.
fn stand_options() -> Vec<String> {
    let wdir = PathBuf::from(env("INIM_STAND_WDIR"));
    let peers: Vec<String> = ["ff1", "ff2"]
        .iter()
        .map(|f| inim_i2cp::base::b64_encode(&router_hash(&wdir.join(f).join("data/router.info"))))
        .collect();
    [
        "--test-net",
        "77",
        "--session-option",
        "inbound.length=2",
        "--session-option",
        "outbound.length=2",
        "--session-option",
        &format!("explicitPeers={}", peers.join(",")),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// He starts again to be reached by others ([`LET_GO_S`]).
fn back(d: &mut Daemon) -> bool {
    std::thread::sleep(Duration::from_secs(LET_GO_S));
    d.start_again();
    d.wait_running(READY_S)
}

struct People {
    dir: PathBuf,
    logs: PathBuf,
}

impl People {
    fn router_log(&self, name: &str) -> PathBuf {
        self.logs.join(format!("{name}.router.log"))
    }

    fn start(&self, name: &'static str, mut args: Vec<String>) -> Daemon {
        args.extend(stand_options());
        let log = self.logs.join(format!("{name}.log"));
        let d = Daemon::start(name, &self.dir.join(name), &log, args, None);
        d.init(&self.dir.join(format!("{name}.key")));
        d
    }

    fn own_router(&self, name: &'static str) -> Daemon {
        let seed = PathBuf::from(env("INIM_STAND_WDIR")).join("reseed.zip");
        let args = [
            "--router".into(),
            env("INIM_TEST_ROUTER"),
            "--reseed-file".into(),
            seed.display().to_string(),
            "--router-log".into(),
            self.router_log(name).display().to_string(),
            "--router-loglevel".into(),
            "info".into(),
        ];
        self.start(name, args.to_vec())
    }

    fn at_cli(&self, name: &'static str) -> Daemon {
        let args = [
            "--router-i2cp".into(),
            cli_socket("i2cp").display().to_string(),
            "--router-control".into(),
            cli_socket("ctl").display().to_string(),
        ];
        self.start(name, args.to_vec())
    }
}

fn cli_socket(which: &str) -> PathBuf {
    PathBuf::from(env("INIM_STAND_SOCKDIR")).join(format!("cli-{which}.sock"))
}

fn control(d: &Daemon) -> PathBuf {
    d.dir().join("router/ctl.sock")
}

/// They have a conversation: `b` uses an invitation of `a`.
fn meet(a: &Daemon, b: &Daemon) -> bool {
    let i = a.ok(
        "invite.create",
        json!({ "auto_accept": true, "name": a.name }),
    );
    b.ok("invite.accept", json!({ "uri": i["uri"], "name": b.name }));
    let (na, nb) = (a.npub(), b.npub());
    wait(CONTACT_S, || {
        a.conversations(&nb).len() == 1 && b.conversations(&na).len() == 1
    })
}

// ---- transit ------------------------------------------------------------

/// Whether a router says of itself that it relays nothing: `G` among the
/// `caps` of its RouterInfo (those of its addresses stand before them).
fn marked(d: &Daemon) -> bool {
    let f = d.dir().join("router/data/router.info");
    let b = std::fs::read(f).expect("router.info");
    let key = b"\x04caps=";
    let at = (b.windows(key.len()).rposition(|w| w == key)).expect("caps") + key.len();
    let n = usize::from(b[at]);
    b[at + 1..at + 1 + n].contains(&b'G')
}

/// Numbers of the router's own: tunnels of others now, taken and refused since
/// it started.
fn tunnels(d: &Daemon) -> [u64; 3] {
    let m = ask_router(&control(d), async |c| c.transit_get().await).expect("transit.get");
    ["transit_tunnels", "accepted", "declined"].map(|k| {
        m[&k.into()]
            .as_uint()
            .unwrap_or_else(|| panic!("{k} in {m:?}"))
    })
}

/// A session on the stand's router `cli`, all tunnels of which go through one
/// router; on a thread of its own until it is dropped.
struct Session {
    over: std::sync::Arc<AtomicBool>,
    ready: std::sync::Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Result<(), String>>>,
}

impl Session {
    fn through(router: [u8; 32]) -> Session {
        let [over, ready] = [(); 2].map(|()| std::sync::Arc::new(AtomicBool::new(false)));
        let (o, r) = (over.clone(), ready.clone());
        let thread = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("runtime")
                .block_on(Self::run(router, &o, &r))
                .map_err(|e| e.to_string())
        });
        Session {
            over,
            ready,
            thread: Some(thread),
        }
    }

    async fn run(
        router: [u8; 32],
        over: &AtomicBool,
        ready: &AtomicBool,
    ) -> Result<(), inim_i2cp::Error> {
        let options: BTreeMap<String, String> = [
            ("i2cp.dontPublishLeaseSet", "true".to_owned()),
            ("inbound.length", "1".to_owned()),
            ("outbound.length", "1".to_owned()),
            ("inbound.quantity", "2".to_owned()),
            ("outbound.quantity", "2".to_owned()),
            ("explicitPeers", inim_i2cp::base::b64_encode(&router)),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        let (keys, private) = (LocalKeys::generate()?, x25519_generate()?);
        let socket = UnixStream::connect(cli_socket("i2cp")).await.expect("cli");
        let mut c = I2cp::connect(socket).await?;
        let config = session_config(&keys, &options, c.router_date_ms())?;
        let session = c.create_session(config, &mut Vec::new()).await?;
        let mut published = 0;
        while !over.load(Ordering::SeqCst) {
            let next = tokio::time::timeout(Duration::from_millis(200), c.recv()).await;
            let leases = match next {
                Ok(Ok(FromRouter::RequestVariableLeaseSet { leases, .. })) => leases,
                Ok(Ok(_)) | Err(_) => continue,
                Ok(Err(e)) => return Err(e),
            };
            // it asks once there are tunnels both ways
            while now_secs() <= published {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            published = now_secs();
            let body = create_leaseset2_body(&keys, &private, &leases, published)?.to_vec();
            c.send(&ToRouter::CreateLeaseSet2 { session, body }).await?;
            ready.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Whether it gets ready within `secs`; an error of it is one of the row.
    fn gets_ready(&mut self, secs: u64) -> bool {
        let done = wait(secs, || {
            self.ready.load(Ordering::SeqCst)
                || self.thread.as_ref().is_none_or(|t| t.is_finished())
        });
        if self.thread.as_ref().is_some_and(|t| t.is_finished()) {
            let r = self.thread.take().map(|t| t.join());
            println!("the session ended: {r:?}");
            return false;
        }
        done
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.over.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// `transit.set`, confirmed by the router within two seconds.
fn switch(d: &Daemon, p: Value) -> bool {
    let t0 = Instant::now();
    let v = d.ok("transit.set", p);
    v["state"] == "router_confirmed"
        && v["applied"] == true
        && t0.elapsed() < Duration::from_secs(2)
}

/// Texts each way until ten are there and `over` says so: the slowest of them
/// in seconds.
fn talk(a: &Daemon, b: &Daemon, over: &AtomicBool) -> Result<(u32, u64), String> {
    let (mut n, mut slowest) = (0, 0);
    while n < 10 || !over.load(Ordering::SeqCst) {
        n += 1;
        slowest = slowest.max(both_ways(a, b, &format!("gt8 {n}"), TEXT_S)?);
        std::thread::sleep(Duration::from_secs(5));
    }
    Ok((n, slowest))
}

/// GT8. Returns when transit was switched off for good.
fn gt8(alice: &Daemon, carol: &Daemon, log: &Path, rows: &mut Rows) -> Instant {
    let her = router_hash(&alice.dir().join("router/data/router.info"));
    let dests = dests_in(log);
    let (pid, over) = (alice.router()["pid"].clone(), AtomicBool::new(false));
    std::thread::scope(|s| {
        let texts = s.spawn(|| talk(alice, carol, &over));
        // as it comes: on
        let t0 = Instant::now();
        let before = tunnels(alice);
        let mut one = Session::through(her);
        let ready1 = one.gets_ready(SESSION_S);
        let (ready1_s, with_one) = (t0.elapsed().as_secs(), tunnels(alice));
        let on = ready1 && with_one[1] >= before[1] + 2 && !marked(alice);

        // off
        let confirmed = switch(alice, json!({ "enabled": false }));
        // (what was asked before the switch is answered by now, as in `tr1`)
        std::thread::sleep(Duration::from_secs(1));
        let base = tunnels(alice);
        let g = wait(MARK_S, || marked(alice));
        let mut two = Session::through(her);
        let ready2 = two.gets_ready(REFUSED_S);
        let refused = wait(10, || tunnels(alice)[2] >= base[2] + 2);
        let after = tunnels(alice);
        let off = confirmed && g && !ready2 && refused && after[1] == base[1];

        // on again
        let t0 = Instant::now();
        let again = switch(alice, json!({ "enabled": true, "share_percent": 20 }));
        let ready3 = two.gets_ready(SESSION_S);
        let (ready3_s, end) = (t0.elapsed().as_secs(), tunnels(alice));
        let no_g = wait(MARK_S, || !marked(alice));
        let on20 = again && ready3 && no_g && end[1] >= after[1] + 2;

        over.store(true, Ordering::SeqCst);
        let texts = texts.join().expect("texts");
        let same = alice.router()["pid"] == pid
            && alice.router()["restarts"] == 0
            && alice.stat("connection_lost") == 0
            && known_at(&control(alice), &dests).is_ok_and(|k| k.iter().all(|k| *k))
            && !dests.is_empty();
        rows.row(
            "GT8",
            on && off && on20 && same && texts.is_ok(),
            &format!(
                "on: a session through her router ready={ready1} in {ready1_s} s, accepted {}->{}; \
                 off: confirmed={confirmed} G={g}, a second one ready={ready2} after {REFUSED_S} s, \
                 accepted {}->{} declined {}->{}; on, 20 %: ready={ready3} in {ready3_s} s, \
                 accepted {}->{} no_G={no_g}; her router and {} Destinations stay={same}; texts \
                 each way with Carol and the slowest: {texts:?} s",
                before[1],
                with_one[1],
                base[1],
                after[1],
                base[2],
                after[2],
                after[1],
                end[1],
                dests.len(),
            ),
        );
        // for GT9: off for good, while others still have tunnels through it
        let _ = switch(alice, json!({ "enabled": false }));
        Instant::now()
    })
}

fn gt9(alice: &Daemon, off: Instant, at_first: u64, rows: &mut Rows) {
    let left = TUNNELS_S.saturating_sub(off.elapsed().as_secs());
    let none = wait(left, || tunnels(alice)[0] == 0);
    let v = alice.info()["transit"].clone();
    rows.row(
        "GT9",
        none && at_first > 0 && v["enabled"] == false && v["applied"] == true,
        &format!(
            "transit off: {at_first} tunnels of others then, {} after {} s (looked at when the \
             rows of the damage were done)",
            tunnels(alice)[0],
            off.elapsed().as_secs()
        ),
    );
}

// ---- damage --------------------------------------------------------------

/// Something else all over a file.
fn spoil(p: &Path) {
    let mut b = std::fs::read(p).expect("read");
    for at in (100..b.len()).step_by(1_024) {
        b[at] ^= 0x55;
    }
    std::fs::write(p, &b).expect("write");
}

fn wal(p: &Path) -> PathBuf {
    let mut n = p.as_os_str().to_owned();
    n.push("-wal");
    n.into()
}

/// The states of these texts of mine at the only recipient.
fn states(d: &Daemon, to: &str, texts: &[String]) -> Vec<String> {
    let l = d.ok("messages.list", json!({ "conv": to, "limit": 200 }));
    let l = inim_ipc::list_of(&l).to_vec();
    texts
        .iter()
        .map(|t| {
            let m = (l.iter()).find(|m| m["direction"] == "out" && m["text"] == t.as_str());
            m.map_or("none".to_owned(), |m| {
                m["delivery"][0]["state"].as_str().unwrap_or("-").to_owned()
            })
        })
        .collect()
}

/// What `from` wrote here, in order.
fn from(d: &Daemon, from: &str) -> Vec<String> {
    let l = d.ok("messages.list", json!({ "conv": from, "limit": 200 }));
    inim_ipc::list_of(&l)
        .iter()
        .filter(|m| m["direction"] == "in" && m["author"] == from)
        .filter_map(|m| m["text"].as_str().map(str::to_owned))
        .collect()
}

/// Which of `texts` are here. They leave in order and are listed as they come:
/// on the way one may overtake another.
fn here(d: &Daemon, npub: &str, texts: &[String]) -> Vec<String> {
    let mut got = from(d, npub);
    got.retain(|t| texts.contains(t));
    got
}

/// Every one of `texts` once.
fn each_once(got: &[String], texts: &[String]) -> bool {
    let (mut got, mut texts) = (got.to_vec(), texts.to_vec());
    got.sort();
    texts.sort();
    got == texts
}

fn inim(d: &Daemon, args: &[&str]) -> (Option<i32>, String) {
    let r = Command::new(env("INIM_CLI"))
        .arg("--profile")
        .arg(d.dir())
        .args(args)
        .output()
        .expect("inim");
    (
        r.status.code(),
        String::from_utf8_lossy(&r.stderr).into_owned(),
    )
}

/// The message of the error a call ends with.
fn refused_with(d: &Daemon, method: &str, p: Value) -> (String, String) {
    let token = inim_ipc::read_token(&d.dir().join("ipc.token")).expect("token");
    let mut c = inim_ipc::Client::connect(&d.dir().join("inimd.sock"), Duration::from_secs(90))
        .expect("connect");
    c.hello(&token, "gate").expect("hello");
    match c.call(method, &p) {
        Err(inim_ipc::ClientError::Rpc(e)) => {
            (e.app_code().unwrap_or("-").to_owned(), e.message.clone())
        }
        r => panic!("{method}: {r:?}"),
    }
}

/// GF1: either database is damaged when he starts.
fn gf1(alice: &Daemon, bob: &mut Daemon, log: &Path, rows: &mut Rows) {
    let (na, nb) = (alice.npub(), bob.npub());
    let mut facts = Vec::new();
    let mut all = true;
    for file in ["engine.db", "inim.db"] {
        let core = file == "inim.db";
        let dests = dests_in(log);
        let knew = known_at(&control(bob), &dests).is_ok_and(|k| k.contains(&true));
        let stopped = bob.stop() == Some(0);
        let path = bob.dir().join(file);
        let good = std::fs::read(&path).expect("read");
        assert!(
            !wal(&path).exists(),
            "{file}: a stopped inimd leaves no WAL"
        );
        spoil(&path);
        let texts: Vec<String> = (1..=3).map(|i| format!("gf1 {file} {i}")).collect();
        let sent = texts.iter().all(|t| alice.send(&nb, t));

        bob.start_again();
        let t0 = Instant::now();
        // the router runs, and it is said what is the matter: of the engine's
        // database by the node; without the core's the profile stays locked
        let mut why = String::new();
        let said = wait(FAILED_S, || {
            let i = bob.info();
            let detail = if core {
                i["unlock"]["failed"]["detail"].clone()
            } else if i["node"]["state"] == "failed" {
                i["node"]["detail"].clone()
            } else {
                Value::Null
            };
            why = detail.as_str().unwrap_or("").to_owned();
            !why.is_empty()
        });
        let said_s = t0.elapsed().as_secs();
        let names = |t: &str| t.contains(if core { "inim.db" } else { "engine" });
        let event = core || bob.has_event("node.failed", "detail", &why);
        let ready = wait(READY_S, || bob.router_ready());
        let code = if core { "locked" } else { "node_failed" };
        let calls = [
            ("contacts.list", json!({})),
            ("send_message", json!({ "to": na, "text": "x" })),
            ("messages.list", json!({ "conv": na })),
            ("invite.create", json!({})),
        ]
        .into_iter()
        .all(|(m, p)| {
            let (c, t) = refused_with(bob, m, p);
            c == code && names(&t)
        });
        let (rc, err) = inim(bob, &["contacts", "list"]);
        let cli = rc.is_some_and(|c| c != 0) && names(&err);
        // no Destination of his is opened
        let quiet = (0..15).all(|_| {
            std::thread::sleep(Duration::from_secs(1));
            known_at(&control(bob), &dests).is_ok_and(|k| !k.contains(&true))
                && dests_in(log).len() == dests.len()
        });
        let at = states(alice, &nb, &texts);
        let waiting = at.iter().all(|s| ["queued", "sent"].contains(&s.as_str()));

        // the file as it was
        let stopped = stopped && bob.stop() == Some(0);
        std::fs::write(&path, &good).expect("write");
        let runs = back(bob);
        let there = wait(MESSAGE_S, || each_once(&here(bob, &na, &texts), &texts));
        let got = here(bob, &na, &texts);
        let after = both_ways(alice, bob, &format!("gf1 after {file}"), MESSAGE_S);
        let ok = knew
            && stopped
            && sent
            && said
            && names(&why)
            && event
            && ready
            && calls
            && cli
            && quiet
            && waiting
            && runs
            && there
            && after.is_ok();
        all &= ok;
        facts.push(format!(
            "{file}: said={said} in {said_s} s ({why}) event={event} router_ready={ready} \
             calls={calls} inim ends with {rc:?}; his {} Destinations known before={knew} none \
             since his start={quiet}; three texts meanwhile {at:?}; as it was: runs={runs} the \
             three once={there} {got:?} each way {after:?} s",
            dests.len()
        ));
    }
    rows.row("GF1", all, &facts.join("; "));
}

/// GF2: the engine's database is damaged under a running node.
fn gf2(alice: &Daemon, bob: &mut Daemon, log: &Path, rows: &mut Rows) {
    let (na, nb) = (alice.npub(), bob.npub());
    let over = AtomicBool::new(false);
    let path = bob.dir().join("engine.db");
    let wal = wal(&path);
    let mut facts = String::new();
    let (mut ok, mut acknowledged) = (true, Vec::new());
    let mut copy = (Vec::new(), None);
    let texts: Vec<String> = std::thread::scope(|s| {
        let writes = s.spawn(|| {
            let mut texts = Vec::new();
            while !over.load(Ordering::SeqCst) {
                let t = format!("gf2 {}", texts.len() + 1);
                assert!(alice.send(&nb, &t), "{t}");
                texts.push(t);
                std::thread::sleep(Duration::from_secs(2));
            }
            texts
        });
        std::thread::sleep(Duration::from_secs(20));
        let router = bob.router()["pid"].as_u64().expect("pid") as u32;
        let dests = dests_in(log);
        let knew = known_at(&control(bob), &dests).is_ok_and(|k| k.contains(&true));

        signal(bob.pid(), Signal::STOP);
        copy = (
            std::fs::read(&path).expect("read"),
            std::fs::read(&wal).ok(),
        );
        spoil(&path);
        if wal.exists() {
            spoil(&wal);
        }
        signal(bob.pid(), Signal::CONT);
        let t0 = Instant::now();
        let failed = wait(FAILED_S, || bob.node()["state"] == "failed");
        let failed_s = t0.elapsed().as_secs();
        let why = bob.node()["detail"].as_str().unwrap_or("").to_owned();
        let named = why.contains("engine") && bob.has_event("node.failed", "detail", &why);
        let none = |secs| {
            wait(secs, || {
                known_at(&control(bob), &dests).is_ok_and(|k| !k.contains(&true))
            })
        };
        let gone = none(5);
        kill(router);
        let another = wait(READY_S, || {
            let r = bob.router();
            bob.router_ready() && r["pid"].as_u64().is_some_and(|p| p != u64::from(router))
        });
        std::thread::sleep(Duration::from_secs(5));
        let still = none(0) && dests_in(log).len() == dests.len();
        over.store(true, Ordering::SeqCst);
        let texts = writes.join().expect("texts");
        let at = states(alice, &nb, &texts);
        acknowledged = (texts.iter().zip(&at))
            .filter(|(_, s)| ["received", "delivered", "read"].contains(&s.as_str()))
            .map(|(t, _)| t.clone())
            .collect();
        let none_failed = !at.contains(&"failed".to_owned());
        ok = knew && failed && named && gone && another && still && none_failed;
        facts = format!(
            "failed={failed} {failed_s} s after both files were spoiled ({why}) told={named}; his \
             {} Destinations gone={gone}, the next router knows none={still}; {} texts, {} \
             acknowledged by then, none failed={none_failed}",
            dests.len(),
            texts.len(),
            acknowledged.len()
        );
        texts
    });
    // with the copy in place
    let stopped = bob.stop() == Some(0);
    std::fs::write(&path, &copy.0).expect("write");
    let _ = std::fs::remove_file(&wal);
    let _ = std::fs::remove_file(path.with_file_name("engine.db-shm"));
    if let Some(b) = &copy.1 {
        std::fs::write(&wal, b).expect("write");
    }
    let runs = back(bob);
    let kept = {
        let has = from(bob, &na);
        acknowledged.iter().all(|t| has.contains(t))
    };
    let t0 = Instant::now();
    let arrived = wait(MESSAGE_S, || here(bob, &na, &texts).len() >= texts.len());
    let arrived_s = t0.elapsed().as_secs();
    let got = here(bob, &na, &texts);
    let once = each_once(&got, &texts);
    let missing: Vec<String> = (texts.iter().filter(|t| !got.contains(t)).cloned()).collect();
    let of_them = states(alice, &nb, &missing);
    let after = both_ways(alice, bob, "gf2 after", MESSAGE_S);
    rows.row(
        "GF2",
        ok && stopped
            && runs
            && kept
            && arrived
            && once
            && !acknowledged.is_empty()
            && after.is_ok(),
        &format!(
            "{facts}; with the copy: runs={runs}, the acknowledged there={kept}, all of them \
             once={once} after {arrived_s} s, missing {missing:?} {of_them:?}, each way {after:?} s"
        ),
    );
}

/// The root key of a profile that is stopped.
fn root_of(d: &Daemon) -> Key32 {
    let mut c = Core::open(ProfilePaths::new(d.dir()), CoreConfig::default()).expect("open");
    c.unlock(UnlockSecret::KeyFileFromHeader).expect("unlock");
    c.node_keys().expect("keys").root
}

/// GF3: what he has of one conversation cannot be read.
fn gf3(alice: &Daemon, bob: &mut Daemon, carol: &Daemon, rows: &mut Rows) {
    let (na, nb, nc) = (alice.npub(), bob.npub(), carol.npub());
    let old = bob.contact(&na)["conversation"]
        .as_str()
        .expect("group")
        .to_owned();
    let last = bob.ok("wait_events", json!({ "last": 0 }))["next"].clone();
    let stopped = bob.stop() == Some(0);
    let g = hex::decode(&old).expect("hex");
    inim_node::sim::spoil_group(&bob.dir().join("engine.db"), &root_of(bob), &g, false);
    let runs = back(bob);
    let state = |npub: &str| bob.contact(npub)["conversation_state"].clone();
    let seen = state(&na) == "damaged" && state(&nc) == "ok";
    let told = {
        let v = bob.ok("wait_events", json!({ "since": last, "limit": 1000 }));
        let all = v["events"].as_array().cloned().unwrap_or_default();
        let its = |e: &&Value| e["type"] == "group.damaged" && e["group"] == old.as_str();
        all.iter().filter(its).count()
    };
    let before = from(alice, &nb).len();
    let r = bob.call(
        "send_message",
        json!({ "to": na, "text": "gf3 into the damage" }),
    );
    let refused = r == Err("refused: group_damaged".into());
    let others = both_ways(bob, carol, "gf3 with Carol", MESSAGE_S);
    let nothing = from(alice, &nb).len() == before;

    // the two add each other again
    let i = alice.ok("invite.create", json!({ "ttl_s": 3600, "name": "Alice" }));
    let p = json!({ "uri": i["uri"], "name": "Bob", "again": true });
    let t0 = Instant::now();
    let used = bob.call("invite.accept", p).is_ok();
    let asked = wait(CONTACT_S, || {
        (alice.list("requests.list").iter()).any(|r| r["npub"] == nb.as_str())
    });
    let yes = alice
        .call("requests.accept", json!({ "id": i["id"], "npub": nb }))
        .is_ok();
    let new = |d: &Daemon, n: &str| {
        let c = d.contact(n);
        c["conversation"].is_string()
            && c["conversation"] != old.as_str()
            && c["conversation_state"] == "ok"
    };
    let est = wait(CONTACT_S, || new(alice, &nb) && new(bob, &na));
    let est_s = t0.elapsed().as_secs();
    let same = alice.contact(&nb)["conversation"] == bob.contact(&na)["conversation"];
    let former = alice.contact(&nb)["former"] == json!([old]);
    let closed = alice.call("send_message", json!({ "to": old, "text": "x" }));
    let closed = closed == Err("refused: conversation_closed".into());
    let after = both_ways(alice, bob, "gf3 after", MESSAGE_S);
    rows.row(
        "GF3",
        stopped
            && runs
            && seen
            && told == 1
            && refused
            && nothing
            && others.is_ok()
            && used
            && asked
            && yes
            && est
            && same
            && former
            && closed
            && after.is_ok(),
        &format!(
            "runs={runs} damaged and only that={seen} told {told} time(s), a text there: {r:?}, \
             nothing left={nothing}, with Carol {others:?} s; again: asked={asked} yes={yes} one \
             new conversation={est}/{same} in {est_s} s, the former one only read={former}/{closed}, \
             each way {after:?} s"
        ),
    );
}

#[test]
#[ignore = "needs the fork stand (crates/ci/p4-stand.sh, part gate)"]
fn stand_gate() {
    // (the routers' sockets have to fit sun_path)
    let t = tempfile::Builder::new()
        .prefix("gate")
        .tempdir_in("/tmp")
        .expect("tmp");
    let logs = out_dir().map_or(t.path().join("logs"), |o| o.join("gate"));
    std::fs::create_dir_all(&logs).expect("logs");
    let people = People {
        dir: t.path().to_owned(),
        logs,
    };
    let mut rows = Rows(vec![]);
    let mut alice = people.own_router("alice");
    // a floodfill takes one new connection from an address at a time
    std::thread::sleep(Duration::from_secs(7));
    let mut bob = people.own_router("bob");
    let mut carol = people.at_cli("carol");
    for d in [&alice, &bob, &carol] {
        assert!(d.wait_running(READY_S), "{}: {}", d.name, d.node());
    }
    let ready = wait(READY_S, || alice.router_ready() && bob.router_ready());
    assert!(
        ready,
        "{} {}",
        alice.info()["transport"],
        bob.info()["transport"]
    );
    assert!(meet(&alice, &bob), "Alice and Bob");
    assert!(meet(&alice, &carol), "Alice and Carol");
    assert!(meet(&carol, &bob), "Carol and Bob");
    for (a, b) in [(&alice, &bob), (&alice, &carol), (&carol, &bob)] {
        both_ways(a, b, "met", MESSAGE_S).expect("texts");
    }

    let off = gt8(&alice, &carol, &people.router_log("alice"), &mut rows);
    let at_first = tunnels(&alice)[0];
    let log = people.router_log("bob");
    gf1(&alice, &mut bob, &log, &mut rows);
    gf2(&alice, &mut bob, &log, &mut rows);
    gf3(&alice, &mut bob, &carol, &mut rows);
    gt9(&alice, off, at_first, &mut rows);

    for d in [&mut alice, &mut bob, &mut carol] {
        assert_eq!(d.stop(), Some(0), "{}", d.name);
    }
    assert!(rows.0.is_empty(), "failed rows: {:?}", rows.0);
}

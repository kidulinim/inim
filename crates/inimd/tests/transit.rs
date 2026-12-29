//! What the user says of transit (Phase 5 patch P5.6): rows GT1 … GT7 of
//! docs/plans/p5-test-matrix.md. Ignored: they need the router binary, run by
//! crates/ci/p4-stand.sh (part `gate`) in job p4-stand:
//!
//!   INIM_TEST_ROUTER  the fork's i2pd (CI: the test-hook build)
//!   INIM_CLI          the program `inim`
//!   INIM_STAND_OUT    report directory: p4-gate.txt (one line per row),
//!                     gate/<row>.log and gate/<row>.router.log
//!
//! No router here reaches another host: a test network without peers.

mod e2e_support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use e2e_support::{
    Daemon, alive, ask_router, dests_in, env, kill, known_at, out_dir, signal, transit_of,
};
use inim_core::PlatformKind;
use inim_core::transit::{Policy, Source, load};
use inim_ipc::{Client, ClientError};
use rustix::process::Signal;
use serde_json::{Value, json};

const READY: Duration = Duration::from_secs(60);
/// A setting that the router has read back.
const CONFIRMED: Duration = Duration::from_secs(2);
/// One that no router took.
const SAVED: Duration = Duration::from_secs(5);
/// The supervisor's look every 30 s, and what it takes.
const NEXT_LOOK: Duration = Duration::from_secs(35);

fn report(row: &str, facts: &str) {
    e2e_support::report("GATE", "p4-gate.txt", row, true, facts);
}

/// Waits until `f` gives something; polls often: some states last a second.
#[track_caller]
fn until<T>(what: &str, limit: Duration, mut f: impl FnMut() -> Option<T>) -> T {
    let t0 = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(t0.elapsed() < limit, "{what}: not in {limit:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `inimd` of one row, with a router of its own.
struct Own {
    d: Daemon,
    dir: PathBuf,
    router_log: PathBuf,
    /// (the router's sockets have to fit sun_path)
    t: tempfile::TempDir,
}

impl std::ops::Deref for Own {
    type Target = Daemon;
    fn deref(&self) -> &Daemon {
        &self.d
    }
}

impl Own {
    fn start(row: &'static str, router: &Path, more: &[&str]) -> Own {
        let t = tempfile::Builder::new()
            .prefix("gt")
            .tempdir_in("/tmp")
            .expect("tmp");
        let logs = out_dir().map_or(t.path().join("logs"), |o| o.join("gate"));
        std::fs::create_dir_all(&logs).expect("logs");
        let router_log = logs.join(format!("{row}.router.log"));
        let dir = t.path().join("p");
        let mut args: Vec<String> = [
            "--router",
            router.to_str().expect("path"),
            "--test-net",
            "77",
            "--router-loglevel",
            "info",
            "--router-log",
            router_log.to_str().expect("path"),
        ]
        .map(str::to_owned)
        .to_vec();
        args.extend(more.iter().map(|a| a.to_string()));
        let log = logs.join(format!("{row}.log"));
        let d = Daemon::start(row, &dir, &log, args, None);
        Own {
            d,
            dir,
            router_log,
            t,
        }
    }

    /// The same with a profile whose node runs.
    fn running(row: &'static str) -> Own {
        let o = Own::start(row, &PathBuf::from(env("INIM_TEST_ROUTER")), &[]);
        o.init(&o.t.path().join("k.kek"));
        assert!(o.wait_running(60), "{row}: node {}", o.node());
        o.ready();
        o
    }

    fn control(&self) -> PathBuf {
        self.dir.join("router/ctl.sock")
    }

    fn file(&self) -> PathBuf {
        self.dir.join("transit.cbor")
    }

    fn state(&self) -> String {
        self.info()["transport"]["status"]
            .as_str()
            .expect("status")
            .to_owned()
    }

    #[track_caller]
    fn reaches(&self, state: &str) {
        until(state, READY, || (self.state() == state).then_some(()));
    }

    /// The pid of the router once it is ready.
    #[track_caller]
    fn ready(&self) -> u32 {
        self.reaches("ready");
        self.router()["pid"].as_u64().expect("pid") as u32
    }

    /// The pid of the next router once that is ready.
    #[track_caller]
    fn ready_after(&self, old: u32) -> u32 {
        let new = until("another router", READY, || {
            let t = self.info()["transport"].clone();
            let pid = t["router"]["pid"].as_u64()? as u32;
            (t["status"] == "ready" && pid != old).then_some(pid)
        });
        assert!(!alive(old), "router {old} is still there");
        new
    }

    /// Sets it, and how long that took.
    fn set(&self, p: Value) -> (Result<Value, String>, Duration) {
        let t0 = Instant::now();
        (self.call("transit.set", p), t0.elapsed())
    }

    /// Sets it, to be told `state` within the time that this has.
    #[track_caller]
    fn sets(&self, p: Value, state: &str) -> Duration {
        let (v, took) = self.set(p.clone());
        let v = v.unwrap_or_else(|e| panic!("{p}: {e}"));
        assert_eq!(v["state"], state, "{p}: {v:#}");
        assert_eq!(v["applied"], state == "router_confirmed", "{p}: {v:#}");
        let limit = if state == "saved" { SAVED } else { CONFIRMED };
        assert!(took < limit, "{p}: {took:?}");
        took
    }

    /// The router by its own word, `transit.get`, `info` and the file all say
    /// this; `max` of `None`: whatever the router has.
    #[track_caller]
    fn all_say(&self, enabled: bool, share: u64, max: Option<u64>) {
        let (on, s, n) = transit_of(&self.control()).expect("router");
        assert_eq!((on, s), (enabled, share), "the router");
        assert!(max.is_none_or(|m| m == n), "the router: {n} tunnels");
        let g = self.ok("transit.get", json!({}));
        let router = json!({"enabled": enabled, "share_percent": share, "max_tunnels": n,
            "transit_tunnels": 0});
        assert_eq!(g["router"], router);
        let i = self.info()["transit"].clone();
        for v in [&g, &i] {
            let want = json!({"enabled": enabled, "share_percent": share, "max_tunnels": max,
                "source": "user", "applied": true});
            for (k, w) in want.as_object().expect("object") {
                assert_eq!(&v[k], w, "{k} of {v:#}");
            }
        }
        let p = Policy {
            enabled,
            share: share as u8,
            max_tunnels: max.map(|n| n as u32),
        };
        let file = load(&self.file(), PlatformKind::Headless);
        assert_eq!(file, (p, Source::User), "the file");
    }

    /// The configuration the last router started with.
    fn conf(&self) -> Vec<String> {
        let t = std::fs::read_to_string(self.dir.join("router/i2pd.conf")).expect("conf");
        t.lines().map(str::to_owned).collect()
    }

    /// How many times a router had to be told.
    fn told(&self) -> usize {
        self.log_text().matches("router told of transit").count()
    }
}

/// GT1: a setting reaches the running router, which goes on.
#[test]
#[ignore = "needs the fork router (job p4-stand, part gate)"]
fn gt1_set_and_confirmed() {
    let o = Own::running("GT1");
    let pid = o.ready();
    // the Destinations of the node: its sessions with the router
    let known = |n: usize| {
        let d = dests_in(&o.router_log);
        d.len() >= n
            && known_at(&o.control(), &d)
                .expect("router")
                .iter()
                .all(|k| *k)
    };
    until("sessions", READY, || known(1).then_some(()));
    let n = dests_in(&o.router_log).len();
    let v = o.ok("transit.get", json!({}));
    assert_eq!(v["source"], "default", "{v:#}");
    assert_eq!(
        (&v["enabled"], &v["applied"]),
        (&json!(true), &json!(true)),
        "{v:#}"
    );
    let off = o.sets(json!({"enabled": false}), "router_confirmed");
    o.all_say(false, 50, None);
    let p = json!({"enabled": true, "share_percent": 20, "max_tunnels": 300});
    let on = o.sets(p, "router_confirmed");
    o.all_say(true, 20, Some(300));
    // one of the three: the others stay; and none again
    o.sets(json!({"max_tunnels": 2}), "router_confirmed");
    o.all_say(true, 20, Some(2));
    o.sets(json!({"share_percent": 0}), "router_confirmed");
    o.all_say(true, 0, Some(2));
    assert_eq!(o.ready(), pid);
    assert_eq!(o.router()["restarts"], 0);
    assert!(known(n), "a session ended");
    assert_eq!(o.stat("connection_lost"), 0);
    report(
        "GT1",
        &format!(
            "off in {} ms, on with 20 % and 300 tunnels in {} ms, read back by the router; router \
             {pid} the same, restarts 0, its {n} sessions stay",
            off.as_millis(),
            on.as_millis()
        ),
    );
}

/// GT2: what was set holds from the first moment of every router after it.
#[test]
#[ignore = "needs the fork router (job p4-stand, part gate)"]
fn gt2_kept() {
    let mut o = Own::running("GT2");
    let mut pid = o.ready();
    o.sets(json!({"enabled": false}), "router_confirmed");
    let told = o.told();
    let check = |o: &Own, how: &str| {
        assert!(o.conf().contains(&"notransit = true".to_owned()), "{how}");
        o.all_say(false, 50, None);
        assert_eq!(o.told(), told, "{how}: the router had to be told");
    };
    let kill_inimd = |o: &Own| {
        let pid = o.d.pid();
        kill(pid);
        // (it holds the profile until it is gone)
        until("inimd ends", SAVED, || (!alive(pid)).then_some(()));
    };
    // the router
    kill(pid);
    pid = o.ready_after(pid);
    check(&o, "router killed");
    // inimd: its router stays behind, and the next inimd stops it
    kill_inimd(&o);
    o.d.start_again();
    pid = o.ready_after(pid);
    check(&o, "inimd killed");
    // both at once
    kill_inimd(&o);
    kill(pid);
    o.d.start_again();
    pid = o.ready_after(pid);
    check(&o, "both killed");
    // in order
    assert_eq!(o.d.stop(), Some(0));
    o.d.start_again();
    pid = o.ready_after(pid);
    check(&o, "stopped and started");
    drop(o);

    // a profile that waits for its passphrase: the router runs all the same
    let mut o = Own::start("GT2p", &PathBuf::from(env("INIM_TEST_ROUTER")), &[]);
    // said before there is a profile: no router has started yet
    o.sets(json!({"enabled": false}), "saved");
    assert_eq!(o.info()["transport"]["status"], "waiting_for_initialize");
    let p = json!({"mode": "passphrase", "passphrase": "correct horse battery"});
    o.ok("initialize", p);
    let first = o.ready();
    assert!(o.conf().contains(&"notransit = true".to_owned()));
    o.all_say(false, 50, None);
    assert_eq!(o.d.stop(), Some(0));
    o.d.start_again();
    let locked = o.ready_after(first);
    assert_eq!(o.info()["state"], "locked");
    assert!(o.conf().contains(&"notransit = true".to_owned()));
    o.all_say(false, 50, None);
    assert_eq!(o.told(), 0, "a router had to be told");
    // and it can be set while it waits
    o.sets(
        json!({"enabled": true, "share_percent": 7}),
        "router_confirmed",
    );
    o.all_say(true, 7, None);
    assert_eq!(o.info()["state"], "locked");
    report(
        "GT2",
        &format!(
            "off: router killed, inimd killed, both, stopped and started (last router {pid}): each \
             new one off by its configuration, none had to be told; before initialize and locked \
             (router {locked}) too"
        ),
    );
}

/// GT3: set while no router can take it, and by many at once.
#[test]
#[ignore = "needs the fork router (job p4-stand, part gate)"]
fn gt3_while_no_router_is_there() {
    // a router that takes three seconds more to start
    let t = tempfile::Builder::new()
        .prefix("gtw")
        .tempdir_in("/tmp")
        .expect("tmp");
    let slow = t.path().join("slow");
    let text = format!(
        "#!/bin/sh\n/bin/sleep 3\nexec '{}' \"$@\"\n",
        env("INIM_TEST_ROUTER")
    );
    std::fs::write(&slow, text).expect("script");
    std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let o = Own::start("GT3s", &slow, &[]);
    o.init(&o.t.path().join("k.kek"));
    o.reaches("starting");
    let starting = o.sets(json!({"enabled": true, "share_percent": 11}), "saved");
    let pid = o.ready();
    o.all_say(true, 11, None);
    // a restart that is waited for
    kill(pid);
    o.reaches("restarting");
    let waiting = o.sets(json!({"share_percent": 12, "max_tunnels": 12}), "saved");
    o.ready_after(pid);
    o.all_say(true, 12, Some(12));
    drop(o);

    // one that hangs: the first setting waits for it, the next does not; when
    // it goes on it has the last one, and so has the next router
    let o = Own::running("GT3");
    let stopped = o.ready();
    signal(stopped, Signal::STOP);
    let hung = o.sets(json!({"share_percent": 13}), "saved");
    let next = o.sets(json!({"share_percent": 14}), "saved");
    assert!(next < Duration::from_secs(1), "waited again: {next:?}");
    signal(stopped, Signal::CONT);
    until("told after a hang", NEXT_LOOK, || {
        (o.ok("transit.get", json!({}))["applied"] == true).then_some(())
    });
    o.all_say(true, 14, None);
    assert_eq!(o.ready(), stopped);
    // it answers again: a setting waits for it again
    o.sets(json!({"share_percent": 16}), "router_confirmed");
    signal(stopped, Signal::STOP);
    o.sets(json!({"enabled": false, "share_percent": 15}), "saved");
    kill(stopped);
    let mut now = o.ready_after(stopped);
    assert!(o.conf().contains(&"notransit = true".to_owned()));
    o.all_say(false, 15, None);

    // four at once, and the router killed three times meanwhile
    let kills = AtomicU32::new(0);
    let made = AtomicU32::new(0);
    let last: Vec<(bool, u64, u64)> = std::thread::scope(|s| {
        let clients: Vec<_> = (0..4u64)
            .map(|i| {
                let (o, kills, made) = (&o, &kills, &made);
                s.spawn(move || {
                    let mut last = (true, 0, 0);
                    for k in 0u64.. {
                        if k >= 25 && kills.load(Ordering::SeqCst) == 3 {
                            break;
                        }
                        let v = (k % 3 != 0, k % 101, 1_000 + 4 * k + i);
                        let p = json!({"enabled": v.0, "share_percent": v.1, "max_tunnels": v.2});
                        let (r, took) = o.set(p);
                        r.expect("set");
                        // the four wait for each other, once for a router
                        assert!(took < SAVED, "{took:?}");
                        made.fetch_add(1, Ordering::SeqCst);
                        last = v;
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    last
                })
            })
            .collect();
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(700));
            kill(now);
            now = o.ready_after(now);
            kills.fetch_add(1, Ordering::SeqCst);
        }
        clients
            .into_iter()
            .map(|c| c.join().expect("client"))
            .collect()
    });
    // the configuration is of the router's start: one more start
    kill(now);
    o.ready_after(now);
    let v = o.ok("transit.get", json!({}));
    let has = (
        v["enabled"].as_bool().expect("enabled"),
        v["share_percent"].as_u64().expect("share"),
        v["max_tunnels"].as_u64().expect("max"),
    );
    assert!(last.contains(&has), "{has:?} of {last:?}");
    o.all_say(has.0, has.1, Some(has.2));
    let conf = o.conf();
    for l in [
        format!("notransit = {}", !has.0),
        format!("share = {}", has.1),
        format!("limits.transittunnels = {}", has.2),
    ] {
        assert!(conf.contains(&l), "{l}");
    }
    let made = made.load(Ordering::SeqCst);
    assert!(made >= 100);
    report(
        "GT3",
        &format!(
            "saved while it starts ({} ms), while a restart is waited for ({} ms), while it hangs \
             ({} ms, the next {} ms), and the next ready router has it; {made} settings of four \
             clients and three kills: file, configuration, router and info agree on one of the \
             last four",
            starting.as_millis(),
            waiting.as_millis(),
            hung.as_millis(),
            next.as_millis()
        ),
    );
}

/// GT4: another program changes it.
#[test]
#[ignore = "needs the fork router (job p4-stand, part gate)"]
fn gt4_set_back() {
    let o = Own::running("GT4");
    let pid = o.ready();
    let p = json!({"enabled": false, "share_percent": 20, "max_tunnels": 300});
    o.sets(p, "router_confirmed");
    ask_router(&o.control(), async |c| c.transit_set(true, 90, 9_000).await).expect("set");
    assert_eq!(transit_of(&o.control()), Ok((true, 90, 9_000)));
    let t0 = Instant::now();
    until("set back", NEXT_LOOK, || {
        (transit_of(&o.control()) == Ok((false, 20, 300))).then_some(())
    });
    let s = t0.elapsed().as_secs();
    until("info", CONFIRMED, || {
        (o.info()["transit"]["applied"] == true).then_some(())
    });
    o.all_say(false, 20, Some(300));
    assert_eq!(o.ready(), pid);
    report("GT4", &format!("set back after {s} s, the router the same"));
}

/// What is the matter with the file, and how it comes to that.
type Spoiled<'a> = (&'a str, &'a dyn Fn(&Path));

/// GT5: a setting that cannot be read, or not be kept.
#[test]
#[ignore = "needs the fork router (job p4-stand, part gate)"]
fn gt5_unreadable() {
    let mut o = Own::running("GT5");
    let mut pid = o.ready();
    let p = json!({"enabled": true, "share_percent": 20, "max_tunnels": 300});
    o.sets(p.clone(), "router_confirmed");
    let good = std::fs::read(o.file()).expect("file");
    let mut changed = good.clone();
    changed[good.len() / 2] ^= 1;
    let root = rustix::process::geteuid().is_root();
    // (every length and every byte: inim-core's own test)
    let cases: [Spoiled; 5] = [
        ("cut off", &|f| {
            std::fs::write(f, &good[..good.len() / 2]).expect("write")
        }),
        ("a byte changed", &|f| {
            std::fs::write(f, &changed).expect("write")
        }),
        ("empty", &|f| std::fs::write(f, b"").expect("write")),
        ("a directory", &|f| {
            std::fs::remove_file(f).expect("remove");
            std::fs::create_dir(f).expect("dir");
        }),
        ("not to be read", &|f| {
            let none = std::fs::Permissions::from_mode(0o000);
            std::fs::set_permissions(f, none).expect("mode");
        }),
    ];
    let mut seen = Vec::new();
    for (what, spoil) in cases {
        if what == "not to be read" && root {
            continue; // root reads it all the same
        }
        assert_eq!(o.d.stop(), Some(0));
        spoil(&o.file());
        o.d.start_again();
        pid = o.ready_after(pid);
        let v = o.ok("transit.get", json!({}));
        assert_eq!(v["source"], "unreadable", "{what}: {v:#}");
        assert_eq!(
            (&v["enabled"], &v["applied"]),
            (&json!(false), &json!(true)),
            "{what}"
        );
        assert_eq!(o.info()["transit"]["source"], "unreadable", "{what}");
        assert!(!transit_of(&o.control()).expect("router").0, "{what}");
        assert!(o.conf().contains(&"notransit = true".to_owned()), "{what}");
        assert!(o.wait_running(60), "{what}: node {}", o.node());
        o.sets(p.clone(), "router_confirmed");
        o.all_say(true, 20, Some(300));
        seen.push(what);
    }
    // it cannot be kept: nothing changes, and it is said
    std::fs::remove_file(o.file()).expect("remove");
    std::fs::create_dir_all(o.file().join("x")).expect("dir");
    let (r, _) = o.set(json!({"enabled": false, "share_percent": 1}));
    assert_eq!(r, Err("io".into()));
    assert_eq!(transit_of(&o.control()), Ok((true, 20, 300)));
    let v = o.ok("transit.get", json!({}));
    assert_eq!(
        (&v["enabled"], &v["share_percent"]),
        (&json!(true), &json!(20)),
        "{v:#}"
    );
    assert_eq!(
        (&v["source"], &v["applied"]),
        (&json!("user"), &json!(true)),
        "{v:#}"
    );
    assert_eq!(o.ready(), pid);
    let left = std::fs::read_dir(&o.dir).expect("dir").flatten();
    let left: Vec<_> = left.map(|e| e.file_name()).collect();
    assert!(
        !left.iter().any(|n| n.to_string_lossy().contains(".tmp")),
        "{left:?}"
    );
    report(
        "GT5",
        &format!(
            "{}: off, unreadable, a new setting mends it; not to be written: io, nothing changed",
            seen.join(", ")
        ),
    );
}

/// GT6: what is refused, and who may set it with whose yes.
#[test]
#[ignore = "needs the fork router (job p4-stand, part gate)"]
fn gt6_refused() {
    let o = Own::running("GT6");
    let pid = o.ready();
    let p = json!({"enabled": true, "share_percent": 20, "max_tunnels": 300});
    o.sets(p, "router_confirmed");
    for p in [
        json!({"share_percent": 101}),
        json!({"share_percent": 256}),
        json!({"share_percent": -1}),
        json!({"share_percent": "20"}),
        json!({"max_tunnels": 0}),
        json!({"max_tunnels": 1}),
        json!({"max_tunnels": 100_001}),
        json!({"max_tunnels": 4_294_967_298u64}),
        json!({"enabled": 1}),
        json!({"enabled": false, "share_percent": 101}),
        json!({"enabled": false, "tunnels": 5}),
        json!({"enabled": null}),
        json!({}),
    ] {
        let (r, _) = o.set(p.clone());
        assert_eq!(r, Err("invalid_params".into()), "{p}");
    }
    // an agent that has every right but this one
    const RIGHT: &str = "transit.configure";
    let rights: Vec<Value> = inim_ipc::agents::CAPABILITIES
        .iter()
        .filter(|c| c.as_str() != RIGHT)
        .map(|c| match c.as_str() {
            c @ ("read" | "send") => json!({"capability": c, "conv": "all"}),
            // the key itself only ever with a yes
            c => json!({"capability": c, "ask": c == "identity.export"}),
        })
        .collect();
    let agent = |name: &str, rights: Value| {
        let p = json!({"name": name, "capabilities": rights});
        let a = o.ok("agents.create", p);
        let mut c = Client::connect(&o.dir.join("inimd.sock"), READY).expect("connect");
        c.hello(a["token"].as_str().expect("token"), "gt6")
            .expect("hello");
        c
    };
    let mut c = agent("all", json!(rights));
    for (m, p) in [
        ("transit.get", json!({})),
        ("transit.set", json!({"enabled": false})),
    ] {
        match c.call(m, &p) {
            Err(ClientError::Rpc(r)) => {
                assert_eq!(r.app_code(), Some("permission_denied"), "{m}");
                let needs = r.data.map(|d| json!(d)["needs"].clone());
                assert_eq!(needs, Some(json!(RIGHT)), "{m}");
            }
            other => panic!("{m}: {other:?}"),
        }
    }
    o.all_say(true, 20, Some(300));

    // with it: what was set, and nothing of the router. A change waits for the
    // owner; what changes nothing is answered, and the router not told
    let mut c = agent("asks", json!([{"capability": RIGHT}]));
    let call = |c: &mut Client, m: &str, p: Value| {
        let t0 = Instant::now();
        let v = c.call(m, &p).unwrap_or_else(|e| panic!("{m} {p}: {e}"));
        assert!(t0.elapsed() < CONFIRMED, "{m} {p}: {:?}", t0.elapsed());
        v
    };
    let said = |share: u64| json!({"enabled": true, "share_percent": share, "max_tunnels": 300, "applied": true});
    let mut same = said(20);
    assert_eq!(call(&mut c, "transit.get", json!({})), same);
    let told = o.told();
    same["state"] = json!("router_confirmed");
    assert_eq!(call(&mut c, "transit.set", json!({"enabled": true})), same);
    let v = call(&mut c, "transit.set", json!({"share_percent": 21}));
    assert_eq!(v["state"], "needs_approval", "{v:#}");
    std::thread::sleep(CONFIRMED);
    o.all_say(true, 20, Some(300));
    assert_eq!(o.told(), told);
    let yes = json!({"id": v["approval"], "approve": true});
    assert_eq!(o.ok("approvals.resolve", yes)["state"], "done");
    until("the router has it", CONFIRMED, || {
        (call(&mut c, "transit.get", json!({})) == said(21)).then_some(())
    });
    o.all_say(true, 21, Some(300));
    // without a question: at once, four times
    let mut c = agent("alone", json!([{"capability": RIGHT, "ask": false}]));
    for share in 22..=25 {
        let v = call(&mut c, "transit.set", json!({"share_percent": share}));
        let mut is = said(share);
        is["state"] = json!("router_confirmed");
        assert_eq!(v, is);
    }
    let v = call(&mut c, "transit.set", json!({"share_percent": 26}));
    assert_eq!(v["state"], "needs_approval", "{v:#}");
    o.all_say(true, 25, Some(300));
    assert_eq!(o.told(), told + 5);
    assert_eq!(o.ready(), pid);
    drop(c);
    drop(o);

    // a hidden router: not to be asked to relay; the rest is kept for later
    let bin = PathBuf::from(env("INIM_TEST_ROUTER"));
    let o = Own::start("GT6h", &bin, &["--router-hidden"]);
    o.init(&o.t.path().join("k.kek"));
    o.ready();
    let (r, _) = o.set(json!({"enabled": true}));
    assert_eq!(r, Err("refused: router_hidden".into()));
    assert!(!o.file().exists());
    o.sets(json!({"share_percent": 30}), "router_confirmed");
    let v = o.info()["transit"].clone();
    assert_eq!(
        (&v["enabled"], &v["source"]),
        (&json!(false), &json!("router-hidden")),
        "{v:#}"
    );
    assert_eq!(
        transit_of(&o.control()).map(|t| (t.0, t.1)),
        Ok((false, 30))
    );
    report(
        "GT6",
        "13 wrong calls: invalid_params; an agent with every other right: permission_denied, \
         transit.configure; with it: no number of the router's, a change after the owner's yes, \
         without a question four times; a hidden router asked to relay: router_hidden",
    );
}

/// GT7: `inim transit`.
#[test]
#[ignore = "needs the fork router (job p4-stand, part gate)"]
fn gt7_cli() {
    let o = Own::running("GT7");
    let inim = |args: &[&str]| {
        let r = Command::new(env("INIM_CLI"))
            .arg("--profile")
            .arg(&o.dir)
            .args(args)
            .output()
            .expect("inim");
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (r.status.code(), text(&r.stdout), text(&r.stderr))
    };
    let (rc, out, err) = inim(&["transit", "show"]);
    assert_eq!(rc, Some(0), "{err}");
    assert!(
        out.contains("on, up to 50 %") && out.contains("has it so"),
        "{out}"
    );
    let (rc, off, err) = inim(&["transit", "set", "--enabled=false"]);
    assert_eq!(rc, Some(0), "{err}");
    assert!(
        off.starts_with("transit    off\n") && off.contains("the mark G"),
        "{off}"
    );
    o.all_say(false, 50, None);
    let args = [
        "transit",
        "set",
        "--enabled",
        "--share",
        "20",
        "--max-tunnels",
        "300",
    ];
    let (rc, out, err) = inim(&args);
    assert_eq!(rc, Some(0), "{err}");
    assert!(
        out.contains("up to 20 %") && !out.contains("mark G"),
        "{out}"
    );
    o.all_say(true, 20, Some(300));
    for bad in [
        &["transit", "set"][..],
        &["transit", "set", "--share", "101"],
        &["transit", "set", "--max-tunnels", "1"],
    ] {
        assert_eq!(inim(bad).0, Some(2), "{bad:?}");
    }
    let (_, info, _) = inim(&["info"]);
    assert!(
        info.contains("transit    on, up to 20 % of the bandwidth and 300 tunnels\n"),
        "{info}"
    );
    report(
        "GT7",
        "show, set, what is given away at the switch, info; wrong calls end with 2",
    );
}

//! inimd with a hidden router (F-14, docs/plans/f14-hidden-router.md section 8,
//! rows HD1 … HD3; docs/plans/network-changed.md, HD4; docs/plans/silent-path.md,
//! HD5). Ignored: needs the network of
//! `i2pd-fork/scripts/hr1-stand.py net` (crates/ci/p4-stand.sh, part `hidden`).
//!
//! Alice's router is an ordinary one, Bob's is hidden (`--router-hidden`). They
//! meet by an invitation and write; Bob's inimd stops and starts again, with
//! another router identity; they write again. Then his connections end, and his
//! network is gone for a while. Then he goes to the office, home and to the
//! office again, and nothing of his is stopped for it. Then one
//! of his neighbours after another takes what is for him and passes nothing on.
//! Carol's hidden router knows floodfills only.
//!
//!   INIM_TEST_ROUTER   the fork's router
//!   INIM_HIDDEN_NET    the network's directory (reseed.zip, floodfills.zip,
//!                      ff*.log, r*.log)
//!   INIM_STAND_OUT     report directory

mod e2e_support;

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use e2e_support::{Daemon, env, out_dir, router_hash, wait};
use serde_json::json;

const FLOODFILLS: [&str; 3] = ["ff0", "ff1", "ff2"];
const RELAYS: [&str; 8] = ["r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7"];
/// Limits (seconds).
const READY_S: u64 = 180;
const MEET_S: u64 = 600;
const TEXT_S: u64 = 300;
/// HD2: how long his network is gone; a text after his connections ended, and
/// after his network came back.
const CUT_S: u64 = 300;
const DROP_TEXT_S: u64 = 20;
const BACK_TEXT_S: u64 = 180;
/// HD4: a text each way after he came into another network, or one to him when he
/// writes nothing himself. After a silence his tunnels wait up to a minute,
/// and so may the next question of who found him gone.
const MOVED_TEXT_S: u64 = 60;
const MOVED_QUIET_S: u64 = 180;
/// HD4: longer than the two minutes in which a Destination counts as in use.
const SILENCE_S: u64 = 140;
/// HD4: routers that may learn one identity of his (six at a time).
const NEIGHBOURS: usize = 7;
/// HD5: how many of his neighbours fall silent, one after another.
const SILENT: usize = 6;
/// HD3: until `info` says why nothing gets through.
const PROBLEM_S: u64 = 120;
/// Texts each way, before and after the restart.
const ROUNDS: usize = 10;
/// A text that takes several datagrams.
const LONG: usize = 20_000;

/// The facts of one row; what does not hold fails it.
struct Row {
    name: &'static str,
    ok: bool,
    facts: Vec<String>,
}

impl Row {
    fn new(name: &'static str) -> Row {
        Row {
            name,
            ok: true,
            facts: vec![],
        }
    }

    fn must(&mut self, what: &str, holds: bool, more: String) {
        self.ok &= holds;
        self.facts.push(format!("{what}={holds}{more}"));
    }

    fn report(self) -> bool {
        e2e_support::report(
            "F14",
            "p4-hidden.txt",
            self.name,
            self.ok,
            &self.facts.join("; "),
        );
        self.ok
    }
}

fn args(net: &Path, router: &Path, name: &str, seed: &str, more: &[&str]) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "--router".into(),
        router.display().to_string(),
        "--reseed-file".into(),
        net.join(seed).display().to_string(),
        "--router-log".into(),
        net.join(format!("{name}.router.log")).display().to_string(),
        "--router-loglevel".into(),
        "debug".into(),
        "--test-net".into(),
        "79".into(),
        "--session-option".into(),
        "inbound.length=2".into(),
        "--session-option".into(),
        "outbound.length=2".into(),
    ];
    a.extend(more.iter().map(|s| (*s).to_owned()));
    a
}

/// The identities a router's log says it learned.
fn learned(log: &Path) -> BTreeSet<String> {
    let t = String::from_utf8_lossy(&std::fs::read(log).unwrap_or_default()).into_owned();
    t.split("RouterInfo added: ")
        .skip(1)
        .filter_map(|r| r.get(..44).map(str::to_owned))
        .collect()
}

/// A SOCKS5 proxy that a router's NTCP2 goes through, to take its network away:
/// while `cut`, nothing passes and nothing is said about it; what was open then
/// is gone when the network is back.
struct Way {
    port: u16,
    state: Arc<WayState>,
}

#[derive(Default)]
struct WayState {
    cut: AtomicBool,
    /// Counts the times all connections ended.
    drops: AtomicU32,
    /// The ports he has connections to.
    open: Mutex<Vec<u16>>,
    /// The router with this port is not heard any more; 0: all are.
    silent: AtomicU16,
}

impl Way {
    fn new() -> Way {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("proxy");
        let port = l.local_addr().expect("addr").port();
        let state = Arc::new(WayState::default());
        let st = Arc::clone(&state);
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let st = Arc::clone(&st);
                std::thread::spawn(move || Self::serve(s, &st));
            }
        });
        Way { port, state }
    }

    /// Every connection ends at once, new ones pass: what a phone does that
    /// goes from one network to another.
    fn drop_all(&self) {
        self.state.drops.fetch_add(1, Ordering::Relaxed);
    }

    /// All connections end; on the next one to his `k`th neighbour its greeting
    /// comes back and nothing after it, as from an i2pd up to 3.0.1 that goes on
    /// sending to the connection that has ended. None: all are heard again.
    fn drop_all_silent(&self, k: Option<usize>) {
        let port = k.map_or(0, |k| {
            let mut open = self.state.open.lock().expect("open").clone();
            open.sort_unstable();
            open.dedup();
            open.get(k % open.len().max(1)).copied().unwrap_or(0)
        });
        self.state.silent.store(port, Ordering::Relaxed);
        self.drop_all();
    }

    /// Nothing passes for so long; `during` runs in the middle of it.
    fn cut_for(&self, secs: u64, during: impl FnOnce()) {
        self.state.cut.store(true, Ordering::Relaxed);
        std::thread::sleep(Duration::from_secs(secs / 2));
        during();
        std::thread::sleep(Duration::from_secs(secs - secs / 2));
        self.drop_all();
        self.state.cut.store(false, Ordering::Relaxed);
    }

    fn wait_uncut(st: &WayState) {
        while st.cut.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn serve(mut s: TcpStream, st: &Arc<WayState>) -> Option<()> {
        let n = st.drops.load(Ordering::Relaxed);
        let mut b = [0u8; 2];
        s.read_exact(&mut b).ok()?;
        s.read_exact(&mut vec![0; b[1] as usize]).ok()?;
        s.write_all(&[5, 0]).ok()?;
        let mut r = [0u8; 10]; // version, connect, 0, IPv4, address, port
        s.read_exact(&mut r).ok()?;
        Self::wait_uncut(st);
        if r[..4] != [5, 1, 0, 1] || st.drops.load(Ordering::Relaxed) != n {
            return None;
        }
        let to = SocketAddr::from(([r[4], r[5], r[6], r[7]], u16::from_be_bytes([r[8], r[9]])));
        let t = TcpStream::connect(to).ok()?;
        s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).ok()?;
        let (s2, t2) = (s.try_clone().ok()?, t.try_clone().ok()?);
        let st2 = Arc::clone(st);
        std::thread::spawn(move || Self::pass(s2, t2, &st2, n, false));
        let silent = st.silent.load(Ordering::Relaxed) == to.port();
        st.open.lock().expect("open").push(to.port());
        Self::pass(t, s, st, n, silent);
        let mut open = st.open.lock().expect("open");
        if let Some(i) = open.iter().position(|p| *p == to.port()) {
            open.swap_remove(i);
        }
        Some(())
    }

    /// `silent`: only the first piece, NTCP2's answer; the others are lost.
    fn pass(mut from: TcpStream, mut to: TcpStream, st: &WayState, n: u32, silent: bool) {
        let mut greeted = false;
        let _ = from.set_read_timeout(Some(Duration::from_millis(50)));
        let mut b = vec![0; 1 << 16];
        while st.drops.load(Ordering::Relaxed) == n {
            if st.cut.load(Ordering::Relaxed) {
                Self::wait_uncut(st);
                continue;
            }
            match from.read(&mut b) {
                Ok(0) => break,
                Ok(_) if silent && greeted => {}
                Ok(k) => {
                    greeted = true;
                    if to.write_all(&b[..k]).is_err() {
                        break;
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        let _ = (from.shutdown(Shutdown::Both), to.shutdown(Shutdown::Both));
    }
}

/// The router with more options than inimd gives it: `inimd --router` starts
/// this script, which becomes the router.
fn router_script(path: &Path, more: &str) {
    let r = env("INIM_TEST_ROUTER");
    std::fs::write(path, format!("#!/bin/sh\nexec '{r}' \"$@\" {more}\n")).expect("script");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("mode");
}

/// `n` texts each way and one long one from Bob; what did not come exactly
/// once within the limit.
fn talk(a: &Daemon, b: &Daemon, tag: &str) -> Result<u64, String> {
    let (na, nb) = (a.npub(), b.npub());
    let t0 = Instant::now();
    let mut to_b = Vec::new();
    let mut to_a = vec![format!("{tag} long {}", "x".repeat(LONG))];
    for i in 0..ROUNDS {
        to_b.push(format!("{tag} {i} from alice"));
        to_a.push(format!("{tag} {i} from bob"));
    }
    if !to_b.iter().all(|t| a.send(&nb, t)) || !to_a.iter().all(|t| b.send(&na, t)) {
        return Err("a text not queued".into());
    }
    let counts = || {
        let x: Vec<usize> = to_b.iter().map(|t| b.count_text(&na, &na, t)).collect();
        let y: Vec<usize> = to_a.iter().map(|t| a.count_text(&nb, &nb, t)).collect();
        (x, y)
    };
    wait(TEXT_S, || {
        let (x, y) = counts();
        x.iter().chain(&y).all(|n| *n >= 1)
    });
    let s = t0.elapsed().as_secs();
    // one that comes twice does so soon after
    std::thread::sleep(Duration::from_secs(5));
    let (x, y) = counts();
    if x.iter().chain(&y).all(|n| *n == 1) {
        Ok(s)
    } else {
        Err(format!("in {s} s: bob got {x:?}, alice got {y:?}"))
    }
}

/// One text each way; seconds until each was there, exactly once.
fn pair(a: &Daemon, b: &Daemon, tag: &str, secs: u64, t0: Instant) -> [Option<f32>; 2] {
    let (na, nb) = (a.npub(), b.npub());
    let mut at = [None, None];
    wait(secs.saturating_sub(t0.elapsed().as_secs()), || {
        let n = [
            b.count_text(&na, &na, &format!("{tag}: alice")),
            a.count_text(&nb, &nb, &format!("{tag}: bob")),
        ];
        for (t, n) in at.iter_mut().zip(n) {
            if t.is_none() && n == 1 {
                *t = Some((t0.elapsed().as_secs_f32() * 10.0).round() / 10.0);
            }
        }
        at.iter().all(Option::is_some)
    });
    at
}

/// What Phase 7's app will tell the router: another network, its name.
fn moved(d: &Daemon, network: &str) -> bool {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    rt.block_on(async {
        let path = d.router()["control_socket"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let s = tokio::net::UnixStream::connect(path)
            .await
            .expect("control");
        let mut c = inim_i2cp::control::Control::connect(s)
            .await
            .expect("hello");
        c.network_changed(Some(network)).await.expect("answer")
    })
}

fn write_pair(a: &Daemon, b: &Daemon, tag: &str) -> bool {
    a.send(&b.npub(), &format!("{tag}: alice")) && b.send(&a.npub(), &format!("{tag}: bob"))
}

#[test]
#[ignore = "needs the network of i2pd-fork/scripts/hr1-stand.py (crates/ci/p4-stand.sh)"]
fn stand_hidden() {
    let net = PathBuf::from(env("INIM_HIDDEN_NET"));
    let t = tempfile::Builder::new()
        .prefix("hd")
        .tempdir()
        .expect("tmp");
    let logs = out_dir().map_or_else(|| t.path().join("logs"), |o| o.join("hidden"));
    std::fs::create_dir_all(&logs).expect("logs");
    let script = |name: &str| t.path().join(format!("router-{name}"));
    let start = |name: &'static str, seed: &str, more: &[&str]| {
        // SSU2 of a hidden router is bound to the machine's own address (fork
        // patch 0035), and here everybody is on the loopback interface
        let hidden = more.contains(&"--router-hidden");
        router_script(
            &script(name),
            if hidden { "--address4=127.0.0.1" } else { "" },
        );
        let d = Daemon::start(
            name,
            &t.path().join(name),
            &logs.join(format!("{name}.log")),
            args(&net, &script(name), name, seed, more),
            None,
        );
        d.init(&t.path().join(format!("{name}.key")));
        d
    };

    // HD3 goes on beside HD1: Carol's router can connect to nobody
    let t_carol = Instant::now();
    let mut carol = start("carol", "floodfills.zip", &["--router-hidden"]);

    let mut hd1 = Row::new("HD1");
    let t0 = Instant::now();
    let mut alice = start("alice", "reseed.zip", &[]);
    let mut bob = start("bob", "reseed.zip", &["--router-hidden"]);
    let up = wait(READY_S, || {
        [&alice, &bob]
            .iter()
            .all(|d| d.router_ready() && d.counter("leaseset_verified") > 0)
    });
    hd1.must("up", up, format!(" in {} s", t0.elapsed().as_secs()));
    let says = |d: &Daemon| {
        let i = d.info();
        (
            i["transport"]["router"]["hidden"].clone(),
            i["transit"]["enabled"].clone(),
            i["transit"]["applied"].clone(),
        )
    };
    let shown = (says(&alice), says(&bob));
    hd1.must(
        "info",
        shown
            == (
                (json!(false), json!(true), json!(true)),
                (json!(true), json!(false), json!(true)),
            ),
        format!(" {shown:?}"),
    );

    let mut hd3 = Row::new("HD3");
    let why = |d: &Daemon| d.router()["problem"].clone();
    wait(
        PROBLEM_S.saturating_sub(t_carol.elapsed().as_secs()),
        || !why(&carol).is_null(),
    );
    let (code, routers) = (why(&carol), carol.router()["routers"].clone());
    hd3.must(
        "problem",
        code == "no_neighbours",
        format!(" {code} {} s after the start", t_carol.elapsed().as_secs()),
    );
    hd3.must(
        "routers",
        routers == json!({ "known": 3, "reachable": 0, "connected": 0 }),
        format!(" {routers}"),
    );
    let detail = carol.info()["transport"]["detail"].clone();
    hd3.must(
        "said",
        detail
            .as_str()
            .is_some_and(|d| d.contains("of the 3 routers it knows none")),
        String::new(),
    );
    let fine = [&alice, &bob].map(why);
    hd3.must(
        "others_have_none",
        fine.iter().all(serde_json::Value::is_null),
        format!(" {fine:?}"),
    );
    hd3.must("stopped", carol.stop() == Some(0), String::new());

    let (na, nb) = (alice.npub(), bob.npub());
    let t1 = Instant::now();
    let inv = alice.ok(
        "invite.create",
        json!({ "ttl_s": 3600, "auto_accept": true, "name": "Alice" }),
    );
    bob.ok("invite.accept", json!({ "uri": inv["uri"], "name": "Bob" }));
    let met = wait(MEET_S, || {
        alice.conversations(&nb).len() == 1 && bob.conversations(&na).len() == 1
    });
    hd1.must("met", met, format!(" in {} s", t1.elapsed().as_secs()));
    let first = talk(&alice, &bob, "before");
    hd1.must("texts", first.is_ok(), format!(" {first:?}"));
    // the key the invitation gave is replaced by one of their own first: a
    // restart before that is the node's matter (rotation.rs), not the router's
    let own = |d: &Daemon, n: &str| d.contact(n)["bootstrap"] == false;
    let rotated = wait(TEXT_S, || {
        own(&alice, &nb) && own(&bob, &na) && alice.counter("rotation_done") >= 1
    });
    hd1.must(
        "rotated",
        rotated,
        format!(" {} s after they met", t1.elapsed().as_secs()),
    );

    // the floodfills as they are now: Alice's router published itself
    let alice_ri = router_hash(&alice.dir().join("router/data/router.info"));
    let alice_id = inim_i2cp::base::b64_encode(&alice_ri);
    let one_router = bob.router()["restarts"].clone();
    let stopped = bob.stop();
    let data = bob.dir().join("router/data");
    let on_disk: Vec<&str> = ["router.keys", "ntcp2.keys", "ssu2.keys", "router.info"]
        .into_iter()
        .filter(|f| data.join(f).exists())
        .collect();
    hd1.must(
        "stopped",
        stopped == Some(0) && one_router == 0 && on_disk.is_empty() && data.join("netDb").is_dir(),
        format!(" {stopped:?} router_restarts={one_router} left on the disk {on_disk:?}"),
    );
    // from now on his router goes through a proxy that can take his network
    // away: NTCP2 alone
    let way = Way::new();
    router_script(
        &script("bob"),
        &format!(
            "--ssu2.enabled=false --ntcp2.proxy=socks://127.0.0.1:{}",
            way.port
        ),
    );
    let t2 = Instant::now();
    bob.start_again();
    let up = wait(READY_S, || bob.router_ready()) && bob.wait_running(READY_S);
    hd1.must("up_again", up, format!(" in {} s", t2.elapsed().as_secs()));
    let again = talk(&alice, &bob, "after");
    hd1.must("texts", again.is_ok(), format!(" {again:?}"));

    let mut hd2 = Row::new("HD2");
    let mut drops = Vec::new();
    for k in 0..3 {
        std::thread::sleep(Duration::from_secs(20));
        way.drop_all();
        let t0 = Instant::now();
        let tag = format!("drop {k}");
        let sent = write_pair(&alice, &bob, &tag);
        let at = pair(&alice, &bob, &tag, DROP_TEXT_S, t0);
        drops.push((sent, at));
    }
    hd2.must(
        "connections_ended",
        drops
            .iter()
            .all(|(s, at)| *s && at.iter().all(Option::is_some)),
        format!(
            " a text to bob, to alice after {:?} s",
            drops.iter().map(|d| d.1).collect::<Vec<_>>()
        ),
    );
    let mut sent = false;
    way.cut_for(CUT_S, || sent = write_pair(&alice, &bob, "gone"));
    let back = pair(&alice, &bob, "gone", BACK_TEXT_S, Instant::now());
    hd2.must(
        "network_gone",
        sent && back.iter().all(Option::is_some),
        format!(" for {CUT_S} s; the texts written then {back:?} s after its return"),
    );
    let third = talk(&alice, &bob, "back");
    hd2.must("texts", third.is_ok(), format!(" {third:?}"));
    let same_router = bob.router()["restarts"].clone();
    hd2.must(
        "one_router",
        same_router == 0,
        format!(" restarts {same_router}"),
    );

    // who learned what: the network's own, Alice's, and two nobody knew before
    let seed: BTreeSet<String> = FLOODFILLS
        .iter()
        .chain(&RELAYS)
        .map(|n| inim_i2cp::base::b64_encode(&router_hash(&net.join(n).join("data/router.info"))))
        .collect();
    let new = |n: &str| -> BTreeSet<String> {
        learned(&net.join(format!("{n}.log")))
            .difference(&seed)
            .cloned()
            .collect()
    };
    let ff: Vec<BTreeSet<String>> = FLOODFILLS.iter().map(|n| new(n)).collect();
    let only_alice = BTreeSet::from([alice_id.clone()]);
    hd1.must(
        "floodfills_know_alice_only",
        ff.iter().all(|s| s.is_subset(&only_alice)) && ff.iter().any(|s| !s.is_empty()),
        format!(" {:?}", ff.iter().map(BTreeSet::len).collect::<Vec<_>>()),
    );
    let mut others: BTreeSet<String> = RELAYS.iter().flat_map(|n| new(n)).collect();
    others.remove(&alice_id);
    hd1.must(
        "bobs_identities",
        others.len() == 2,
        format!(" {}", others.len()),
    );
    // not a condition: his neighbours look for him while somebody writes to him
    // and he is gone (design, section 6)
    let asked: usize = FLOODFILLS
        .iter()
        .map(|n| {
            let log = std::fs::read(net.join(format!("{n}.log"))).unwrap_or_default();
            let log = String::from_utf8_lossy(&log).into_owned();
            others
                .iter()
                .map(|id| log.matches(&format!("DatabaseLookup for {id}")).count())
                .sum::<usize>()
        })
        .sum();
    hd2.facts.push(format!(
        "floodfills were asked for his identity {asked} times, none had it"
    ));

    // HD4: whoever learned an identity nobody had before is a neighbour of it
    let mut hd4 = Row::new("HD4");
    let mut known: BTreeSet<String> = seed.clone();
    known.extend(others.iter().cloned());
    known.insert(alice_id.clone());
    let mut epochs: Vec<BTreeSet<String>> = Vec::new();
    // where to; does he write himself; how long nobody has written before
    let ways = [
        ("office", true, 30),
        // by then the LeaseSet of hers that he has has ended, most often
        ("home", false, 60),
        ("office_again", true, 30),
        ("home_after_a_silence", false, SILENCE_S),
    ];
    for (k, (place, writes, before)) in ways.into_iter().enumerate() {
        std::thread::sleep(Duration::from_secs(before));
        way.drop_all();
        let is_new = moved(&bob, if k % 2 == 0 { "office" } else { "home" });
        let t0 = Instant::now();
        let tag = format!("moved {k}");
        let limit = if before == SILENCE_S {
            MOVED_QUIET_S
        } else {
            MOVED_TEXT_S
        };
        // if he says nothing: does what is sent to him find him?
        let sent = if writes {
            write_pair(&alice, &bob, &tag)
        } else {
            alice.send(&nb, &format!("{tag}: alice"))
        };
        let at = if !writes {
            let there = wait(limit, || {
                bob.count_text(&na, &na, &format!("{tag}: alice")) == 1
            });
            vec![there.then(|| t0.elapsed().as_secs_f32().round())]
        } else {
            pair(&alice, &bob, &tag, limit, t0).to_vec()
        };
        hd4.must(
            place,
            is_new && sent && at.iter().all(Option::is_some),
            format!(
                " new identity={is_new}, {} {at:?} s",
                if !writes {
                    "a text to him, who wrote nothing, after"
                } else {
                    "a text to him and from him after"
                }
            ),
        );
        std::thread::sleep(Duration::from_secs(20));
        let mut who: std::collections::BTreeMap<String, BTreeSet<String>> = Default::default();
        for n in RELAYS {
            for id in learned(&net.join(format!("{n}.log"))) {
                if !known.contains(&id) {
                    who.entry(id).or_default().insert(n.to_owned());
                }
            }
        }
        known.extend(who.keys().cloned());
        epochs.push(who.values().flatten().cloned().collect());
        hd4.must(
            "one_identity",
            who.len() == 1 && who.values().all(|v| v.len() <= NEIGHBOURS),
            format!(
                " {:?} relays know it",
                who.values().map(BTreeSet::len).collect::<Vec<_>>()
            ),
        );
    }
    for (name, a, b) in [
        ("same_at_the_office", &epochs[0], &epochs[2]),
        ("same_at_home", &epochs[1], &epochs[3]),
    ] {
        let same = a.intersection(b).count();
        hd4.must(
            name,
            same + 1 >= a.len().min(b.len()),
            format!(" {same} of {} and {}", a.len(), b.len()),
        );
    }
    let fourth = talk(&alice, &bob, "moved");
    hd4.must("texts", fourth.is_ok(), format!(" {fourth:?}"));
    let ff_know = FLOODFILLS
        .iter()
        .flat_map(|n| learned(&net.join(format!("{n}.log"))))
        .filter(|id| !seed.contains(id) && *id != alice_id)
        .count();
    let same_router = bob.router()["restarts"].clone();
    hd4.must(
        "floodfills_know_none",
        ff_know == 0 && same_router == 0,
        format!(" {ff_know}, router restarts {same_router}"),
    );

    let mut hd5 = Row::new("HD5");
    let mut silent = Vec::new();
    for k in 0..SILENT {
        std::thread::sleep(Duration::from_secs(20));
        way.drop_all_silent(Some(k));
        let t0 = Instant::now();
        let tag = format!("silent {k}");
        let sent = write_pair(&alice, &bob, &tag);
        silent.push((sent, pair(&alice, &bob, &tag, DROP_TEXT_S, t0)));
    }
    hd5.must(
        "a_silent_neighbour",
        silent
            .iter()
            .all(|(s, at)| *s && at.iter().all(Option::is_some)),
        format!(
            " a text to bob, to alice after {:?} s",
            silent.iter().map(|d| d.1).collect::<Vec<_>>()
        ),
    );
    way.drop_all_silent(None);
    let fifth = talk(&alice, &bob, "heard");
    hd5.must("texts", fifth.is_ok(), format!(" {fifth:?}"));

    let ended = (alice.stop(), bob.stop());
    hd2.must("ended", ended == (Some(0), Some(0)), format!(" {ended:?}"));
    let ok = [
        hd1.report(),
        hd2.report(),
        hd3.report(),
        hd4.report(),
        hd5.report(),
    ];
    assert_eq!(ok, [true; 5], "HD1 … HD5");
}

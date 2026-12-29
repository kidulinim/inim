//! INIM on the real I2P network, measured (Phase 4 WP6 patch 6b; plan §7;
//! docs/plans/p4-end-to-end.md). Ignored: run by crates/ci/real-net.sh, never
//! by build-core: what a public network does is no criterion of a patch.
//!
//! Three inimd on one host: Alice and Bob each run their own router, Carol is
//! attached to Bob's. The routers take no transit tunnels: a CI runner does
//! not carry other people's traffic. Every step writes one line `RN<n> <name>
//! ok|no key=value …` to real-net.txt: times, counts and sizes. **No address
//! and no router's name is written anywhere**: the routers' logs stay with
//! inimd (`--router-log` goes to a directory the script reduces to message
//! texts and deletes).
//!
//!   INIM_TEST_ROUTER        the fork's router, the regular image
//!   INIM_TEST_ROUTER_CERTS  the reseed certificates
//!   INIM_REAL_OUT           report directory
//!   INIM_REAL_LOGS          where the routers write their logs
//!   INIM_REAL_UP_S          how long the start may take (default 1500)
//!   INIM_REAL_ROUNDS        texts each way (default 10)
//!   INIM_REAL_KEEP_S        from the records put ahead to their last reading
//!                           (default 3600)
//!   INIM_REAL_MIDNIGHT=1    also the hour around 00:00 UTC
//!   INIM_REAL_HIDDEN=1      both routers hidden (F-14,
//!                           docs/plans/f14-hidden-router.md): without the
//!                           steps that only look at records (RN3, RN4, RN5,
//!                           RN11's), at least an hour long
//!   INIM_REAL_BEFORE        records.txt of an earlier run: what is left of it
//!   INIM_REAL_ASK_S         how often the program of an agent asks another
//!                           (RN15; default 300)
//!   INIM_STAND_WDIR         a stand instead of the real network (rehearsal):
//!                           its floodfills, test network 77; with
//!                           INIM_REAL_HIDDEN the network of hr1-stand.py, 79

#[path = "../../inim-mcp/tests/client/mod.rs"]
mod client;
mod e2e_support;
mod programs;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use e2e_support::{Daemon, env, router_hash, wait};
use inim_els::OsRandom;
use inim_els::record::{SlotDay, seal};
use inim_i2cp::control::Control;
use programs::{Home, Model, Service, Unit, blocks};
use serde_json::{Value, json};

/// Steps wait this long at most: the network is allowed to be slow, and a
/// number is worth more than a verdict.
const MEET_S: u64 = 1_800;
const TEXT_S: u64 = 600;
const FOUND_S: u64 = 3_600;
const DAY_S: u64 = 86_400;
/// The sizes compared: an Encrypted LeaseSet2 of 82 entries (what INIM
/// publishes) and one of 16 (plan §7, D5).
const SIZES: [(usize, &str); 2] = [(3_991, "82"), (1_351, "16")];

fn var(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

fn num(k: &str, default: u64) -> u64 {
    var(k).and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn now_s() -> u64 {
    now_ms() / 1000
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_millis() as u64
}

struct Out {
    dir: PathBuf,
    t0: Instant,
}

impl Out {
    fn append(&self, file: &str, line: &str) {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join(file))
            .expect("report");
        writeln!(f, "{line}").expect("write");
    }

    fn line(&self, step: &str, ok: bool, facts: &str) {
        let l = format!(
            "{step} {} at={} {facts}",
            if ok { "ok" } else { "no" },
            self.t0.elapsed().as_secs()
        );
        println!("{l}");
        self.append("real-net.txt", &l);
    }

    /// The counters of everybody after a step, one line each.
    fn counters(&self, step: &str, people: &[&Daemon]) {
        for d in people {
            let n = d.node();
            self.append(
                "counters.txt",
                &format!(
                    "{step} {} step_errors={} node={} transport={}",
                    d.name, n["step_errors"], n["counters"], n["transport"]
                ),
            );
        }
    }
}

/// min, median, 90 %, max of times in ms, shown in seconds.
fn spread(ms: &[u64]) -> String {
    if ms.is_empty() {
        return "none".into();
    }
    let mut v = ms.to_vec();
    v.sort_unstable();
    let at = |p: usize| v[(v.len() - 1) * p / 100] as f64 / 1000.0;
    format!(
        "n={} min={:.1} median={:.1} p90={:.1} max={:.1}",
        v.len(),
        at(0),
        at(50),
        at(90),
        at(100)
    )
}

fn hidden() -> bool {
    var("INIM_REAL_HIDDEN").is_some()
}

/// What a router's log (level debug) tells of its place in the network: how
/// many routers it knew `mins` minutes after its start, and how many
/// different ones it was connected to in its first hour. Counts only.
fn place(log: &Path, mins: &[u64]) -> (Vec<i64>, usize, [usize; 4]) {
    let bytes = std::fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    let after = |l: &str, w: &str| -> Option<String> {
        let r = &l[l.find(w)? + w.len()..];
        Some(r.split_whitespace().next()?.to_owned())
    };
    let mut start = None;
    let mut known = 0i64;
    let mut at = vec![0i64; mins.len()];
    let mut peers = std::collections::BTreeSet::new();
    // of a hidden router: first routers taken and given up, tunnels they declined, built
    let mut first = [0usize; 4];
    for l in text.lines() {
        // "hh:mm:ss@thread/level - message"
        let mut t = l.get(..8).unwrap_or("").split(':').map(str::parse::<u64>);
        let (Some(Ok(h)), Some(Ok(m)), Some(Ok(s))) = (t.next(), t.next(), t.next()) else {
            continue;
        };
        let now = h * 3_600 + m * 60 + s;
        let gone = (now + DAY_S - *start.get_or_insert(now)) % DAY_S;
        if l.contains("NetDb: RouterInfo added: ") {
            known += 1;
        } else if let Some(n) = after(l, "NetDb: Deleting ").and_then(|n| n.parse::<i64>().ok()) {
            known -= n;
        } else if l.contains("Tunnels: First router ") {
            let what = if l.contains(" declined a tunnel") {
                2
            } else if l.contains(", another one instead") {
                1
            } else {
                0
            };
            first[what] += 1;
        } else if l.contains(" tunnel ") && l.contains(" has been created") {
            first[3] += 1;
        }
        for (i, m) in mins.iter().enumerate() {
            if gone <= m * 60 {
                at[i] = known;
            }
        }
        let met = l.contains("NTCP2: Connected to ")
            || (l.contains("SSU2: Session with ") && l.contains(") established"));
        if met
            && gone <= 3_600
            && let (Some(a), Some(b)) = (l.rfind('('), l.rfind(')'))
            && a < b
        {
            peers.insert(l[a + 1..b].to_owned());
        }
    }
    (at, peers.len(), first)
}

/// What the RouterInfos a router held say of themselves: is a hidden router
/// one of many? (docs/plans/f14-hidden-router.md section 3.) Looked at all the
/// time: a router that cannot be reached is soon forgotten again.
#[derive(Default, Clone, Copy)]
struct Kinds {
    all: usize,
    /// `U`: cannot be reached.
    unreachable: usize,
    /// … and `G`: relays nothing.
    no_relay: usize,
    /// … and names no introducer: as a hidden router does.
    like_hidden: usize,
}

struct KindsWatch {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<Kinds>,
}

impl KindsWatch {
    fn new(net_db: PathBuf) -> KindsWatch {
        let stop = Arc::new(AtomicBool::new(false));
        let s = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            let mut seen = std::collections::BTreeMap::new();
            while !s.load(Ordering::Relaxed) {
                let dirs = std::fs::read_dir(&net_db).into_iter().flatten().flatten();
                for f in dirs
                    .filter_map(|d| std::fs::read_dir(d.path()).ok())
                    .flatten()
                    .flatten()
                {
                    if !seen.contains_key(&f.file_name())
                        && let Some(k) = std::fs::read(f.path()).ok().as_deref().and_then(kind)
                    {
                        seen.insert(f.file_name(), k);
                    }
                }
                std::thread::sleep(Duration::from_secs(10));
            }
            let n = |f: fn(&(bool, bool, bool)) -> bool| seen.values().filter(|k| f(k)).count();
            Kinds {
                all: seen.len(),
                unreachable: n(|k| k.0),
                no_relay: n(|k| k.0 && k.1),
                like_hidden: n(|k| k.0 && k.1 && !k.2),
            }
        });
        KindsWatch { stop, thread }
    }

    fn end(self) -> Kinds {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.join().unwrap_or_default()
    }
}

/// `U`, `G`, an introducer in one RouterInfo.
fn kind(b: &[u8]) -> Option<(bool, bool, bool)> {
    fn text<'a>(b: &'a [u8], p: &mut usize) -> Option<&'a [u8]> {
        let n = usize::from(*b.get(*p)?);
        let r = b.get(*p + 1..*p + 1 + n)?;
        *p += 1 + n;
        Some(r)
    }
    // the pairs of one mapping: key, '=', value, ';'
    fn mapping<'a>(b: &'a [u8], p: &mut usize) -> Option<Vec<(&'a [u8], &'a [u8])>> {
        let end = *p + 2 + usize::from(u16::from_be_bytes([*b.get(*p)?, *b.get(*p + 1)?]));
        *p += 2;
        let mut v = Vec::new();
        while *p < end {
            let k = text(b, p)?;
            *p += 1;
            let x = text(b, p)?;
            *p += 1;
            v.push((k, x));
        }
        Some(v)
    }
    let cert = usize::from(u16::from_be_bytes([*b.get(385)?, *b.get(386)?]));
    let mut p = 387 + cert + 8;
    let addresses = *b.get(p)?;
    p += 1;
    let mut introducer = false;
    for _ in 0..addresses {
        p += 9;
        text(b, &mut p)?;
        introducer |= mapping(b, &mut p)?.iter().any(|(k, _)| *k == b"ih0");
    }
    p += 1 + 32 * usize::from(*b.get(p)?);
    let options = mapping(b, &mut p)?;
    let caps = options.iter().find(|(k, _)| *k == b"caps")?.1;
    Some((caps.contains(&b'U'), caps.contains(&b'G'), introducer))
}

#[test]
fn kinds_of_routers() {
    let text = |b: &mut Vec<u8>, t: &[u8]| {
        b.push(u8::try_from(t.len()).expect("short"));
        b.extend(t);
    };
    let mapping = |b: &mut Vec<u8>, m: &[(&str, &str)]| {
        let mut x = Vec::new();
        for (k, v) in m {
            text(&mut x, k.as_bytes());
            x.push(b'=');
            text(&mut x, v.as_bytes());
            x.push(b';');
        }
        b.extend(u16::try_from(x.len()).expect("short").to_be_bytes());
        b.extend(x);
    };
    let ri = |address: &[(&str, &str)], caps: &str| {
        let mut b = vec![0u8; 385];
        b.extend([0, 4, 0, 7, 0, 4]); // the key certificate
        b.extend([0; 8]); // the time
        b.push(2);
        for style in ["NTCP2", "SSU2"] {
            b.extend([0; 9]);
            text(&mut b, style.as_bytes());
            mapping(&mut b, address);
        }
        b.push(0);
        mapping(&mut b, &[("caps", caps), ("netId", "2")]);
        b
    };
    let own = [("caps", "4"), ("s", "key"), ("v", "2")];
    let introduced = [("caps", "4"), ("ih0", "hash"), ("itag0", "7")];
    assert_eq!(kind(&ri(&own, "LUG")), Some((true, true, false)));
    assert_eq!(kind(&ri(&introduced, "LU")), Some((true, false, true)));
    assert_eq!(kind(&ri(&own, "XfR")), Some((false, false, false)));
    let whole = ri(&own, "LUG");
    assert_eq!(kind(&whole[..whole.len() - 20]), None);
}

/// Marks where the routers' logs are now; [`Marks::cut`] copies what each
/// wrote since to a log of the step's own, so that the script counts the
/// step's messages apart.
struct Marks(Vec<(PathBuf, u64)>);

impl Marks {
    fn new(logs: &Path, names: &[&str]) -> Marks {
        Marks(
            names
                .iter()
                .map(|n| {
                    let f = logs.join(format!("{n}.router.log"));
                    let len = std::fs::metadata(&f).map_or(0, |m| m.len());
                    (f, len)
                })
                .collect(),
        )
    }

    fn cut(self, step: &str) {
        use std::io::{Read, Seek, SeekFrom};
        for (f, from) in self.0 {
            let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let to = f.with_file_name(name.replace(".router.log", &format!("-{step}.router.log")));
            let part = std::fs::File::open(&f).and_then(|mut r| {
                r.seek(SeekFrom::Start(from))?;
                let mut b = Vec::new();
                r.read_to_end(&mut b)?;
                std::fs::write(&to, b)
            });
            if part.is_err() {
                println!("{step}: no part of {name}");
            }
        }
    }
}

/// The first event `ty` whose `key` is `val`: when it was (ms).
fn event_at(d: &Daemon, ty: &str, key: &str, val: &str) -> Option<u64> {
    d.events()
        .iter()
        .find(|e| e["type"] == ty && e[key] == val)
        .and_then(|e| e["at"].as_u64())
}

/// When both are contacts with a conversation (ms since `from`).
fn meet(a: &Daemon, b: &Daemon, from: u64) -> (Option<u64>, Option<u64>) {
    let (na, nb) = (a.npub(), b.npub());
    let est = wait(MEET_S, || {
        event_at(a, "enrollment.established", "npub", &nb).is_some()
            && event_at(b, "enrollment.established", "npub", &na).is_some()
    });
    let e = est.then(|| {
        let x = event_at(a, "enrollment.established", "npub", &nb).unwrap_or(0);
        let y = event_at(b, "enrollment.established", "npub", &na).unwrap_or(0);
        x.max(y).saturating_sub(from)
    });
    let conv = est
        && wait(TEXT_S, || {
            a.conversations(&nb).len() == 1 && b.conversations(&na).len() == 1
        });
    (e, conv.then(|| now_ms().saturating_sub(from)))
}

/// What became of the texts of [`talk`]: when each was sent (ms) and how long
/// it took (ms; `None`: not there after [`TEXT_S`]); how many came twice.
struct Texts {
    all: Vec<(u64, Option<u64>)>,
    twice: usize,
}

impl Texts {
    /// Those sent from `from` to `to` (ms): how many were lost, and the times.
    fn between(&self, from: u64, to: u64) -> (usize, String) {
        let some: Vec<Option<u64>> = self
            .all
            .iter()
            .filter(|(at, _)| (from..to).contains(at))
            .map(|(_, t)| *t)
            .collect();
        let ms: Vec<u64> = some.iter().flatten().copied().collect();
        (some.len() - ms.len(), spread(&ms))
    }

    fn line(&self, out: &Out, step: &str, what: &str) {
        let (lost, s) = self.between(0, u64::MAX);
        out.line(
            step,
            lost == 0 && self.twice == 0 && !self.all.is_empty(),
            &format!("texts {what} lost={lost} twice={} s=[{s}]", self.twice),
        );
    }
}

/// A text each way every `gap_s`, `rounds` times.
fn talk(a: &Daemon, b: &Daemon, tag: &str, rounds: u64, gap_s: u64) -> Texts {
    let (na, nb) = (a.npub(), b.npub());
    let mut sent: Vec<(bool, String, u64)> = Vec::new();
    for i in 0..rounds {
        for (from_a, d, to) in [(true, a, &nb), (false, b, &na)] {
            let at = now_ms();
            if let Ok(v) = d.call(
                "send_message",
                json!({ "to": to, "text": format!("{tag} {i} {from_a}") }),
            ) {
                let id = v["app_event_id"].as_str().unwrap_or("").to_owned();
                sent.push((from_a, id, at));
            }
        }
        std::thread::sleep(Duration::from_secs(gap_s));
    }
    let arrived = |d: &Daemon| -> Vec<(String, u64)> {
        d.events()
            .iter()
            .filter(|e| e["type"] == "message")
            .filter_map(|e| Some((e["app_event_id"].as_str()?.to_owned(), e["at"].as_u64()?)))
            .collect()
    };
    let times = || {
        let (at_a, at_b) = (arrived(a), arrived(b));
        sent.iter()
            .map(|(from_a, id, at)| {
                let there = if *from_a { &at_b } else { &at_a };
                let mut got = there.iter().filter(|(i, _)| i == id).map(|(_, t)| t);
                let first = got.next().map(|t| t.saturating_sub(*at));
                ((*at, first), got.count())
            })
            .collect::<Vec<_>>()
    };
    wait(TEXT_S, || times().iter().all(|((_, t), _)| t.is_some()));
    let got = times();
    Texts {
        all: got.iter().map(|(t, _)| *t).collect(),
        twice: got.iter().filter(|(_, n)| *n > 0).count(),
    }
}

// ---- records in the network database ----------------------------------------

/// A record of the test's own: a slot nobody else can know.
#[derive(Clone)]
struct Rec {
    seed: [u8; 32],
    day: u32,
    kind: &'static str,
    what: String,
}

impl Rec {
    fn key(&self) -> [u8; 32] {
        SlotDay::new(&self.seed, self.day)
            .expect("slot")
            .store_hash()
    }
}

fn control<T>(
    router: &Path,
    f: impl AsyncFnOnce(&mut Control<tokio::net::UnixStream>) -> Result<T, String>,
) -> Result<T, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let s = tokio::net::UnixStream::connect(router)
            .await
            .map_err(|e| e.to_string())?;
        let mut c = Control::connect(s).await.map_err(|e| e.to_string())?;
        f(&mut c).await
    })
}

/// Puts a record of `len` bytes, dated `ahead` days from today; `None` when
/// no floodfill was reached.
fn put(router: &Path, len: usize, ahead: u64, kind: &'static str, what: &str) -> Option<Rec> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).ok()?;
    let day = now_s() / DAY_S + ahead;
    // as the node dates its own: late in the day ahead with the longest term
    // for i2pd floodfills, now and short for Java's
    let (published, expires) = match (ahead, kind) {
        (0, "java") => (now_s(), 14 * 60),
        (0, _) => (now_s(), u16::MAX),
        _ => (day * DAY_S + 23 * 3_600, u16::MAX),
    };
    // what the layers around the payload take, once
    let empty = seal(&seed, published as u32, expires, &[], &mut OsRandom).ok()?;
    let payload = vec![0u8; len.checked_sub(empty.0.len())?];
    let (record, key) = seal(&seed, published as u32, expires, &payload, &mut OsRandom).ok()?;
    assert_eq!(record.len(), len);
    let r = Rec {
        seed,
        day: day as u32,
        kind,
        what: what.to_owned(),
    };
    assert_eq!(key, r.key());
    let sent = control(router, async |c| {
        c.netdb_put(&record, kind, 4)
            .await
            .map_err(|e| e.to_string())
    });
    matches!(sent, Ok((n, _)) if n > 0).then_some(r)
}

/// What a reading of records found, summed over them.
#[derive(Default)]
struct Read {
    /// Records at least one floodfill still had.
    found: usize,
    /// Floodfills asked, and those that said they hold none. The rest had it
    /// or did not answer; how many do not answer shows in a reading of keys
    /// nobody ever used.
    asked: u64,
    none: u64,
    ms: Vec<u64>,
    ends: std::collections::BTreeMap<String, usize>,
}

impl Read {
    fn show(&self, of: usize) -> String {
        format!(
            "found={}/{of} floodfills_asked={} said_none={} rest={} ends={:?} s=[{}]",
            self.found,
            self.asked,
            self.none,
            self.asked.saturating_sub(self.none),
            self.ends,
            spread(&self.ms)
        )
    }
}

/// Reads each record once through `router`, one at a time.
fn read(router: &Path, recs: &[Rec]) -> Read {
    let mut out = Read::default();
    for r in recs {
        let key = r.key();
        let t = Instant::now();
        let mut parts = Vec::new();
        let end = control(router, async |c| {
            c.netdb_get(&[key], r.day, r.kind, 4, |p| parts.push(p))
                .await
                .map_err(|e| e.to_string())
        });
        let end = match &end {
            Ok(e) => format!("{e:?}"),
            Err(_) => "Error".to_owned(),
        };
        *out.ends.entry(end).or_default() += 1;
        out.ms.push(t.elapsed().as_millis() as u64);
        let slot = SlotDay::new(&r.seed, r.day).expect("slot");
        for p in &parts {
            out.asked += p.asked;
            out.none += p.none;
            if p.copies.iter().any(|c| slot.open(c).is_ok()) {
                out.found += 1;
            }
        }
    }
    out
}

/// Reads the records of each `what` apart and writes a line for each.
fn read_all(out: &Out, step: &str, router: &Path, recs: &[Rec], when: &str) {
    let mut whats: Vec<String> = recs.iter().map(|r| r.what.clone()).collect();
    whats.dedup();
    for w in whats {
        let some: Vec<Rec> = recs.iter().filter(|r| r.what == w).cloned().collect();
        let r = read(router, &some);
        out.line(
            step,
            r.found > 0,
            &format!("{w} {when} {}", r.show(some.len())),
        );
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn records_of(file: &Path) -> Vec<Rec> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let [seed, day, kind, what] = f[..] else {
                return None;
            };
            let mut s = [0u8; 32];
            for (i, b) in s.iter_mut().enumerate() {
                *b = u8::from_str_radix(seed.get(2 * i..2 * i + 2)?, 16).ok()?;
            }
            Some(Rec {
                seed: s,
                day: day.parse().ok()?,
                kind: if kind == "java" { "java" } else { "i2pd" },
                what: what.to_owned(),
            })
        })
        .collect()
}

// ---- the run ------------------------------------------------------------------

/// The arguments of an inimd with its own router.
fn own_router(logs: &Path, name: &str) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "--router".into(),
        env("INIM_TEST_ROUTER"),
        "--router-log".into(),
        logs.join(format!("{name}.router.log"))
            .display()
            .to_string(),
        "--router-loglevel".into(),
        "debug".into(),
    ];
    if hidden() {
        a.push("--router-hidden".into());
    }
    match stand() {
        Some(w) => {
            a.extend(
                ["--reseed-file", &w.join("reseed.zip").display().to_string()].map(str::to_owned),
            );
            a.extend(stand_options(&w));
        }
        None => a.extend(["--router-certs".to_owned(), env("INIM_TEST_ROUTER_CERTS")]),
    }
    a
}

fn stand() -> Option<PathBuf> {
    var("INIM_STAND_WDIR").map(PathBuf::from)
}

fn stand_options(wdir: &Path) -> Vec<String> {
    if hidden() {
        // the network of i2pd-fork/scripts/hr1-stand.py: a hidden router
        // does without the floodfills as first hops
        return [
            "--test-net",
            "79",
            "--session-option",
            "inbound.length=2",
            "--session-option",
            "outbound.length=2",
        ]
        .map(str::to_owned)
        .to_vec();
    }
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
    .map(str::to_owned)
    .to_vec()
}

fn sock(d: &Daemon, which: &str) -> PathBuf {
    PathBuf::from(d.router()[which].as_str().expect("socket"))
}

/// The arguments of an inimd at the router of another.
fn at_router_of(d: &Daemon) -> Vec<String> {
    let mut a = vec![
        "--router-i2cp".to_owned(),
        sock(d, "i2cp_socket").display().to_string(),
        "--router-control".to_owned(),
        sock(d, "control_socket").display().to_string(),
    ];
    a.extend(stand().map(|w| stand_options(&w)).unwrap_or_default());
    a
}

/// RN15: agents, as long as the run lasts (Phase 6 patch P6.6). The program of
/// docs/agent-guide.md answers whatever is said to it; `inim-mcp`, with a script
/// where a model would be, asks it something every five minutes. They have
/// profiles of their own at the routers there are, and are in nobody's way.
struct Agents {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

impl Agents {
    /// `args`: of their two inimd.
    fn new(out: Arc<Out>, base: &Path, args: [Vec<String>; 2]) -> Agents {
        let stop = Arc::new(AtomicBool::new(false));
        let homes = ["agnes", "bert"].map(|n| Home::new(base, n, None));
        let s = stop.clone();
        let thread = std::thread::spawn(move || run_agents(&out, homes, args, &s));
        Agents { stop, thread }
    }

    /// Whether they came to their end.
    fn end(self) -> bool {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.join().is_ok()
    }
}

fn run_agents(out: &Out, homes: [Home; 2], args: [Vec<String>; 2], stop: &AtomicBool) {
    let [agnes, bert] = &homes;
    let [hers, his] = args;
    let start = |h: &Home, args: Vec<String>, rights: &str| {
        let log = out.dir.join(format!("{}.log", h.name));
        let d = Daemon::start(h.name, &h.profile(), &log, args, None);
        d.init(&h.dir.join("inim.key"));
        assert!(d.wait_running(300), "{}: the node did not open", h.name);
        h.sh(&format!(
            "inim agents create me {rights} --token-file me.token"
        ));
        d
    };
    let mut a = start(agnes, hers, "--read all --send all");
    let mut b = start(bert, his, "--allow invite.accept --read own --send own");
    std::fs::write(agnes.dir.join("bot.py"), &blocks("python")[0]).expect("bot.py");
    let log = out.dir.join("agnes.bot.log");
    let mut bot = Service::start(agnes, &Unit::named("bot.service"), &[], &[], &log);
    wait(60, || agnes.dir.join("bot.state").exists());

    let begin = Instant::now();
    let inv = a.ok(
        "invite.create",
        json!({ "ttl_s": 86_400, "auto_accept": true }),
    );
    let mut m = Model::new(bert, "me.token", begin + Duration::from_secs(MEET_S));
    let met = m.accepts(inv["uri"].as_str().expect("uri"), "Bert");
    let met_s = begin.elapsed().as_secs();
    // later than any run ends
    m.until = begin + Duration::from_secs(DAY_S);
    let every = Duration::from_secs(num("INIM_REAL_ASK_S", 300));
    let mut due = Instant::now();
    while let Some((npub, _)) = &met
        && !stop.load(Ordering::Relaxed)
    {
        if Instant::now() >= due {
            due += every;
            m.sends(npub, &format!("rn15: question {}", m.sent.len() + 1));
        }
        m.listens(due.min(Instant::now() + Duration::from_secs(5)));
    }

    let end = Instant::now() + Duration::from_secs(TEXT_S);
    let asked: Vec<String> = m.sent.iter().map(|(t, _)| t.clone()).collect();
    let answer = |q: &str| format!("You said: {q}");
    let heard = asked.iter().filter(|q| m.hears(&answer(q), end)).count();
    let took = asked.iter().filter_map(|q| m.took(q, &answer(q)));
    let took: Vec<u64> = took.map(|t| t.as_millis() as u64).collect();
    let (lost, twice) = (asked.len() - heard, m.read.len() - heard);
    out.line(
        "RN15",
        !asked.is_empty() && lost == 0 && twice == 0 && m.errors.is_empty(),
        &format!(
            "agents met={} in_s={met_s} questions={} lost={lost} twice={twice} answered_s=[{}] \
             calls_made_again={} errors={}",
            met.is_some(),
            asked.len(),
            spread(&took),
            m.again,
            m.errors.len()
        ),
    );
    let server = m.end();
    let program = programs::how(bot.stop(20));
    let codes = [a.stop(), b.stop()];
    out.line(
        "RN15",
        server == Some(0) && program == "signal 15" && codes == [Some(0); 2],
        &format!("agents stop inim-mcp={server:?} program=[{program}] inimd={codes:?}"),
    );
}

/// Around 00:00 UTC: a text each way every 20 s from 23:50 to 00:20. A
/// LeaseSet ends with its day; what does a person notice? `at`: "1", or the
/// time to take for midnight (seconds since 1970, for a rehearsal).
fn midnight(out: &Out, a: &Daemon, b: &Daemon, at: &str) {
    let next = match at.parse::<u64>() {
        Ok(t) if t > 1 => t,
        _ => (now_s() / DAY_S + 1) * DAY_S,
    };
    let start = next - 600;
    if now_s() > start || start - now_s() > 4 * 3_600 {
        out.line("RN9", false, "midnight not_in_reach");
        return;
    }
    std::thread::sleep(Duration::from_secs(start - now_s()));
    let t = talk(a, b, "midnight", 90, 20);
    let ms = |s: u64| s * 1000;
    // the day's LeaseSets are dropped 51 s before it ends, the next day's are
    // there some seconds after it began
    for (part, from, to) in [
        ("until_23:59", 0, ms(next - 60)),
        ("23:59_to_00:02", ms(next - 60), ms(next + 120)),
        ("from_00:02", ms(next + 120), u64::MAX),
    ] {
        let (lost, s) = t.between(from, to);
        out.line(
            "RN9",
            lost == 0 && t.twice == 0,
            &format!("texts {part} lost={lost} twice={} s=[{s}]", t.twice),
        );
    }
}

/// RN4, RN5: records of the test's own in the network database. Returns those
/// put for the days ahead, and when.
fn records(out: &Out, ctl_a: &Path, ctl_b: &Path) -> (Vec<Rec>, Instant) {
    // RN4: records put for the days ahead, read back, and again at the end
    let mut ahead = Vec::new();
    for (d, what) in [(1, "day+1"), (3, "day+3"), (7, "day+7")] {
        for _ in 0..6 {
            ahead.extend(put(ctl_a, 3_991, d, "i2pd", what));
        }
    }
    let put_at = Instant::now();
    for r in &ahead {
        out.append(
            "records.txt",
            &format!("{} {} {} {}", hex(&r.seed), r.day, r.kind, r.what),
        );
    }
    out.line("RN4", !ahead.is_empty(), &format!("put {}/18", ahead.len()));
    std::thread::sleep(Duration::from_secs(60));
    read_all(out, "RN4", ctl_b, &ahead, "after_1_min");

    // RN5: the size of a LeaseSet: 82 entries against 16
    let mut sized = Vec::new();
    for kind in ["i2pd", "java"] {
        for (len, n) in SIZES {
            let some: Vec<Rec> = (0..8)
                .filter_map(|_| put(ctl_a, len, 0, kind, &format!("entries={n},{kind}")))
                .collect();
            out.line(
                "RN5",
                some.len() == 8,
                &format!("put entries={n},{kind} {}/8", some.len()),
            );
            sized.extend(some);
        }
    }
    std::thread::sleep(Duration::from_secs(20));
    read_all(out, "RN5", ctl_b, &sized, "after_20_s");
    // keys nobody ever used: whoever does not say "none" did not answer
    for kind in ["i2pd", "java"] {
        let never: Vec<Rec> = (0..8)
            .filter_map(|_| {
                let mut seed = [0u8; 32];
                getrandom::fill(&mut seed).ok()?;
                Some(Rec {
                    seed,
                    day: (now_s() / DAY_S) as u32,
                    kind,
                    what: format!("never_put,{kind}"),
                })
            })
            .collect();
        let r = read(ctl_b, &never);
        out.line(
            "RN5",
            r.found == 0,
            &format!("never_put,{kind} {}", r.show(8)),
        );
    }
    (ahead, put_at)
}

#[test]
#[ignore = "goes to the real I2P network (crates/ci/real-net.sh)"]
fn real_net() {
    let out = Arc::new(Out {
        dir: PathBuf::from(env("INIM_REAL_OUT")),
        t0: Instant::now(),
    });
    let logs = PathBuf::from(env("INIM_REAL_LOGS"));
    let t = tempfile::Builder::new()
        .prefix("rn")
        .tempdir()
        .expect("tmp");
    let start = |name: &'static str, args: Vec<String>| {
        let d = Daemon::start(
            name,
            &t.path().join(name),
            &out.dir.join(format!("{name}.log")),
            args,
            None,
        );
        d.init(&t.path().join(format!("{name}.key")));
        assert!(d.wait_running(300), "{name}: the node did not open");
        d
    };
    // a refusal ends its step, not the run
    let ask = |step: &str, d: &Daemon, method: &str, params: Value| -> Value {
        d.call(method, params).unwrap_or_else(|e| {
            out.line(step, false, &format!("{} {method}: {e}", d.name));
            Value::Null
        })
    };

    // RN1: from nothing to a Destination others can look up
    let t1 = now_ms();
    let mut alice = start("alice", own_router(&logs, "alice"));
    let mut bob = start("bob", own_router(&logs, "bob"));
    let [kinds_a, kinds_b] =
        [&alice, &bob].map(|d| KindsWatch::new(d.dir().join("router/data/netDb")));
    let mut ready = [None, None];
    let mut up = [None, None];
    wait(num("INIM_REAL_UP_S", 1_500), || {
        for (i, d) in [&alice, &bob].into_iter().enumerate() {
            if ready[i].is_none() && d.router_ready() {
                ready[i] = Some(now_ms() - t1);
                // this router carries nobody else's traffic
                let r = control(&sock(d, "control_socket"), async |c| {
                    c.transit_set(false, 0, 1).await.map_err(|e| e.to_string())
                });
                out.line("RN0", r.is_ok(), &format!("{} transit off", d.name));
            }
            if up[i].is_none() && d.counter("leaseset_verified") > 0 {
                up[i] = Some(now_ms() - t1);
            }
        }
        up.iter().all(Option::is_some)
    });
    let sec = |t: Option<u64>| t.map_or("none".to_owned(), |v| format!("{:.0}", v as f64 / 1000.0));
    let there = up.iter().all(Option::is_some);
    out.line(
        "RN1",
        there,
        &format!(
            "start router_ready_s={},{} leaseset_verified_s={},{}",
            sec(ready[0]),
            sec(ready[1]),
            sec(up[0]),
            sec(up[1])
        ),
    );
    out.counters("RN1", &[&alice, &bob]);
    if !there {
        // nothing below can work; the logs say why
        let codes = (alice.stop(), bob.stop());
        out.line("RN12", false, &format!("stop {codes:?}"));
        return;
    }
    let (na, nb) = (alice.npub(), bob.npub());
    let (ctl_a, ctl_b) = (sock(&alice, "control_socket"), sock(&bob, "control_socket"));

    // RN2: an invitation, from its import to the conversation
    let marks = Marks::new(&logs, &["alice", "bob"]);
    let inv = ask(
        "RN2",
        &alice,
        "invite.create",
        json!({ "ttl_s": 86_400, "auto_accept": true, "name": "Alice" }),
    );
    let t2 = now_ms();
    ask(
        "RN2",
        &bob,
        "invite.accept",
        json!({ "uri": inv["uri"], "name": "Bob" }),
    );
    let (est, conv) = meet(&alice, &bob, t2);
    let rotated = wait(MEET_S, || {
        alice.contact(&nb)["bootstrap"] == false && bob.contact(&na)["bootstrap"] == false
    })
    .then(|| now_ms() - t2);
    out.line(
        "RN2",
        conv.is_some(),
        &format!(
            "invitation established_s={} conversation_s={} rotated_s={}",
            sec(est),
            sec(conv),
            sec(rotated)
        ),
    );
    out.counters("RN2", &[&alice, &bob]);
    marks.cut("rn2");

    // RN15: agents, from here to the end
    let agents = Agents::new(
        out.clone(),
        t.path(),
        [at_router_of(&alice), at_router_of(&bob)],
    );

    // RN3: what is left of an earlier run's records
    if let Some(f) = var("INIM_REAL_BEFORE").filter(|_| !hidden()) {
        let recs = records_of(Path::new(&f));
        let today = (now_s() / DAY_S) as u32;
        // one that ran out is not lost
        let live: Vec<Rec> = recs.into_iter().filter(|r| r.day >= today).collect();
        read_all(&out, "RN3", &ctl_b, &live, "from_an_earlier_run");
    }

    // RN4, RN5: records in the network database
    let (ahead, put_at) = if hidden() {
        (Vec::new(), Instant::now())
    } else {
        records(&out, &ctl_a, &ctl_b)
    };

    // RN6: texts
    if conv.is_some() {
        talk(&alice, &bob, "rn6", num("INIM_REAL_ROUNDS", 10), 30).line(&out, "RN6", "each_way");
        out.counters("RN6", &[&alice, &bob]);
    }

    // RN7: a public link: the request, the owner's yes, the conversation
    let mut carol = start("carol", at_router_of(&bob));
    let nc = carol.npub();
    let link = ask("RN7", &alice, "link.create", json!({ "name": "Alice" }));
    let t7 = now_ms();
    ask(
        "RN7",
        &carol,
        "invite.accept",
        json!({ "uri": link["uri"], "name": "Carol" }),
    );
    let asked = wait(MEET_S, || {
        alice.list("requests.list").iter().any(|r| r["npub"] == nc)
    });
    let asked_s = asked.then(|| now_ms() - t7);
    let t7 = now_ms();
    let taken = asked
        && alice
            .call("requests.accept", json!({ "id": link["id"], "npub": nc }))
            .is_ok();
    let (est, conv_c) = if taken {
        meet(&alice, &carol, t7)
    } else {
        (None, None)
    };
    out.line(
        "RN7",
        conv_c.is_some(),
        &format!(
            "link request_s={} after_yes: established_s={} conversation_s={}",
            sec(asked_s),
            sec(est),
            sec(conv_c)
        ),
    );
    out.counters("RN7", &[&alice, &carol]);

    // RN8: Bob finds Carol by her npub alone
    let marks = Marks::new(&logs, &["bob"]);
    ask("RN8", &carol, "box.reading", json!({ "reading": "hourly" }));
    let t8 = now_ms();
    ask(
        "RN8",
        &bob,
        "search.start",
        json!({ "npub": nc, "name": "Bob" }),
    );
    let placed = wait(FOUND_S, || {
        bob.list("search.list")
            .iter()
            .any(|s| s["state"] != "placing" && s["state"] != "queued")
    })
    .then(|| now_ms() - t8);
    carol.ok("box.screen", json!({ "shown": true }));
    let mut shown = Instant::now();
    let found = wait(FOUND_S, || {
        // the screen counts as looked at for a quarter of an hour
        if shown.elapsed().as_secs() > 600 {
            carol.ok("box.screen", json!({ "shown": true }));
            shown = Instant::now();
        }
        carol
            .list("requests.list")
            .iter()
            .any(|r| r["npub"] == nb && r["by_npub"] == true)
    });
    let found_s = found.then(|| now_ms() - t8);
    let t8 = now_ms();
    let req = carol
        .list("requests.list")
        .into_iter()
        .find(|r| r["npub"] == nb)
        .unwrap_or(Value::Null);
    let (est, conv_b) = if found
        && carol
            .call("requests.accept", json!({ "id": req["id"], "npub": nb }))
            .is_ok()
    {
        meet(&carol, &bob, t8)
    } else {
        (None, None)
    };
    let search = bob.list("search.list").first().cloned();
    out.line(
        "RN8",
        conv_b.is_some(),
        &format!(
            "npub placed_s={} found_s={} after_yes: established_s={} conversation_s={} search={}",
            sec(placed),
            sec(found_s),
            sec(est),
            sec(conv_b),
            search.map_or(Value::Null, |s| s["state"].clone())
        ),
    );
    out.counters("RN8", &[&bob, &carol]);
    marks.cut("rn8");

    // RN9: midnight
    if let Some(at) = var("INIM_REAL_MIDNIGHT").filter(|_| conv.is_some()) {
        midnight(&out, &alice, &bob, &at);
        out.counters("RN9", &[&alice, &bob]);
    }

    // RN10: a contact is revoked
    if conv_c.is_some() {
        let t10 = now_ms();
        ask("RN10", &alice, "contacts.revoke", json!({ "npub": nc }));
        let done = wait(MEET_S, || {
            alice
                .call("contacts.revocation", json!({ "npub": nc }))
                .is_ok_and(|v| v["revocation"]["state"] == "router_confirmed")
        })
        .then(|| now_ms() - t10);
        out.line(
            "RN10",
            done.is_some(),
            &format!("revocation router_confirmed_s={}", sec(done)),
        );
    }

    // RN11: the records put ahead, at the end
    let keep = num("INIM_REAL_KEEP_S", 3_600);
    std::thread::sleep(Duration::from_secs(
        keep.saturating_sub(put_at.elapsed().as_secs()),
    ));
    let min = put_at.elapsed().as_secs() / 60;
    if !ahead.is_empty() {
        read_all(&out, "RN11", &ctl_b, &ahead, &format!("after_{min}_min"));
    }
    if conv.is_some() {
        talk(&alice, &bob, "rn11", 3, 30).line(&out, "RN11", "at_the_end");
    }

    // RN13: a router's place in the network
    for (d, kinds) in [(&alice, kinds_a), (&bob, kinds_b)] {
        let (known, peers, [taken, given_up, declined, built]) =
            place(&logs.join(format!("{}.router.log", d.name)), &[5, 30, 60]);
        let k = kinds.end();
        out.line(
            "RN13",
            known.first().is_some_and(|n| *n > 0) && k.all > 0,
            &format!(
                "{} hidden={} knows_after_5_30_60_min={known:?} neighbours_in_an_hour={peers} \
                 first_routers: taken={taken} given_up={given_up} declined={declined} tunnels_built={built} \
                 routers_seen={} not_reachable={} relay_nothing_too={} no_introducer_too={}",
                d.name,
                d.router()["hidden"],
                k.all,
                k.unreachable,
                k.no_relay,
                k.like_hidden
            ),
        );
    }

    // RN14: the way to each contact as the node measures it (P5.3), names
    // instead of npubs
    for d in [&alice, &bob, &carol] {
        let n = d.node();
        for w in n["ways"].as_array().into_iter().flatten() {
            let to = [&alice, &bob, &carol]
                .iter()
                .find(|p| w["npub"] == p.npub())
                .map_or("other", |p| p.name);
            out.line(
                "RN14",
                w["answers"].as_u64() > Some(0),
                &format!(
                    "{} to {to}: answers={} half_ms={} most_ms={} longest_ms={} sent={} again={} \
                     lost={} asked={}",
                    d.name,
                    w["answers"],
                    w["half_ms"],
                    w["most_ms"],
                    w["longest_ms"],
                    w["sent"],
                    w["again"],
                    w["lost"],
                    w["asked"]
                ),
            );
        }
    }

    if !agents.end() {
        out.line("RN15", false, "agents have not come to their end");
    }

    // RN12: everybody stops
    let errors: Vec<Value> = [&alice, &bob, &carol]
        .iter()
        .map(|d| d.node()["step_errors"].clone())
        .collect();
    let restarts: Vec<Value> = [&alice, &bob]
        .iter()
        .map(|d| d.router()["restarts"].clone())
        .collect();
    out.counters("RN12", &[&alice, &bob, &carol]);
    let codes = [carol.stop(), alice.stop(), bob.stop()];
    out.line(
        "RN12",
        codes == [Some(0); 3],
        &format!("stop {codes:?} step_errors={errors:?} router_restarts={restarts:?}"),
    );
}

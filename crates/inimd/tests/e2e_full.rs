//! The whole path through the program, each inimd with its own router
//! (Phase 4 WP6 patch 6a): rows WE1 … WE13 of docs/plans/p4-test-matrix.md.
//! Ignored: run by crates/ci/p4-stand.sh (part `wp6`) on a stand of its own:
//!
//!   INIM_STAND_SOCKDIR  the stand's socket directory (Carol, Dave, Eve and
//!                       Frank are attached to its routers srv, cli)
//!   INIM_STAND_WDIR     the stand's directory (ff1/, ff2/: explicit peers;
//!                       reseed.zip: the first peers of Alice's and Bob's
//!                       routers)
//!   INIM_STAND_OUT      report directory: p4-wp6.txt (one line per row),
//!                       wp6/<name>.log (inimd's logs)
//!   INIM_TEST_ROUTER    the fork's router, run by Alice's and Bob's inimd
//!   INIM_STAND_TRACES   a directory for their routers' logs and the traces,
//!                       `<name>.<start>.strace`, with `profiles` (whose they
//!                       are); crates/ci/wp6-audit.py reads the traces after
//!                       the test (WA1 … WA5)
//!   INIM_STAND_STRACE   the tracer's command line for these two; unset: no
//!                       tracer
//!
//! Alice's inimd takes one contact per lane (`--lane-keys 1`), so her second
//! contact opens lane 2.

mod e2e_support;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use e2e_support::{Daemon, Tracer, alive, both_ways, env, kill, out_dir, router_hash, wait};
use serde_json::{Value, json};

/// Limits of the rows (seconds).
const READY_S: u64 = 60;
const REQUEST_S: u64 = 600;
const ENROLL_S: u64 = 600;
const CONVERSATION_S: u64 = 300;
const ROTATION_S: u64 = 300;
const MESSAGE_S: u64 = 300;
const REVOKED_S: u64 = 180;
/// The first texts after a router or an inimd was killed: the other routers
/// drop the dead tunnels and sessions by their own timers.
const RECOVERY_S: u64 = 600;
/// How long nothing must happen.
const QUIET_S: u64 = 60;

fn report(row: &str, ok: bool, facts: &str) {
    e2e_support::report("WP6", "p4-wp6.txt", row, ok, facts);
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

/// Where a router inimd runs writes its log: with the traces, kept when the
/// part fails.
fn router_log(name: &str) -> PathBuf {
    PathBuf::from(env("INIM_STAND_TRACES")).join(format!("{name}.router.log"))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// inimd runs its own router, whose first peers come from a local bundle.
fn own_router(name: &str) -> Vec<String> {
    let seed = PathBuf::from(env("INIM_STAND_WDIR")).join("reseed.zip");
    let mut a = vec![
        "--router".into(),
        env("INIM_TEST_ROUTER"),
        "--reseed-file".into(),
        seed.display().to_string(),
        "--router-log".into(),
        router_log(name).display().to_string(),
        "--router-loglevel".into(),
        "debug".into(),
    ];
    a.extend(stand_options());
    a
}

fn attached(router: &str) -> Vec<String> {
    let sock = PathBuf::from(env("INIM_STAND_SOCKDIR"));
    let path = |s: &str| {
        sock.join(format!("{router}-{s}.sock"))
            .display()
            .to_string()
    };
    let mut a = vec![
        "--router-i2cp".into(),
        path("i2cp"),
        "--router-control".into(),
        path("ctl"),
    ];
    a.extend(stand_options());
    a
}

fn tracer() -> Option<Tracer> {
    let cmd = std::env::var("INIM_STAND_STRACE").ok()?;
    Some(Tracer {
        cmd: cmd.split_whitespace().map(str::to_owned).collect(),
        dir: PathBuf::from(env("INIM_STAND_TRACES")),
    })
}

/// Both hold the other as a contact, with one conversation between them.
fn in_contact(a: &Daemon, b: &Daemon) -> bool {
    a.conversations(&b.npub()).len() == 1 && b.conversations(&a.npub()).len() == 1
}

fn established(a: &Daemon, b: &Daemon) -> bool {
    a.has_event("enrollment.established", "npub", &b.npub())
        && b.has_event("enrollment.established", "npub", &a.npub())
}

/// The conversation `npub` names at `d` now.
fn present(d: &Daemon, npub: &str) -> Option<String> {
    d.call("messages.list", json!({ "conv": npub, "limit": 1 }))
        .ok()
        .and_then(|v| v["group"].as_str().map(str::to_owned))
}

/// The waiting request of `npub`.
fn request_of(d: &Daemon, npub: &str) -> Value {
    d.list("requests.list")
        .into_iter()
        .find(|r| r["npub"] == npub)
        .unwrap_or(Value::Null)
}

struct Rows(Vec<&'static str>);

impl Rows {
    fn row(&mut self, row: &'static str, ok: bool, facts: &str) {
        report(row, ok, facts);
        if !ok {
            self.0.push(row);
        }
    }
}

struct People {
    dir: PathBuf,
    logs: PathBuf,
}

impl People {
    fn start(&self, name: &'static str, args: Vec<String>, tracer: Option<Tracer>) -> Daemon {
        let d = Daemon::start(
            name,
            &self.dir.join(name),
            &self.logs.join(format!("{name}.log")),
            args,
            tracer,
        );
        d.init(&self.dir.join(format!("{name}.key")));
        d
    }
}

#[test]
#[ignore = "needs the fork stand (crates/ci/p4-stand.sh)"]
fn stand_wp6() {
    let t = tempfile::Builder::new()
        .prefix("w6")
        .tempdir()
        .expect("tmp");
    let logs = match out_dir() {
        Some(o) => o.join("wp6"),
        None => t.path().join("logs"),
    };
    std::fs::create_dir_all(&logs).expect("logs");
    let people = People {
        dir: t.path().to_owned(),
        logs,
    };
    let mut rows = Rows(vec![]);

    // WE1: two inimd, each with a router of its own
    let t0 = Instant::now();
    let mut alice = people.start(
        "alice",
        [own_router("alice"), vec!["--lane-keys".into(), "1".into()]].concat(),
        tracer(),
    );
    // a floodfill takes one new connection from an address at a time
    std::thread::sleep(Duration::from_secs(7));
    let mut bob = people.start("bob", own_router("bob"), tracer());
    let ready = wait(READY_S, || alice.router_ready() && bob.router_ready());
    let running = alice.wait_running(READY_S) && bob.wait_running(READY_S);
    let (na, nb) = (alice.npub(), bob.npub());
    let own = [&alice, &bob].iter().all(|d| {
        let (r, n) = (d.router(), d.node());
        r["implementation"] == "i2pd-inim"
            && r["netid"] == 77
            && r["reseed"] == "file"
            && r["restarts"] == 0
            && n["router"] == "supervised"
            && n["i2cp"] == r["i2cp_socket"]
    });
    let two = alice.router()["pid"] != bob.router()["pid"];
    if let Some(t) = tracer() {
        // for wp6-audit.py: the program and the two profiles
        let mut l = format!("inimd {}\n", e2e_support::BIN);
        for d in [&alice, &bob] {
            l += &format!("{} {}\n", d.name, d.dir().display());
        }
        std::fs::write(t.dir.join("profiles"), l).expect("profiles");
    }
    rows.row(
        "WE1",
        ready && running && own && two,
        &format!(
            "routers ready={ready} running={running} own={own} two={two} in {} s",
            t0.elapsed().as_secs()
        ),
    );

    // WE2: a one-time invitation; Alice decides; a text each way
    let t2 = Instant::now();
    let inv = alice.ok("invite.create", json!({ "ttl_s": 3600, "name": "Alice" }));
    let acc = bob.ok("invite.accept", json!({ "uri": inv["uri"], "name": "Bob" }));
    let asked = wait(REQUEST_S, || request_of(&alice, &nb) != Value::Null);
    let asked_s = t2.elapsed().as_secs();
    let req = request_of(&alice, &nb);
    let named = req["name"] == json!({ "text": "Bob", "untrusted": true })
        && req["id"] == inv["id"]
        && req["link"] == false;
    let t2 = Instant::now();
    let took = alice
        .call("requests.accept", json!({ "id": inv["id"], "npub": nb }))
        .is_ok();
    let est = wait(ENROLL_S, || established(&alice, &bob));
    let est_s = t2.elapsed().as_secs();
    let conv = wait(CONVERSATION_S, || in_contact(&alice, &bob));
    let sas = |d: &Daemon, n: &str| {
        d.call("enrollment.sas", json!({ "npub": n }))
            .map(|v| v["sas"].as_str().unwrap_or("").to_owned())
            .unwrap_or_default()
    };
    let (sa, sb) = (sas(&alice, &nb), sas(&bob, &na));
    let six = sa.chars().filter(char::is_ascii_digit).count() == 6 && sa == sb;
    let r = both_ways(&alice, &bob, "we2", MESSAGE_S);
    rows.row(
        "WE2",
        asked && named && took && est && conv && six && acc["inviter"] == na && r.is_ok(),
        &format!(
            "request={asked} in {asked_s} s named={named} accepted={took} established={est} in \
             {est_s} s conversation={conv} sas={six}; texts {r:?} s"
        ),
    );

    // WE3: the key the invitation gave is replaced by one of their own
    let t3 = Instant::now();
    let fresh = |a: &Daemon, n: &str| {
        let c = a.contact(n);
        c != Value::Null && c["bootstrap"] == false
    };
    let rotated = wait(ROTATION_S, || {
        fresh(&alice, &nb) && fresh(&bob, &na) && alice.counter("rotation_done") >= 1
    });
    let rot_s = t3.elapsed().as_secs();
    let r = both_ways(&alice, &bob, "we3", MESSAGE_S);
    rows.row(
        "WE3",
        rotated && r.is_ok(),
        &format!("rotated={rotated} {rot_s} s after WE2; texts {r:?} s"),
    );

    // WE4: a public link: three ask; one is taken, one refused, one blocked
    let mut carol = people.start("carol", attached("srv"), None);
    let mut dave = people.start("dave", attached("cli"), None);
    let mut eve = people.start("eve", attached("srv"), None);
    let up = [&carol, &dave, &eve]
        .iter()
        .all(|d| d.wait_running(READY_S));
    let (nc, nd, ne) = (carol.npub(), dave.npub(), eve.npub());
    let link = alice.ok("link.create", json!({ "name": "Alice" }));
    let t4 = Instant::now();
    for d in [&carol, &dave, &eve] {
        d.ok(
            "invite.accept",
            json!({ "uri": link["uri"], "name": d.name }),
        );
    }
    let waiting = |uri: &Value| {
        alice
            .list("link.list")
            .iter()
            .find(|l| l["uri"] == *uri)
            .and_then(|l| l["waiting"].as_u64())
            .unwrap_or(99)
    };
    let queued = wait(REQUEST_S, || waiting(&link["uri"]) == 3);
    let queued_s = t4.elapsed().as_secs();
    let from_link = [&nc, &nd, &ne].iter().all(|n| {
        let r = request_of(&alice, n);
        r["link"] == true && r["id"] == link["id"]
    });
    let taken = |p: &str| alice.contact(p) != Value::Null;
    let none_yet = !taken(&nc) && !taken(&nd) && !taken(&ne);
    let ans = |m: &str, p: Value| alice.call(m, p).is_ok();
    let did = ans("requests.accept", json!({ "id": link["id"], "npub": nc }))
        && ans("requests.reject", json!({ "id": link["id"], "npub": nd }))
        && ans(
            "requests.reject",
            json!({ "id": link["id"], "npub": ne, "block": true }),
        );
    let t4 = Instant::now();
    let est = wait(ENROLL_S, || established(&alice, &carol));
    let est_s = t4.elapsed().as_secs();
    let conv = wait(CONVERSATION_S, || in_contact(&alice, &carol));
    let empty = waiting(&link["uri"]) == 0 && alice.list("requests.list").is_empty();
    let blocked = alice.list("blocklist.list") == vec![json!(ne)];
    let r = both_ways(&alice, &carol, "we4", MESSAGE_S);
    // the refused and the blocked learn nothing: still waiting
    let left = QUIET_S.saturating_sub(t4.elapsed().as_secs());
    std::thread::sleep(Duration::from_secs(left));
    let state = |d: &Daemon| {
        d.call(
            "enrollment.state",
            json!({ "id": link["id"], "inviter": na }),
        )
        .map(|v| v["state"].as_str().unwrap_or("-").to_owned())
        .unwrap_or_else(|e| e)
    };
    let (sd, se) = (state(&dave), state(&eve));
    let untold = [&dave, &eve].iter().all(|d| {
        d.list("contacts.list").is_empty()
            && !d.events().iter().any(|e| {
                e["type"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("enrollment."))
            })
    }) && sd == se;
    rows.row(
        "WE4",
        up && queued
            && from_link
            && none_yet
            && did
            && est
            && conv
            && empty
            && blocked
            && untold
            && r.is_ok(),
        &format!(
            "queued={queued} in {queued_s} s from_link={from_link} no_contact_before={none_yet} \
             answered={did} established={est} in {est_s} s conversation={conv} queue_empty={empty} \
             blocked={blocked} refused_and_blocked untold={untold} ({sd}, {se}); texts {r:?} s"
        ),
    );

    // WE5: a person whose npub is blocked before he asks: his request is
    // dropped, and nobody is told; then the link is withdrawn
    let mut frank = people.start("frank", attached("cli"), None);
    let up = frank.wait_running(READY_S);
    let nf = frank.npub();
    let barred = ans("blocklist.add", json!({ "npub": nf }));
    let before = alice.counter("enroll_blocked");
    frank.ok(
        "invite.accept",
        json!({ "uri": link["uri"], "name": "Frank" }),
    );
    let t5 = Instant::now();
    let dropped = wait(REQUEST_S, || alice.counter("enroll_blocked") > before);
    let dropped_s = t5.elapsed().as_secs();
    std::thread::sleep(Duration::from_secs(QUIET_S));
    let nothing = waiting(&link["uri"]) == 0
        && alice.list("requests.list").is_empty()
        && !alice.has_event("enrollment.request", "npub", &nf)
        && frank.list("contacts.list").is_empty();
    let sf = state(&frank);
    let withdrawn = ans("link.revoke", json!({ "id": link["id"] }))
        && alice
            .list("link.list")
            .iter()
            .any(|l| l["uri"] == link["uri"] && l["state"] == "revoked");
    rows.row(
        "WE5",
        up && barred && dropped && nothing && sf == "requested" && withdrawn,
        &format!(
            "blocked={barred} request dropped={dropped} in {dropped_s} s nothing_listed={nothing} \
             frank {sf}; link_revoked={withdrawn}"
        ),
    );

    // WE6: lanes: Bob in lane 1, Carol in lane 2, texts in both
    let (lb, lc) = (
        alice.contact(&nb)["lane"].clone(),
        alice.contact(&nc)["lane"].clone(),
    );
    let r1 = both_ways(&alice, &bob, "we6", MESSAGE_S);
    let r2 = both_ways(&alice, &carol, "we6", MESSAGE_S);
    rows.row(
        "WE6",
        lb == 1 && lc == 2 && r1.is_ok() && r2.is_ok(),
        &format!("lanes {lb} {lc}; texts {r1:?} s, {r2:?} s"),
    );

    // WE7: Alice's router is killed; her inimd starts another, the node goes
    // on, every contact is looked up again
    let old = alice.router()["pid"].as_u64().expect("pid") as u32;
    let looked = alice.stat("lookups");
    let t7 = Instant::now();
    kill(old);
    let back = wait(READY_S, || {
        alice.router_ready() && alice.router()["pid"] != u64::from(old)
    });
    let back_s = t7.elapsed().as_secs();
    let r1 = both_ways(&alice, &bob, "we7", RECOVERY_S);
    let r2 = both_ways(&alice, &carol, "we7", RECOVERY_S);
    let again = alice.stat("lookups") - looked;
    let same_run = alice.node()["starts"] == 1 && alice.router()["restarts"] == 1;
    rows.row(
        "WE7",
        back && !alive(old) && r1.is_ok() && r2.is_ok() && again >= 2 && same_run,
        &format!(
            "new router ready={back} in {back_s} s; texts {r1:?} s, {r2:?} s; lookups again {again}; \
             node not restarted={same_run}"
        ),
    );

    // WE8: Alice's inimd is killed right after it took a text; the next one
    // stops the router left over, starts its own and sends the text, once
    let (pid, old) = (
        alice.pid(),
        alice.router()["pid"].as_u64().expect("pid") as u32,
    );
    let text = "we8: taken before the end";
    let sent = alice.send(&nb, text);
    kill(pid);
    let gone = wait(20, || !alive(pid));
    let left_over = alive(old);
    let t8 = Instant::now();
    alice.start_again();
    let running = wait(READY_S, || alice.router_ready()) && alice.wait_running(READY_S);
    let cleaned = !alive(old) && alice.router()["leftovers_stopped"] == 1;
    let got = wait(RECOVERY_S, || bob.count_text(&na, &na, text) >= 1);
    let got_s = t8.elapsed().as_secs();
    let r1 = both_ways(&alice, &bob, "we8", RECOVERY_S);
    let r2 = both_ways(&alice, &carol, "we8", RECOVERY_S);
    let once = bob.count_text(&na, &na, text) == 1;
    rows.row(
        "WE8",
        sent && gone && left_over && running && cleaned && got && once && r1.is_ok() && r2.is_ok(),
        &format!(
            "queued={sent} killed={gone} router_left={left_over} running={running} \
             left_router_stopped={cleaned}; text got={got} once={once} {got_s} s after the start; \
             texts {r1:?} s, {r2:?} s"
        ),
    );

    // WE9: the power goes: Alice's inimd and her router are killed at once,
    // again right after a text was taken
    let (pid, old) = (
        alice.pid(),
        alice.router()["pid"].as_u64().expect("pid") as u32,
    );
    let text = "we9: taken before the power went";
    let sent = alice.send(&nb, text);
    kill(pid);
    kill(old);
    let gone = wait(20, || !alive(pid) && !alive(old));
    let t9 = Instant::now();
    alice.start_again();
    let running = wait(READY_S, || alice.router_ready()) && alice.wait_running(READY_S);
    let none_left = alice.router()["leftovers_stopped"] == 0;
    let got = wait(RECOVERY_S, || bob.count_text(&na, &na, text) >= 1);
    let got_s = t9.elapsed().as_secs();
    let r1 = both_ways(&alice, &bob, "we9", RECOVERY_S);
    let r2 = both_ways(&alice, &carol, "we9", RECOVERY_S);
    let once = bob.count_text(&na, &na, text) == 1;
    rows.row(
        "WE9",
        sent && gone && running && none_left && got && once && r1.is_ok() && r2.is_ok(),
        &format!(
            "queued={sent} both_killed={gone} running={running} nothing_left={none_left}; text \
             got={got} once={once} {got_s} s after the start; texts {r1:?} s, {r2:?} s"
        ),
    );

    // WE10: Alice revokes Bob: confirmed by her router; a text of his does not
    // reach her, Carol's still do
    let group = present(&alice, &nb);
    let t10 = Instant::now();
    let asked = alice.call("contacts.revoke", json!({ "npub": nb })).is_ok();
    let rev = || {
        alice
            .call("contacts.revocation", json!({ "npub": nb }))
            .map(|v| v["revocation"].clone())
            .unwrap_or(Value::Null)
    };
    let confirmed = wait(REVOKED_S, || rev()["state"] == "router_confirmed");
    let rev_s = t10.elapsed().as_secs();
    let late = "we10: bob after he was revoked";
    let sent = bob.send(&na, late);
    let r = both_ways(&alice, &carol, "we10", MESSAGE_S);
    std::thread::sleep(Duration::from_secs(
        QUIET_S.saturating_sub(t10.elapsed().as_secs().saturating_sub(rev_s)),
    ));
    let unheard = group
        .as_deref()
        .is_some_and(|g| alice.count_text(g, &nb, late) == 0);
    let no_contact = alice.contact(&nb) == Value::Null;
    rows.row(
        "WE10",
        asked && confirmed && sent && unheard && no_contact && r.is_ok(),
        &format!(
            "revoked={asked} router_confirmed={confirmed} in {rev_s} s; bob's later text queued={sent} \
             unheard={unheard}; contact gone={no_contact}; alice and carol {r:?} s"
        ),
    );

    // WE11: two come back by new invitations. Bob, whom Alice removed: his
    // program still has her as a contact and does not ask a contact, so he
    // removes her first. Carol, who removed Alice, while Alice still has her:
    // her request says so (`again`), and Alice's yes ends the old access.
    // Alice's inimd is killed as soon as she said yes to both.
    let gc = present(&alice, &nc);
    let new_invitation = || alice.ok("invite.create", json!({ "ttl_s": 3600, "name": "Alice" }));
    let (ib, ic) = (new_invitation(), new_invitation());
    let accept =
        |d: &Daemon, i: &Value| d.call("invite.accept", json!({ "uri": i["uri"], "name": d.name }));
    let remove = |d: &Daemon| d.call("contacts.revoke", json!({ "npub": na })).is_ok();
    let kept = accept(&bob, &ib) == Err("refused: already_contact".into());
    let used =
        remove(&bob) && remove(&carol) && accept(&bob, &ib).is_ok() && accept(&carol, &ic).is_ok();
    let t11 = Instant::now();
    let asked = wait(REQUEST_S, || {
        let (b, c) = (request_of(&alice, &nb), request_of(&alice, &nc));
        b["id"] == ib["id"] && b["again"] == false && c["id"] == ic["id"] && c["again"] == true
    });
    let asked_s = t11.elapsed().as_secs();
    let yes = |i: &Value, n: &str| {
        alice
            .call("requests.accept", json!({ "id": i["id"], "npub": n }))
            .is_ok()
    };
    let yes = yes(&ib, &nb) && yes(&ic, &nc);
    let pid = alice.pid();
    kill(pid);
    let gone = wait(20, || !alive(pid));
    let t11 = Instant::now();
    alice.start_again();
    let running = wait(READY_S, || alice.router_ready()) && alice.wait_running(READY_S);
    // what an npub names now, at both the same and not the former one
    let new_one = |d: &Daemon, n: &str, old: &Option<String>| {
        let g = present(&alice, n);
        g.is_some() && g != *old && g == present(d, &na)
    };
    let conv_b = wait(ENROLL_S, || new_one(&bob, &nb, &group));
    let conv_c = wait(ENROLL_S, || new_one(&carol, &nc, &gc));
    let conv_s = t11.elapsed().as_secs();
    let r1 = both_ways(&alice, &bob, "we11", MESSAGE_S);
    let r2 = both_ways(&alice, &carol, "we11", MESSAGE_S);
    let closed: Vec<String> = [
        (&alice, &group),
        (&bob, &group),
        (&alice, &gc),
        (&carol, &gc),
    ]
    .into_iter()
    .map(|(d, g)| {
        d.call(
            "send_message",
            json!({ "to": g, "text": "we11: to the former one" }),
        )
        .err()
        .unwrap_or_else(|| "taken".into())
    })
    .collect();
    rows.row(
        "WE11",
        kept && used
            && asked
            && yes
            && gone
            && running
            && conv_b
            && conv_c
            && r1.is_ok()
            && r2.is_ok()
            && closed.iter().all(|c| c == "refused: conversation_closed"),
        &format!(
            "contact_not_asked={kept} used={used} asked={asked} in {asked_s} s yes={yes} \
             killed={gone} running={running}; a new conversation: bob {conv_b}, carol {conv_c}, \
             {conv_s} s after the start; texts {r1:?} s, {r2:?} s; the former ones: {closed:?}"
        ),
    );

    // WE12: everybody stops; no router stays, nobody panicked, no failed step
    let errors: Vec<u64> = [&alice, &bob, &carol, &dave, &eve, &frank]
        .iter()
        .map(|d| d.node()["step_errors"].as_u64().unwrap_or(99))
        .collect();
    let routers: Vec<u32> = [&alice, &bob]
        .iter()
        .map(|d| d.router()["pid"].as_u64().unwrap_or(0) as u32)
        .collect();
    let codes: Vec<Option<i32>> = [
        &mut alice, &mut bob, &mut carol, &mut dave, &mut eve, &mut frank,
    ]
    .into_iter()
    .map(Daemon::stop)
    .collect();
    let gone = wait(10, || routers.iter().all(|p| !alive(*p)));
    let reaped = alice.reap(10);
    let panics = [&alice, &bob, &carol, &dave, &eve, &frank]
        .iter()
        .any(|d| d.log_text().contains("panicked"));
    rows.row(
        "WE12",
        codes.iter().all(|c| *c == Some(0))
            && gone
            && reaped
            && !panics
            && errors.iter().all(|e| *e == 0),
        &format!(
            "exit {codes:?} routers_gone={gone} earlier_start_gone={reaped} panics={panics} \
             step_errors {errors:?}"
        ),
    );

    // WE13: no log holds what people said, who they are or what lets one in
    let mut secrets: Vec<(&str, String)> = Vec::new();
    for t in e2e_support::SENT.lock().expect("SENT").iter() {
        secrets.push(("a text", t.clone()));
        secrets.push(("a text in hex", hex(t.as_bytes())));
    }
    for t in e2e_support::TOKENS.lock().expect("TOKENS").iter() {
        secrets.push(("a token", t.clone()));
    }
    for n in [&na, &nb, &nc, &nd, &ne, &nf] {
        secrets.push(("an npub", n.clone()));
        let k = inim_core::identity::parse_npub(n).expect("npub");
        secrets.push(("an npub in hex", hex(&k)));
    }
    for (i, l) in [
        (&inv, "an invitation"),
        (&ib, "an invitation"),
        (&ic, "an invitation"),
        (&link, "a link"),
    ] {
        let uri = i["uri"].as_str().expect("uri");
        let body = uri.rsplit('/').next().expect("body");
        secrets.push((l, body.to_owned()));
    }
    let mut files: Vec<PathBuf> = [&alice, &bob, &carol, &dave, &eve, &frank]
        .iter()
        .map(|d| d.log().to_owned())
        .collect();
    files.extend(["alice", "bob"].map(router_log));
    let wdir = PathBuf::from(env("INIM_STAND_WDIR"));
    files.extend(["ff1", "ff2", "srv", "cli"].map(|r| wdir.join(format!("{r}.stdout"))));
    let mut found: Vec<String> = Vec::new();
    let mut bytes = 0;
    let mut empty = 0;
    for f in &files {
        let raw = std::fs::read(f).unwrap_or_default();
        bytes += raw.len();
        empty += usize::from(raw.is_empty());
        let text = String::from_utf8_lossy(&raw);
        for (what, s) in &secrets {
            if text.contains(s.as_str()) {
                found.push(format!("{what} in {}", f.display()));
            }
        }
    }
    found.dedup();
    rows.row(
        "WE13",
        found.is_empty() && empty == 0 && secrets.iter().all(|(_, s)| s.len() >= 12),
        &format!(
            "{} things looked for in {} logs ({bytes} bytes, {empty} empty): found {found:?}",
            secrets.len(),
            files.len()
        ),
    );
    assert!(rows.0.is_empty(), "rows failed: {:?}", rows.0);
}

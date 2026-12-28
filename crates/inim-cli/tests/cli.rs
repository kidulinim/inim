//! `inim` end to end against a real `inimd` (Phase 2 user path; rows E1–E4 of
//! docs/plans/p2-test-matrix.md). Needs inimd built next to inim
//! (`cargo test --workspace` builds both).

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use inim_core::ProfilePaths;
use serde_json::{Value, json};

fn inim_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_inim"))
}

fn inimd_bin() -> PathBuf {
    let p = inim_bin().with_file_name("inimd");
    assert!(
        p.exists(),
        "inimd not built next to inim; run `cargo test --workspace`"
    );
    p
}

fn inim(profile: &Path, args: &[&str], stdin: Option<&str>) -> Output {
    let mut child = Command::new(inim_bin())
        .arg("--profile")
        .arg(profile)
        .args(args)
        .env("INIMD", inimd_bin())
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn inim");
    if let Some(s) = stdin {
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(s.as_bytes())
            .expect("write");
    }
    child.wait_with_output().expect("wait")
}

fn json(o: &Output) -> Value {
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
        panic!(
            "not JSON ({e}): stdout={} stderr={}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    })
}

/// The command succeeded; if not, the failure shows what it said (a bare
/// `status.success()` left the red run 51050435965 without the reason).
#[track_caller]
fn ok(o: Output) -> Output {
    assert!(
        o.status.success(),
        "{}\nstdout: {}\nstderr: {}",
        o.status,
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    o
}

struct Stop<'a>(&'a Path);
impl Drop for Stop<'_> {
    fn drop(&mut self) {
        let _ = inim(self.0, &["daemon", "stop"], None);
    }
}

/// E1: start → init → identity → info → lock/unlock → export → stop → restart.
#[test]
fn e1_user_path() {
    let t = tempfile::tempdir().expect("tmp");
    let p = t.path().join("profile");
    let o = ok(inim(&p, &["--format", "json", "daemon", "start"], None));
    let _stop = Stop(&p);
    assert_eq!(json(&o)["state"], "uninitialized");

    let o = ok(inim(
        &p,
        &["--format", "json", "init", "--passphrase-stdin"],
        Some("pass phrase\n"),
    ));
    assert_eq!(json(&o)["unlock_mode"], "passphrase");

    let o = inim(&p, &["--format", "json", "identity", "generate"], None);
    let npub = json(&o)["identity"]["npub"]
        .as_str()
        .expect("npub")
        .to_owned();

    let o = inim(&p, &["--format", "json", "info"], None);
    let info = json(&o);
    assert_eq!(info["identity"]["npub"], npub.as_str());
    assert_eq!(info["unlock"]["mode"], "passphrase");
    assert!(
        info["storage"]["cipher_version"]
            .as_str()
            .expect("cipher")
            .starts_with('4')
    );

    let o = inim(&p, &["info"], None);
    let text = String::from_utf8_lossy(&o.stdout);
    assert!(
        text.contains(&npub) && text.contains("unlock     passphrase"),
        "{text}"
    );

    ok(inim(&p, &["lock"], None));
    let o = inim(&p, &["unlock", "--passphrase-stdin"], Some("wrong\n"));
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("bad_secret"));
    ok(inim(
        &p,
        &["unlock", "--passphrase-stdin"],
        Some("pass phrase\n"),
    ));

    // Export: refused without confirmation (exit 4), printed with it.
    assert_eq!(
        inim(&p, &["identity", "export"], None).status.code(),
        Some(4)
    );
    let o = inim(&p, &["identity", "export", "--confirm"], None);
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("nsec1"));

    ok(inim(&p, &["daemon", "stop"], None));
    let o = inim(&p, &["info"], None);
    assert_eq!(o.status.code(), Some(3), "daemon stopped → exit 3");

    // Restart: locked, same npub after unlock.
    ok(inim(&p, &["daemon", "start"], None));
    assert_eq!(
        json(&inim(&p, &["--format", "json", "info"], None))["state"],
        "locked"
    );
    ok(inim(
        &p,
        &["unlock", "--passphrase-stdin"],
        Some("pass phrase\n"),
    ));
    let o = inim(&p, &["--format", "json", "identity", "show"], None);
    assert_eq!(json(&o)["identity"]["npub"], npub.as_str());

    let log = std::fs::read_to_string(p.join("inimd.log")).expect("log");
    assert!(
        !log.contains("pass phrase") && !log.contains("nsec1"),
        "secret in the daemon log"
    );
}

/// E2: import path and the linkability warning; second identity refused.
#[test]
fn e2_import() {
    let t = tempfile::tempdir().expect("tmp");
    let p = t.path().join("profile");
    ok(inim(&p, &["daemon", "start"], None));
    let _stop = Stop(&p);
    ok(inim(&p, &["init", "--passphrase-stdin"], Some("pw\n")));
    let nsec = "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5\n";
    let o = ok(inim(&p, &["identity", "import", "--stdin"], Some(nsec)));
    assert!(String::from_utf8_lossy(&o.stdout).contains("warning:"));
    let o = inim(&p, &["--format", "json", "identity", "generate"], None);
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(json(&o)["error"]["data"]["code"], "identity_exists");
}

/// E3: keyfile profile for an agent: no prompt anywhere.
#[test]
fn e3_agent_keyfile_profile() {
    let t = tempfile::tempdir().expect("tmp");
    let p = t.path().join("profile");
    let kf = t.path().join("agent.kek");
    ok(inim(&p, &["daemon", "start"], None));
    let _stop = Stop(&p);
    ok(inim(
        &p,
        &[
            "init",
            "--unlock",
            "keyfile",
            "--keyfile",
            kf.to_str().expect("utf8"),
        ],
        None,
    ));
    ok(inim(&p, &["daemon", "stop"], None));
    ok(inim(&p, &["daemon", "start"], None));
    let info = json(&inim(&p, &["--format", "json", "info"], None));
    assert_eq!(info["state"], "unlocked");
    assert_eq!(info["unlock"]["lock_timeout_s"], 0);
    // After an explicit lock, `inim unlock` (no secret) re-reads the key file.
    ok(inim(&p, &["lock"], None));
    ok(inim(&p, &["unlock"], None));
}

/// E4: `daemon stop` returns once the profile is free, so a `daemon start`
/// right after it can have it. The owner here answers like inimd, removes its
/// socket and lets go of the profile a second later (inimd on a busy disk:
/// the restart in E1, run 51050435965).
#[test]
fn e4_stop_frees_the_profile() {
    let t = tempfile::tempdir().expect("tmp");
    let paths = ProfilePaths::new(t.path().join("profile"));
    inim_core::profile::ensure_private_dir(&paths.dir).expect("profile dir");
    let lock = File::create(paths.lock()).expect("lock file");
    lock.try_lock().expect("own the profile");
    inim_ipc::write_token(&paths.token()).expect("token");
    let listener = UnixListener::bind(paths.socket()).expect("socket");
    let freed = Arc::new(AtomicBool::new(false));
    let owner = {
        let (freed, socket) = (freed.clone(), paths.socket());
        std::thread::spawn(move || {
            let (mut w, _) = listener.accept().expect("client");
            let mut r = BufReader::new(w.try_clone().expect("clone"));
            for method in ["hello", "shutdown"] {
                let mut line = String::new();
                r.read_line(&mut line).expect("request");
                let req = inim_ipc::Request::read(line.as_bytes()).expect("json");
                assert_eq!(req.method, method);
                w.write_all(&inim_ipc::response_line(&req.id, Ok(json!({}))))
                    .expect("answer");
            }
            std::fs::remove_file(&socket).expect("remove the socket");
            std::thread::sleep(Duration::from_secs(1));
            freed.store(true, Ordering::SeqCst);
            drop(lock);
        })
    };
    let o = inim(&paths.dir, &["daemon", "stop"], None);
    let free = freed.load(Ordering::SeqCst);
    owner.join().expect("owner");
    ok(o);
    assert!(free, "`daemon stop` returned while the profile was owned");
    assert!(!paths.is_owned().expect("lock file"));
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_secs()
}

/// NU7 (Phase 4 WP5b): the node commands through `inim`, inimd attached to
/// socket paths where nothing listens (no network).
#[test]
fn nu7_cli_node_commands() {
    let t = tempfile::tempdir().expect("tmp");
    let p = t.path().join("profile");
    let kf = t.path().join("agent.kek");
    let i2cp = t.path().join("none-i2cp.sock");
    let ctl = t.path().join("none-ctl.sock");
    ok(inim(
        &p,
        &[
            "daemon",
            "start",
            "--router-i2cp",
            i2cp.to_str().expect("utf8"),
            "--router-control",
            ctl.to_str().expect("utf8"),
        ],
        None,
    ));
    let _stop = Stop(&p);
    ok(inim(
        &p,
        &[
            "init",
            "--unlock",
            "keyfile",
            "--keyfile",
            kf.to_str().expect("utf8"),
        ],
        None,
    ));
    let id = json(&inim(
        &p,
        &["--format", "json", "identity", "generate"],
        None,
    ));
    let npub = id["identity"]["npub"].as_str().expect("npub").to_owned();
    let deadline = Instant::now() + Duration::from_secs(30);
    while json(&inim(&p, &["--format", "json", "info"], None))["node"]["state"] != "running" {
        assert!(Instant::now() < deadline, "node not running");
        std::thread::sleep(Duration::from_millis(200));
    }
    let o = inim(&p, &["info"], None);
    assert!(
        text(&o).contains("node       running (router attached)"),
        "{}",
        text(&o)
    );

    // text: the URI first, then the id
    let before = unix_now();
    let o = ok(inim(
        &p,
        &["invite", "create", "--ttl", "1h", "--name", "Me"],
        None,
    ));
    let after = unix_now();
    let out = text(&o);
    let mut lines = out.lines();
    assert!(lines.next().expect("uri").starts_with("inim://i/"));
    let id_line = lines.next().expect("id");
    assert!(
        id_line.starts_with("id ") && id_line.len() == 3 + 32,
        "{id_line}"
    );
    let list = json(&inim(&p, &["--format", "json", "invite", "list"], None));
    let list = &list["invitations"];
    assert_eq!(list[0]["id"], id_line[3..]);
    assert_eq!(list[0]["auto_accept"], false);
    // one hour from a moment inside `invite create`, however long that took
    let expires = list[0]["expires_at"].as_u64().expect("expires");
    assert!(
        (before + 3600..=after + 3600).contains(&expires),
        "{expires}: called {before}, answered {after}"
    );
    // a wrong lifetime is a usage error of the CLI
    assert_eq!(
        inim(&p, &["invite", "create", "--ttl", "10x"], None)
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        inim(&p, &["invite", "create", "--ttl", "8d"], None)
            .status
            .code(),
        Some(1),
        "the node refuses over 7 days"
    );

    assert_eq!(
        text(&inim(&p, &["contacts", "list"], None)).trim(),
        "no contacts"
    );
    let o = inim(
        &p,
        &["--format", "json", "send", "--to", &npub, "--stdin"],
        Some("hello"),
    );
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(json(&o)["error"]["data"]["code"], "no_conversation");
    assert_eq!(
        inim(&p, &["send", "--to", &npub], None).status.code(),
        Some(2)
    );
    let o = inim(&p, &["link", "create"], None);
    assert!(text(&o).starts_with("inim://i/"));
    assert!(text(&inim(&p, &["offers", "policy"], None)).contains("\"ask\""));

    // events: text lines, JSON answer with run and next
    let o = inim(&p, &["events"], None);
    assert!(text(&o).contains("node.started"), "{}", text(&o));
    let e = json(&inim(
        &p,
        &["--format", "json", "events", "--since", "0"],
        None,
    ));
    assert_eq!(e["events"][0]["type"], "node.started");
    assert!(e["run"].is_string());
    // follow prints new events as they come, until stopped
    let mut follow = Command::new(inim_bin())
        .arg("--profile")
        .arg(&p)
        .args(["--format", "json", "events", "--follow"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("follow");
    let events = follow.stdout.take().expect("follow output");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(events).lines().map_while(Result::ok) {
            let _ = tx.send(l);
        }
    });
    // the next event of a type, waited for: a loaded machine is slow
    let next = |kind: &str| -> Value {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let l = rx
                .recv_timeout(left)
                .unwrap_or_else(|e| panic!("no {kind} from `events --follow`: {e}"));
            let e: Value = serde_json::from_str(&l).expect("a JSON line");
            if e["type"] == kind {
                return e;
            }
        }
    };
    next("node.started");
    ok(inim(&p, &["lock"], None));
    let stopped = next("node.stopped");
    assert_eq!(stopped["reason"], "lock");
    let _ = follow.kill();
    let _ = follow.wait();
    // locked: node commands say so
    let o = inim(&p, &["--format", "json", "contacts", "list"], None);
    assert_eq!(json(&o)["error"]["data"]["code"], "locked");
}

/// NU8 (patch 5c): `inim invite revoke`.
#[test]
fn nu8_cli_invite_revoke() {
    let t = tempfile::tempdir().expect("tmp");
    let p = t.path().join("profile");
    let kf = t.path().join("agent.kek");
    let i2cp = t.path().join("none-i2cp.sock");
    let ctl = t.path().join("none-ctl.sock");
    ok(inim(
        &p,
        &[
            "daemon",
            "start",
            "--router-i2cp",
            i2cp.to_str().expect("utf8"),
            "--router-control",
            ctl.to_str().expect("utf8"),
        ],
        None,
    ));
    let _stop = Stop(&p);
    ok(inim(
        &p,
        &[
            "init",
            "--unlock",
            "keyfile",
            "--keyfile",
            kf.to_str().expect("utf8"),
        ],
        None,
    ));
    ok(inim(&p, &["identity", "generate"], None));
    let inv = json(&inim(&p, &["--format", "json", "invite", "create"], None));
    let id = inv["id"].as_str().expect("id").to_owned();
    let o = ok(inim(&p, &["invite", "revoke", &id], None));
    assert_eq!(text(&o).trim(), format!("{id} revoked"));
    let list = json(&inim(&p, &["--format", "json", "invite", "list"], None));
    let list = &list["invitations"];
    assert_eq!(list[0]["state"], "revoked");
    let o = inim(&p, &["--format", "json", "invite", "revoke", &id], None);
    assert_eq!(o.status.code(), Some(1));
    let e = json(&o);
    assert_eq!(e["error"]["data"]["code"], "refused");
    assert_eq!(e["error"]["data"]["reason"], "not_outstanding");
}

/// NU13 (WP3 patch 7): `inim search …`, `inim box …`.
#[test]
fn nu13_cli_search_and_box() {
    let t = tempfile::tempdir().expect("tmp");
    let p = t.path().join("profile");
    let kf = t.path().join("agent.kek");
    let i2cp = t.path().join("none-i2cp.sock");
    let ctl = t.path().join("none-ctl.sock");
    ok(inim(
        &p,
        &[
            "daemon",
            "start",
            "--router-i2cp",
            i2cp.to_str().expect("utf8"),
            "--router-control",
            ctl.to_str().expect("utf8"),
        ],
        None,
    ));
    let _stop = Stop(&p);
    ok(inim(
        &p,
        &[
            "init",
            "--unlock",
            "keyfile",
            "--keyfile",
            kf.to_str().expect("utf8"),
        ],
        None,
    ));
    ok(inim(&p, &["identity", "generate"], None));
    let run = |args: &[&str]| text(&ok(inim(&p, args, None))).trim().to_owned();
    let as_json = |args: &[&str]| {
        let all: Vec<&str> = ["--format", "json"].iter().chain(args).copied().collect();
        json(&inim(&p, &all, None))
    };

    // off, and said so where it matters
    let off = "off: nobody finds me by npub (inim box reading daily)";
    assert_eq!(run(&["box", "reading"]), off);
    assert_eq!(run(&["box", "watch"]), off);
    assert_eq!(run(&["box", "reading", "daily"]), "daily, last read never");
    assert!(run(&["box", "watch"]).starts_with("reading the box now"));
    assert_eq!(run(&["box", "watch", "--stop"]), "daily, last read never");
    assert_eq!(as_json(&["box", "reading"])["reading"], "daily");
    let o = inim(&p, &["box", "reading", "weekly"], None);
    assert_eq!(o.status.code(), Some(1));

    // NIP-19's example npub
    let npub = "npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6";
    assert_eq!(
        run(&["search", "list"]),
        "nobody (inim search start <npub>)"
    );
    let line = run(&["search", "start", npub, "--ttl", "7d", "--note", "hello"]);
    let v = &as_json(&["search", "list"])["searches"];
    let id = v[0]["id"].as_str().expect("id").to_owned();
    let until = v[0]["expires_at"].as_u64().expect("time");
    assert!((unix_now() + 7 * 86_400 - 120..=unix_now() + 7 * 86_400).contains(&until));
    let want =
        format!("{id}  {npub}  placing (the request is on its way into the box)  until {until}");
    assert_eq!(line, want);
    assert_eq!(run(&["search", "list"]), want);
    assert_eq!(run(&["search", "now", &id]), want);
    let gone = format!("{id}  {npub}  withdrawn  until {until}");
    assert_eq!(run(&["search", "withdraw", &id]), gone);
    let e = as_json(&["search", "withdraw", &id]);
    assert_eq!(e["error"]["data"]["reason"], "no_open_search");
    let e = as_json(&["search", "start", npub, "--ttl", "366d"]);
    assert_eq!(e["error"]["data"]["reason"], "search_lifetime");
}

//! inimd as a process: ownership, IPC access control, lifecycle, unattended
//! unlock, shutdown. Criteria: docs/plans/p2-test-matrix.md (rows D1–D8).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use inim_ipc::{Client, ClientError, InitializeParams, NoParams, UnlockParams};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_inimd");

struct Daemon {
    child: Child,
    dir: PathBuf,
}

impl Daemon {
    fn start(dir: &Path, extra: &[&str]) -> Daemon {
        let log = std::fs::File::create(dir.with_extension("log")).expect("log");
        let child = Command::new(BIN)
            .arg("--profile")
            .arg(dir)
            .args(extra)
            .stdin(Stdio::null())
            .stdout(log.try_clone().expect("dup"))
            .stderr(log)
            .spawn()
            .expect("spawn inimd");
        let d = Daemon {
            child,
            dir: dir.to_owned(),
        };
        d.wait_ready();
        d
    }

    /// Waits until inimd answers: its socket file is there a moment before
    /// anybody can connect to it.
    fn wait_ready(&self) {
        let deadline = Instant::now() + Duration::from_secs(120);
        while !self.dir.join("ipc.token").exists()
            || UnixStream::connect(self.dir.join("inimd.sock")).is_err()
        {
            assert!(
                Instant::now() < deadline,
                "inimd not ready; log:\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.with_extension("log")).unwrap_or_default()
    }

    fn client(&self) -> Client {
        let token = inim_ipc::read_token(&self.dir.join("ipc.token")).expect("token");
        let mut c = Client::connect(&self.dir.join("inimd.sock"), Duration::from_secs(60))
            .expect("connect");
        c.hello(&token, "test").expect("hello");
        c
    }

    fn stop(mut self) -> std::process::ExitStatus {
        let _ = self.client().call("shutdown", &NoParams {});
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(s) = self.child.try_wait().expect("wait") {
                return s;
            }
            assert!(Instant::now() < deadline, "inimd did not stop");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn init_pass(c: &mut Client, pw: &str) -> Value {
    c.call(
        "initialize",
        &InitializeParams {
            mode: "passphrase".into(),
            passphrase: Some(pw.into()),
            keyfile: None,
            lock_timeout_s: None,
        },
    )
    .expect("initialize")
}

fn rpc_code(e: ClientError) -> String {
    match e {
        ClientError::Rpc(r) => r.app_code().unwrap_or_default().to_owned(),
        other => panic!("expected an RPC error, got {other}"),
    }
}

/// D1: files are private; no request is served before a valid hello; a bad
/// hello closes the connection.
#[test]
fn d1_access_control() {
    let t = tempfile::tempdir().expect("tmp");
    let dir = t.path().join("p");
    let d = Daemon::start(&dir, &[]);
    for (f, mode) in [
        ("inimd.sock", 0o600),
        ("ipc.token", 0o600),
        ("inimd.lock", 0o600),
    ] {
        let m = std::fs::metadata(dir.join(f))
            .expect(f)
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(m, mode, "{f}");
    }
    assert_eq!(
        std::fs::metadata(&dir).expect("dir").permissions().mode() & 0o777,
        0o700
    );

    for first in [
        r#"{"jsonrpc":"2.0","id":1,"method":"info"}"#.to_string(),
        json!({"jsonrpc":"2.0","id":1,"method":"hello","params":{"token":"0".repeat(64)}})
            .to_string(),
    ] {
        let mut s = UnixStream::connect(dir.join("inimd.sock")).expect("connect");
        s.set_read_timeout(Some(Duration::from_secs(10)))
            .expect("timeout");
        writeln!(s, "{first}").expect("write");
        let mut r = BufReader::new(s);
        let mut line = String::new();
        r.read_line(&mut line).expect("read");
        let v: Value = serde_json::from_str(&line).expect("json");
        assert_eq!(v["error"]["data"]["code"], "unauthorized", "{first}");
        line.clear();
        assert_eq!(
            r.read_line(&mut line).expect("eof"),
            0,
            "connection must be closed"
        );
    }
    let mut c = d.client();
    assert_eq!(
        c.call("info", &NoParams {}).expect("info")["state"],
        "uninitialized"
    );
    assert_eq!(
        rpc_code(c.call("nope", &NoParams {}).expect_err("unknown")),
        "method_not_found"
    );
    assert_eq!(
        rpc_code(c.call("lock", &json!({"x": 1})).expect_err("strict params")),
        "invalid_params"
    );
    let desc = c.call("describe", &NoParams {}).expect("describe");
    assert_eq!(desc["x-api-version"], 1);
    assert!(desc["methods"].as_array().expect("methods").len() >= 10);
    assert!(d.stop().success());
}

/// D2: one owner per profile.
#[test]
fn d2_single_owner() {
    let t = tempfile::tempdir().expect("tmp");
    let dir = t.path().join("p");
    let d = Daemon::start(&dir, &[]);
    let out = Command::new(BIN)
        .arg("--profile")
        .arg(&dir)
        .output()
        .expect("second");
    assert_eq!(out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&out.stderr).contains("owned by another inimd"));
    // The first owner is unaffected.
    assert_eq!(
        d.client().call("info", &NoParams {}).expect("info")["state"],
        "uninitialized"
    );
    assert!(d.stop().success());
}

/// D3: lifecycle across a restart; identity and state survive; wrong secret fails closed.
#[test]
fn d3_lifecycle_and_restart() {
    let t = tempfile::tempdir().expect("tmp");
    let dir = t.path().join("p");
    let d = Daemon::start(&dir, &[]);
    let mut c = d.client();
    assert_eq!(
        rpc_code(
            c.call("unlock", &UnlockParams::default())
                .expect_err("uninit")
        ),
        "not_initialized"
    );
    init_pass(&mut c, "s3cret pass");
    assert_eq!(
        rpc_code(
            c.call(
                "initialize",
                &InitializeParams {
                    mode: "passphrase".into(),
                    passphrase: Some("x".into()),
                    keyfile: None,
                    lock_timeout_s: None,
                }
            )
            .expect_err("twice")
        ),
        "already_initialized"
    );
    let id = c.call("generate_identity", &NoParams {}).expect("gen");
    let npub = id["identity"]["npub"].as_str().expect("npub").to_owned();
    c.call("lock", &NoParams {}).expect("lock");
    assert_eq!(
        rpc_code(c.call("get_own_profile", &NoParams {}).expect_err("locked")),
        "locked"
    );
    let bad = UnlockParams {
        passphrase: Some("nope".into()),
        key_material: None,
    };
    assert_eq!(
        rpc_code(c.call("unlock", &bad).expect_err("bad")),
        "bad_secret"
    );
    drop(c);
    assert!(d.stop().success());
    assert!(!dir.join("inimd.sock").exists() && !dir.join("ipc.token").exists());

    let d = Daemon::start(&dir, &[]);
    let mut c = d.client();
    assert_eq!(
        c.call("info", &NoParams {}).expect("info")["state"],
        "locked"
    );
    let ok = UnlockParams {
        passphrase: Some("s3cret pass".into()),
        key_material: None,
    };
    c.call("unlock", &ok).expect("unlock");
    let me = c.call("get_own_profile", &NoParams {}).expect("me");
    assert_eq!(me["identity"]["npub"], npub.as_str());
    drop(c);
    let log = d.log();
    assert!(d.stop().success());
    assert!(!log.contains("s3cret"), "passphrase in log");
}

/// D4: keyfile mode unlocks at start without a human.
#[test]
fn d4_keyfile_unattended() {
    let t = tempfile::tempdir().expect("tmp");
    let dir = t.path().join("p");
    let kf = t.path().join("agent.kek");
    let d = Daemon::start(&dir, &[]);
    d.client()
        .call(
            "initialize",
            &InitializeParams {
                mode: "keyfile".into(),
                passphrase: None,
                keyfile: Some(kf.to_string_lossy().into_owned()),
                lock_timeout_s: None,
            },
        )
        .expect("init");
    assert!(d.stop().success());
    let d = Daemon::start(&dir, &[]);
    let info = d.client().call("info", &NoParams {}).expect("info");
    assert_eq!(info["state"], "unlocked");
    assert_eq!(info["unlock"]["mode"], "keyfile");
    assert_eq!(info["unlock"]["unattended"], true);
    assert!(d.stop().success());
}

/// D5: fd mode: key material only through --unlock-fd.
#[test]
fn d5_fd_mode() {
    let t = tempfile::tempdir().expect("tmp");
    let dir = t.path().join("p");
    let kf = t.path().join("handover.kek");
    let d = Daemon::start(&dir, &[]);
    d.client()
        .call(
            "initialize",
            &InitializeParams {
                mode: "fd".into(),
                passphrase: None,
                keyfile: Some(kf.to_string_lossy().into_owned()),
                lock_timeout_s: None,
            },
        )
        .expect("init");
    assert!(d.stop().success());
    // Without the fd it stays locked.
    let d = Daemon::start(&dir, &[]);
    assert_eq!(
        d.client().call("info", &NoParams {}).expect("info")["state"],
        "locked"
    );
    assert!(d.stop().success());
    // With --unlock-fd 3 (bash wires the key file to fd 3).
    let log = std::fs::File::create(dir.with_extension("log")).expect("log");
    let child = Command::new("bash")
        .arg("-c")
        .arg("exec \"$0\" --profile \"$1\" --unlock-fd 3 3<\"$2\"")
        .arg(BIN)
        .arg(&dir)
        .arg(&kf)
        .stdin(Stdio::null())
        .stdout(log.try_clone().expect("dup"))
        .stderr(log)
        .spawn()
        .expect("spawn");
    let d = Daemon {
        child,
        dir: dir.clone(),
    };
    d.wait_ready();
    assert_eq!(
        d.client().call("info", &NoParams {}).expect("info")["state"],
        "unlocked"
    );
    assert!(d.stop().success());
}

/// D6: SIGTERM locks the profile, removes socket and token, exits 0.
#[test]
fn d6_sigterm() {
    let t = tempfile::tempdir().expect("tmp");
    let dir = t.path().join("p");
    let mut d = Daemon::start(&dir, &[]);
    init_pass(&mut d.client(), "pw");
    let pid = rustix::process::Pid::from_raw(d.child.id() as i32).expect("pid");
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).expect("kill");
    let status = d.child.wait().expect("wait");
    assert!(status.success(), "{status}");
    assert!(!dir.join("inimd.sock").exists());
    assert!(!dir.join("ipc.token").exists());
    assert!(d.log().contains("profile locked"));
}

/// D7: an over-long line is refused and the connection closed.
#[test]
fn d7_line_limit() {
    let t = tempfile::tempdir().expect("tmp");
    let dir = t.path().join("p");
    let d = Daemon::start(&dir, &[]);
    let token = inim_ipc::read_token(&dir.join("ipc.token")).expect("token");
    let mut s = UnixStream::connect(dir.join("inimd.sock")).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(10)))
        .expect("timeout");
    writeln!(
        s,
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"hello","params":{"token":token.as_str()}})
    )
    .expect("hello");
    let mut r = BufReader::new(s.try_clone().expect("clone"));
    let mut line = String::new();
    r.read_line(&mut line).expect("hello reply");
    let big = vec![b'x'; inim_ipc::MAX_LINE + 10];
    let _ = s.write_all(&big);
    line.clear();
    r.read_line(&mut line).expect("reply");
    let v: Value = serde_json::from_str(&line).expect("json");
    assert_eq!(v["error"]["data"]["code"], "invalid_request");
    assert!(d.stop().success());
}

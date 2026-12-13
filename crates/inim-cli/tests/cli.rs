//! `inim` end to end against a real `inimd` (Phase 2 user path; rows E1–E3 of
//! docs/plans/p2-test-matrix.md). Needs inimd built next to inim
//! (`cargo test --workspace` builds both).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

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
    let o = inim(&p, &["--format", "json", "daemon", "start"], None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let _stop = Stop(&p);
    assert_eq!(json(&o)["state"], "uninitialized");

    let o = inim(
        &p,
        &["--format", "json", "init", "--passphrase-stdin"],
        Some("pass phrase\n"),
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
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

    assert!(inim(&p, &["lock"], None).status.success());
    let o = inim(&p, &["unlock", "--passphrase-stdin"], Some("wrong\n"));
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("bad_secret"));
    assert!(
        inim(&p, &["unlock", "--passphrase-stdin"], Some("pass phrase\n"))
            .status
            .success()
    );

    // Export: refused without confirmation (exit 4), printed with it.
    assert_eq!(
        inim(&p, &["identity", "export"], None).status.code(),
        Some(4)
    );
    let o = inim(&p, &["identity", "export", "--confirm"], None);
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("nsec1"));

    assert!(inim(&p, &["daemon", "stop"], None).status.success());
    let o = inim(&p, &["info"], None);
    assert_eq!(o.status.code(), Some(3), "daemon stopped → exit 3");

    // Restart: locked, same npub after unlock.
    assert!(inim(&p, &["daemon", "start"], None).status.success());
    assert_eq!(
        json(&inim(&p, &["--format", "json", "info"], None))["state"],
        "locked"
    );
    assert!(
        inim(&p, &["unlock", "--passphrase-stdin"], Some("pass phrase\n"))
            .status
            .success()
    );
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
    assert!(inim(&p, &["daemon", "start"], None).status.success());
    let _stop = Stop(&p);
    assert!(
        inim(&p, &["init", "--passphrase-stdin"], Some("pw\n"))
            .status
            .success()
    );
    let nsec = "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5\n";
    let o = inim(&p, &["identity", "import", "--stdin"], Some(nsec));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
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
    assert!(inim(&p, &["daemon", "start"], None).status.success());
    let _stop = Stop(&p);
    let o = inim(
        &p,
        &[
            "init",
            "--unlock",
            "keyfile",
            "--keyfile",
            kf.to_str().expect("utf8"),
        ],
        None,
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(inim(&p, &["daemon", "stop"], None).status.success());
    assert!(inim(&p, &["daemon", "start"], None).status.success());
    let info = json(&inim(&p, &["--format", "json", "info"], None));
    assert_eq!(info["state"], "unlocked");
    assert_eq!(info["unlock"]["lock_timeout_s"], 0);
    // After an explicit lock, `inim unlock` (no secret) re-reads the key file.
    assert!(inim(&p, &["lock"], None).status.success());
    assert!(inim(&p, &["unlock"], None).status.success());
}

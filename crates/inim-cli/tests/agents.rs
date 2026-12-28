//! `inim agents` and `inim` as an agent, against a real `inimd` (Phase 6
//! patch P6.1; row AG21 of docs/plans/p6-test-matrix.md). Needs inimd built
//! next to inim, as cli.rs does.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

struct Run {
    profile: PathBuf,
}

impl Run {
    fn inim(&self, args: &[&str]) -> Output {
        self.command(args)
            .arg("--profile")
            .arg(&self.profile)
            .output()
            .expect("inim")
    }

    /// Without a profile: an agent somewhere else.
    fn command(&self, args: &[&str]) -> Command {
        let inim = PathBuf::from(env!("CARGO_BIN_EXE_inim"));
        let inimd = inim.with_file_name("inimd");
        assert!(inimd.exists(), "run `cargo test --workspace`");
        let mut c = Command::new(inim);
        c.args(args)
            .env("INIMD", inimd)
            .env_remove("INIM_TOKEN_FILE")
            .env_remove("INIM_SOCKET")
            .stdin(Stdio::null());
        c
    }

    #[track_caller]
    fn ok(&self, args: &[&str]) -> String {
        out(self.inim(args), 0)
    }

    /// The same as JSON.
    #[track_caller]
    fn json(&self, args: &[&str]) -> Value {
        let o = self.ok(&[args, &["--format", "json"]].concat());
        serde_json::from_str(&o).unwrap_or_else(|e| panic!("{args:?}: {e}: {o}"))
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.inim(&["daemon", "stop"]);
    }
}

/// What it printed, if it ended with `status`.
#[track_caller]
fn out(o: Output, status: i32) -> String {
    let t = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    assert_eq!(
        o.status.code(),
        Some(status),
        "stdout: {}\nstderr: {}",
        t(&o.stdout),
        t(&o.stderr)
    );
    t(if status == 0 { &o.stdout } else { &o.stderr })
}

fn path(p: &Path) -> &str {
    p.to_str().expect("utf-8")
}

/// AG21 (AC-P6-D05): the owner's commands, and the same program as an agent.
#[test]
fn ag21_cli() {
    let t = tempfile::tempdir().expect("tmp");
    let tmp = std::fs::canonicalize(t.path()).expect("real path");
    let agents = tmp.join("agents");
    std::fs::create_dir(&agents).expect("dir");
    // whatever the umask has made of them
    for d in [&tmp, &agents] {
        std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    }
    let socket = agents.join("s");
    let r = Run {
        profile: tmp.join("p"),
    };
    let (i2cp, control) = (tmp.join("none-i2cp.sock"), tmp.join("none-ctl.sock"));
    r.ok(&[
        "daemon",
        "start",
        "--router-i2cp",
        path(&i2cp),
        "--router-control",
        path(&control),
        "--agent-socket",
        path(&socket),
    ]);
    let key = tmp.join("k");
    r.ok(&["init", "--unlock", "keyfile", "--keyfile", path(&key)]);
    r.ok(&["identity", "generate"]);
    assert!(r.ok(&["agents", "list"]).contains("no agents"));

    // the token on the screen, once
    let o = r.inim(&["agents", "create", "plain"]);
    let said = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(said.contains("rights do not hold back a program"), "{said}");
    assert!(!said.contains("already waits"), "{said}");
    let printed = out(o, 0);
    let token = printed
        .lines()
        .find_map(|l| l.strip_prefix("token "))
        .expect("token");
    assert!(inim_core::agents::is_token(token), "{printed}");
    assert!(printed.contains("no rights"), "{printed}");
    assert!(!r.ok(&["agents", "list"]).contains("inim-agent-v1"));

    // every option, the token in a file
    let file = tmp.join("helper.token");
    let create = [
        "agents",
        "create",
        "helper",
        "--read",
        "all",
        "--send",
        "all",
        "--allow",
        "search",
        "--allow",
        "invite.create",
        "--ttl",
        "30d",
        "--sends-per-minute",
        "5",
        "--token-file",
        path(&file),
    ];
    let o = r.inim(&[&create[..], &["--format", "json"]].concat());
    let said = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(said.contains("already waits"), "search lets in: {said}");
    let a: Value = serde_json::from_str(&out(o, 0)).expect("json");
    assert_eq!(
        (&a["token"], &a["token_file"]),
        (&json!(null), &json!(file))
    );
    assert_eq!(a["sends_per_min"], 5);
    let caps: Vec<_> = a["rights"]
        .as_array()
        .expect("rights")
        .iter()
        .map(|r| {
            (
                r["capability"].as_str().unwrap_or("-"),
                r["conversation"].clone(),
            )
        })
        .collect();
    let all = json!("all");
    let none = json!(null);
    assert_eq!(
        caps,
        [
            ("read", all.clone()),
            ("send", all),
            ("search", none.clone()),
            ("invite.create", none)
        ]
    );
    let held = std::fs::read_to_string(&file).expect("the token");
    assert!(inim_core::agents::is_token(held.trim()), "{held}");
    let mode = std::fs::metadata(&file).expect("file").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    // an existing file is not written over, and then nothing is made
    let again = r.inim(&["agents", "create", "again", "--token-file", path(&file)]);
    assert!(out(again, 1).contains("exists"));
    assert_eq!(std::fs::read_to_string(&file).expect("the token"), held);
    // nor is a file left without a token
    let free = tmp.join("free");
    let taken = r.inim(&["agents", "create", "helper", "--token-file", path(&free)]);
    assert!(out(taken, 1).contains("agent_name_taken"));
    assert!(!free.exists());
    let l = r.json(&["agents", "list"]);
    assert_eq!(l["agents"].as_array().map(Vec::len), Some(2), "{l}");

    // one right more, one less
    let id = a["id"].as_str().expect("id");
    let g = r.json(&[
        "agents",
        "grant",
        id,
        "--allow",
        "contacts.manage",
        "--ttl",
        "24h",
    ]);
    assert_eq!(
        (&g["capability"], &g["state"]),
        (&json!("contacts.manage"), &json!("active"))
    );
    let bad = r.inim(&["agents", "grant", id, "--read", "all", "--allow", "admin"]);
    out(bad, 2);
    out(r.inim(&["agents", "grant", id]), 2);
    let number = a["rights"][3]["id"].to_string();
    let said = r.ok(&["agents", "revoke", id, "--right", &number]);
    assert!(said.contains(&format!("right {number}")), "{said}");
    let l = r.ok(&["agents", "list"]);
    for says in [
        "helper  active",
        "5 texts a minute",
        "contacts.manage",
        "invite.create      revoked",
    ] {
        assert!(l.contains(says), "{says:?} in\n{l}");
    }
    let before = r.json(&["agents", "list"])["agents"][1]["expires_at"].as_u64();
    let after = r.json(&["agents", "renew", id, "--ttl", "60d"])["expires_at"].as_u64();
    assert!(
        after > before.map(|t| t + 29 * 86_400),
        "{before:?} {after:?}"
    );
    let v = r.json(&["info"]);
    assert_eq!(
        (&v["agents"]["socket"], &v["agents"]["tokens"]),
        (&json!(socket), &json!(2))
    );
    assert!(r.ok(&["info"]).contains(&format!(
        "agents     2 tokens, 0 connections, socket {}",
        path(&socket)
    )));

    // as that agent, at both sockets
    let mine = ["--token-file", path(&file)];
    let theirs = ["--token-file", path(&file), "--socket", path(&socket)];
    let agent = |how: &[&str], args: &[&str]| -> Output {
        if how.contains(&"--socket") {
            // it knows of no profile
            let mut c = r.command(&[how, args].concat());
            c.env_remove("HOME").env_remove("XDG_DATA_HOME");
            c.output().expect("inim")
        } else {
            r.inim(&[how, args].concat())
        }
    };
    let nobody = inim_core::identity::npub_bech32(&hex_key(
        "79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798",
    ))
    .expect("npub");
    for how in [&mine[..], &theirs[..]] {
        let l = out(agent(how, &["contacts", "list", "--format", "json"]), 0);
        let l: Value = serde_json::from_str(&l).expect("json");
        assert_eq!(l, json!({"contacts": [], "next": null}));
        let i = out(agent(how, &["info"]), 0);
        assert!(i.contains("agent      ") && i.contains("helper"), "{i}");
        let m = agent(how, &["messages", &nobody]);
        assert!(out(m, 1).contains("no_conversation"));
        // what it lacks
        let no = agent(how, &["requests", "list"]);
        assert!(out(no, 1).contains("approvals.resolve"));
        let no = agent(how, &["identity", "show"]);
        assert!(out(no, 1).contains("only the owner"));
    }
    // the same from the environment
    let mut c = r.command(&["contacts", "list"]);
    c.env("INIM_TOKEN_FILE", &file).env("INIM_SOCKET", &socket);
    assert!(out(c.output().expect("inim"), 0).contains("no contacts"));

    // what an agent is not for, and tokens in the wrong hands
    out(r.inim(&["--token-file", path(&file), "agents", "list"]), 2);
    out(r.inim(&["--token-file", path(&file), "daemon", "stop"]), 2);
    out(r.inim(&["--socket", path(&socket), "info"]), 2);
    let owners = r.profile.join("ipc.token");
    let o = r.inim(&[
        "--token-file",
        path(&owners),
        "--socket",
        path(&socket),
        "info",
    ]);
    assert!(out(o, 1).contains("not an agent's token"));
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).expect("chmod");
    assert!(out(agent(&theirs, &["info"]), 1).contains("readable by group/others"));
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).expect("chmod");

    let said = r.ok(&["agents", "revoke", id]);
    assert!(said.contains("revoked, connections closed: 0"), "{said}");
    assert!(out(agent(&theirs, &["info"]), 1).contains("unauthorized"));
    let log = r.ok(&["audit", "--limit", "100"]);
    let actor = format!("agent:{id}");
    assert!(
        log.contains(&actor) && log.contains("agents.revoke"),
        "{log}"
    );
}

fn hex_key(s: &str) -> [u8; 32] {
    let mut k = [0u8; 32];
    for (i, b) in k.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).expect("hex");
    }
    k
}

//! The scope *own* at inimd as a process, and what the owner allows agents of
//! the profile (Phase 6 patch P6.3b, ADR-015 §4, §9): row OW11 of
//! docs/plans/p6-test-matrix.md, on the profile of `alice`.

use std::process::Output;

use serde_json::{Value, json};

mod alice;
use alice::*;

fn said(o: Output, status: i32) -> String {
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert_eq!(o.status.code(), Some(status), "{out}{err}");
    let t = if status == 0 { out } else { err };
    t.trim_end().to_owned()
}

/// OW11: `inim` gives the right and shows it; the contacts the owner has are
/// none of the agent's own. An invitation that accepts whoever uses it needs
/// the owner's leave for the profile, which outlasts inimd, is in the audit
/// log and no agent's to give.
#[test]
fn ow11_cli() {
    let a = Alice::new(840);
    let d = a.inimd();
    let file = a.tmp.path().join("agent.token");
    let file = file.to_str().expect("utf-8");
    let owner = |args: &[&str]| inim(&a.paths.dir, args);
    let agent = |args: &[&str]| inim(&a.paths.dir, &[&["--token-file", file], args].concat());
    let out = said(
        agent(&[
            "agents",
            "create",
            "bot",
            "--read",
            "own",
            "--send",
            "own",
            "--allow",
            "invite.create",
        ]),
        0,
    );
    let own = |t: &str| t.lines().filter(|l| l.ends_with(" own")).count();
    assert_eq!(own(&out), 2, "{out}");
    assert_eq!(own(&said(owner(&["agents", "list"]), 0)), 2);
    assert_eq!(own(&said(agent(&["info"]), 0)), 2);

    let out = said(agent(&["send", "--to", &a.bob, "--text", "hello"]), 1);
    assert!(out.contains("permission_denied"), "{out}");
    let l = said(agent(&["--format", "json", "contacts", "list"]), 0);
    let l: Value = serde_json::from_str(&l).expect("json");
    assert_eq!(l, json!({"contacts": [], "next": null}));

    let policy = |on: &str| format!("invitations of agents that accept whoever uses them: {on}");
    let invite = &["invite", "create", "--auto-accept"][..];
    assert_eq!(said(owner(&["agents", "policy"]), 0), policy("not allowed"));
    assert!(said(agent(invite), 1).contains("permission_denied"));
    let turn = |on: &str| said(owner(&["agents", "policy", "--auto-accept", on]), 0);
    assert_eq!(turn("on"), policy("allowed"));
    let token = std::fs::read_to_string(file).expect("token");
    let mut c = Conn::open(&d.socket, token.trim());
    let v = c.call("agents.policy", json!({"auto_accept": false}));
    assert_eq!(v["error"]["data"]["code"], "permission_denied", "{v}");
    said(owner(&["agents", "policy", "--auto-accept", "maybe"]), 2);
    d.shutdown();

    let d = a.inimd();
    assert_eq!(said(owner(&["agents", "policy"]), 0), policy("allowed"));
    said(agent(invite), 0);
    assert_eq!(turn("off"), policy("not allowed"));
    said(agent(invite), 1);
    let rows = d.owner().ok("list_audit_log", json!({"limit": 50}));
    let rows: Vec<&str> = inim_ipc::list_of(&rows)
        .iter()
        .filter(|r| r["action"] == "agents.policy" && r["outcome"] == "ok")
        .map(|r| r["detail"].as_str().expect("detail"))
        .collect();
    let row = |on: bool| json!({"auto_accept": on}).to_string();
    assert_eq!(rows, [row(false), row(true)], "only what changed it");
    d.shutdown();
}

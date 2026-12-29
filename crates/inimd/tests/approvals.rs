//! Approvals at inimd as a process (Phase 6 patch P6.3a, ADR-015 §9): rows
//! AP5 (killed), AP14, AP16 and AP17 of docs/plans/p6-test-matrix.md, on the
//! profile of `alice`.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

mod alice;
use alice::*;

#[track_caller]
fn code(v: &Value) -> &str {
    v["error"]["data"]["code"]
        .as_str()
        .unwrap_or_else(|| panic!("no error: {v}"))
}

/// The call waits. Its id.
#[track_caller]
fn waits(c: &mut Conn, method: &str, p: Value) -> String {
    let v = c.ok(method, p);
    assert_eq!(v["state"], "needs_approval", "{v}");
    v["approval"].as_str().expect("id").to_owned()
}

fn yes(id: &str) -> Value {
    json!({"id": id, "approve": true})
}

fn list(c: &mut Conn, method: &str) -> Vec<Value> {
    inim_ipc::list_of(&c.ok(method, json!({}))).to_vec()
}

/// The invitations that can be used. They are revoked, so that there is room.
fn invitations(o: &mut Conn) -> usize {
    let open: Vec<Value> = list(o, "invite.list")
        .into_iter()
        .filter(|i| i["state"] == "outstanding")
        .collect();
    for i in &open {
        o.ok("invite.revoke", json!({"id": i["id"]}));
    }
    open.len()
}

/// AP5: inimd is killed while it carries out a yes, each time a bit later. A
/// text is sent once, whatever the kill cut off; an invitation is made at most
/// once, and where that is not known it is said.
#[test]
fn ap5_killed_at_a_yes() {
    let mut a = Alice::new(830);
    let mut d = a.inimd();
    let token = d.agent(
        "a",
        json!([
            {"capability": "send", "conv": a.bob, "ask": true},
            {"capability": "invite.create", "ask": true},
        ]),
    );
    let mut texts = Vec::new();
    let mut asks = |d: &Daemon, k: usize| -> (String, bool) {
        let mut c = Conn::open(&d.socket, &token);
        if k % 3 == 2 {
            return (
                waits(&mut c, "invite.create", json!({"name": format!("n{k}")})),
                false,
            );
        }
        let text = format!("t{k:03}");
        let mut p = json!({"to": a.bob, "text": text});
        if k.is_multiple_of(2) {
            p["idempotency_key"] = json!(format!("k{k}"));
        }
        texts.push(text);
        (waits(&mut c, "send_message", p), true)
    };
    let mut took = Vec::new();
    for k in 0..6 {
        let (id, _) = asks(&d, k);
        let (mut o, t) = (d.owner(), Instant::now());
        assert_eq!(o.ok("approvals.resolve", yes(&id))["state"], "done");
        took.push(t.elapsed());
    }
    let since = d.owner().ok("wait_events", json!({"last": 0}))["next"].clone();
    let mut kills = Kills::new(took);
    let (mut ids, mut unsure, mut never) = (Vec::new(), 0, 0);
    while let Some(after) = kills.next() {
        let (id, is_text) = asks(&d, 6 + kills.done as usize);
        invitations(&mut d.owner());
        let answer = d.killed(None, "approvals.resolve", &yes(&id), after);
        kills.was(answer.is_some());
        d = a.inimd();
        let mut o = d.owner();
        let is = o.ok("approvals.state", json!({"id": id}));
        let mut made = invitations(&mut o);
        match (is["state"].as_str().expect("state"), is_text) {
            // inimd died before the yes was in
            ("open", _) => {
                assert_eq!((answer.is_some(), made), (false, 0));
                never += 1;
                assert_eq!(o.ok("approvals.resolve", yes(&id))["state"], "done");
                made += invitations(&mut o);
                assert_eq!(made, usize::from(!is_text));
            }
            ("done", _) => assert_eq!(made, usize::from(!is_text), "{is}"),
            ("unsure", false) => {
                assert!(answer.is_none() && made <= 1, "{is}");
                assert_eq!(is["reason"], "interrupted");
                unsure += 1;
            }
            _ => panic!("{is}"),
        }
        assert!(is["state"] == "open" || is["call"].is_null(), "{is}");
        ids.push(id);
    }
    // each has one end, and it was told once
    let mut told = Vec::new();
    let mut p = json!({"since": since, "limit": 1000});
    loop {
        let v = d.owner().ok("wait_events", p.clone());
        let e = v["events"].as_array().expect("events");
        if e.is_empty() {
            break;
        }
        let ends = e.iter().filter(|e| e["type"] == "approval.resolved");
        told.extend(ends.map(|e| e["approval"].as_str().expect("id").to_owned()));
        p["since"] = v["next"].clone();
    }
    assert_eq!(told, ids);
    d.shutdown();
    let got = a.bobs();
    texts.sort();
    assert_eq!(got, texts, "each once");
    report(&format!(
        "AP5 inimd killed {} times while it carried out a yes (which takes about {} ms): {} \
         without an answer; {never} times the yes was not in yet; of {} texts each is there once; \
         {unsure} invitations of which it is not known, none made twice",
        kills.done,
        kills.took.as_millis(),
        kills.unanswered,
        texts.len(),
    ));
}

/// AP16: which right can ask.
#[test]
fn ap16_form() {
    let a = Alice::new(831);
    let d = a.inimd();
    let mut o = d.owner();
    let give = |c: Value| json!({"name": "x", "capabilities": [c]});
    for c in [
        json!({"capability": "read", "conv": "all", "ask": true}),
        json!({"capability": "approvals.resolve", "ask": true}),
        json!({"capability": "identity.export"}),
        json!({"capability": "identity.export", "ask": false}),
        json!({"capability": "identity.export", "conv": "all", "ask": true}),
        json!({"capability": "send", "ask": true}),
        json!({"capability": "search", "ask": "yes"}),
    ] {
        let v = o.call("agents.create", give(c.clone()));
        assert_eq!(code(&v), "invalid_params", "{c}");
    }
    assert!(list(&mut o, "agents.list").is_empty());
    let made = o.ok(
        "agents.create",
        json!({"name": "x", "capabilities": [
            {"capability": "send", "conv": a.bob, "ask": true},
            {"capability": "search"},
            {"capability": "identity.export", "ask": true},
        ]}),
    );
    let asks = |v: &Value| -> Vec<bool> {
        let rights = v["rights"].as_array().expect("rights").iter();
        rights.map(|r| r["ask"].as_bool().expect("ask")).collect()
    };
    assert_eq!(asks(&made), [true, false, true]);
    let p = json!({"id": made["id"], "capability": "admin", "ask": true});
    assert_eq!(o.ok("agents.grant", p)["ask"], true);
    assert_eq!(
        asks(&list(&mut o, "agents.list")[0]),
        [true, false, true, true]
    );
    let mut c = Conn::open(&d.socket, made["token"].as_str().expect("token"));
    assert_eq!(
        asks(&c.ok("info", json!({}))["agent"]),
        [true, false, true, true]
    );
    // `describe` names what waits
    let m = c.ok("describe", json!({}))["methods"].clone();
    let waits: Vec<&str> = m
        .as_array()
        .expect("methods")
        .iter()
        .filter(|m| m["x-asks"] == true)
        .map(|m| m["name"].as_str().expect("name"))
        .collect();
    assert_eq!(waits.len(), 14, "{waits:?}");
    assert!(waits.contains(&"send_message") && !waits.contains(&"messages.withdraw"));
    // the audit log is only read, and the lock keeps nobody out: at once
    c.ok("list_audit_log", json!({}));
    c.ok("lock", json!({}));
    assert_eq!(o.ok("info", json!({}))["state"], "locked");
}

/// AP17: what waits outlasts a lock, a restart and a kill; it ends with the
/// right, at that very moment.
#[test]
fn ap17_over_a_restart() {
    let a = Alice::new(832);
    let mut d = a.inimd();
    let mut o = d.owner();
    let made = o.ok(
        "agents.create",
        json!({"name": "a", "capabilities": [
            {"capability": "send", "conv": a.bob, "ask": true},
            {"capability": "invite.create", "ask": true},
        ]}),
    );
    let token = made["token"].as_str().expect("token").to_owned();
    let mut c = Conn::open(&d.socket, &token);
    let text = waits(
        &mut c,
        "send_message",
        json!({"to": a.bob, "text": "later"}),
    );
    let invite = waits(&mut c, "invite.create", json!({}));
    let was = list(&mut o, "approvals.list");
    assert_eq!(was.len(), 2);
    o.ok("lock", json!({}));
    for (m, p) in [
        ("approvals.list", json!({})),
        ("approvals.resolve", yes(&text)),
        ("approvals.withdraw", json!({"id": text})),
    ] {
        for c in [&mut o, &mut c] {
            let v = c.call(m, p.clone());
            assert!(
                ["locked", "permission_denied"].contains(&code(&v)),
                "{m}: {v}"
            );
        }
    }
    o.ok("unlock", json!({}));
    assert_eq!(list(&mut o, "approvals.list"), was);
    d.shutdown();
    d = a.inimd();
    assert_eq!(list(&mut d.owner(), "approvals.list"), was);
    d.child.kill().expect("kill");
    d.child.wait().expect("wait");
    d = a.inimd();
    let mut o = d.owner();
    assert_eq!(list(&mut o, "approvals.list"), was);

    // the owner takes the right away: whoever waits hears it at once
    let mut c = Conn::open(&d.socket, &token);
    let end = c.ok("wait_events", json!({"last": 0}));
    c.send(
        "wait_events",
        &json!({"run": end["run"], "since": end["next"], "timeout_ms": 60_000}),
    );
    std::thread::sleep(Duration::from_millis(200));
    let (id, right) = (&made["id"], &made["rights"][0]["id"]);
    let t = Instant::now();
    o.ok("agents.revoke", json!({"id": id, "right": right}));
    let v = c.answer().expect("an answer")["result"].clone();
    assert!(t.elapsed() < Duration::from_secs(20));
    let e = &v["events"][0];
    assert_eq!(
        (&e["type"], &e["approval"], &e["state"], &e["reason"]),
        (
            &json!("approval.resolved"),
            &json!(text),
            &json!("expired"),
            &json!("right_ended")
        )
    );
    let v = o.ok("approvals.state", json!({"id": invite}));
    assert_eq!(v["state"], "open", "the other right stands");
    o.ok("agents.revoke", json!({"id": id}));
    let v = o.ok("approvals.state", json!({"id": invite}));
    assert_eq!(
        (&v["state"], &v["reason"]),
        (&json!("expired"), &json!("token_ended"))
    );
    assert_eq!(code(&o.call("approvals.resolve", yes(&invite))), "refused");
    assert_eq!(invitations(&mut o), 0);
}

/// AP14: `inim` for the agent and for who decides.
#[test]
fn ap14_cli() {
    let a = Alice::new(833);
    let d = a.inimd();
    let dir = &a.paths.dir;
    let file = a.tmp.path().join("helper.token");
    let token = file.to_str().expect("path");
    let owner = |args: &[&str]| inim(dir, args);
    let agent = |args: &[&str]| inim(dir, &[&["--token-file", token], args].concat());
    let made = owner(&[
        "--token-file",
        token,
        "agents",
        "create",
        "helper",
        "--ask-send",
        &a.bob,
        "--ask",
        "invite.create",
        "--ask",
        "identity.export",
    ]);
    let notes = String::from_utf8_lossy(&made.stderr).into_owned();
    assert!(
        notes.contains("whoever has the exported key is you"),
        "{notes}"
    );
    let out = said(made, 0);
    assert_eq!(
        out.lines().filter(|l| l.ends_with("  asks")).count(),
        3,
        "{out}"
    );

    let out = said(
        agent(&["send", "--to", &a.bob, "--text", "may\u{1b}[2J I?"]),
        0,
    );
    assert_eq!(out, "waits for a yes: call:1 (inim approvals show call:1)");
    let row = said(owner(&["approvals", "list"]), 0);
    let lines: Vec<&str> = row.lines().collect();
    assert_eq!(
        lines[0],
        format!("call:1  helper  send_message to {}", a.bob)
    );
    assert_eq!(lines[1], "    text: may\\u{1b}[2J I?");
    assert!(lines[2].starts_with("    waits until "), "{row}");
    assert_eq!(said(agent(&["approvals", "show", "call:1"]), 0), row);
    let out = said(owner(&["approvals", "accept", "call:1"]), 0);
    assert!(out.starts_with("call:1  done  message "), "{out}");
    let out = said(owner(&["approvals", "list"]), 0);
    assert_eq!(out, "nothing waits for a decision");
    let out = said(owner(&["approvals", "accept", "call:1"]), 1);
    assert!(out.contains("not_waiting"), "{out}");
    assert!(said(owner(&["messages", &a.bob]), 0).contains("I?"));

    said(agent(&["invite", "create"]), 0);
    let out = said(owner(&["approvals", "reject", "call:2"]), 0);
    assert_eq!(out, "call:2  rejected");
    said(agent(&["invite", "create"]), 0);
    let out = said(agent(&["approvals", "withdraw", "call:3"]), 0);
    assert_eq!(out, "call:3  withdrawn");
    let all = said(owner(&["approvals", "list", "--all"]), 0);
    for what in ["done  message", "    rejected", "    withdrawn"] {
        assert!(all.contains(what), "{all}");
    }

    let export = &["identity", "export", "--confirm"][..];
    let out = said(agent(export), 1);
    assert!(
        out.contains("call:4") && out.contains("call again"),
        "{out}"
    );
    let out = said(owner(&["approvals", "accept", "call:4"]), 0);
    assert!(out.starts_with("call:4  allowed"), "{out}");
    let nsec = said(agent(export), 0);
    assert_eq!(nsec, said(owner(export), 0));
    said(agent(export), 1);
    let v: Value =
        serde_json::from_str(&said(owner(&["--format", "json", "approvals", "list"]), 0))
            .expect("json");
    assert_eq!(v["approvals"][0]["method"], "export_identity");
    d.shutdown();
}

/// TC1: the right to switch transit asks unless the owner says otherwise, and
/// goes without a question into no token that is shown words of others, be it
/// only a name.
#[test]
fn tc1_the_right() {
    let a = Alice::new(834);
    let d = a.inimd();
    let mut o = d.owner();
    let transit = |ask: Value| json!({"capability": "transit.configure", "ask": ask});
    let mut n = 0;
    let mut create = |o: &mut Conn, rights: Value| {
        n += 1;
        o.call(
            "agents.create",
            json!({"name": format!("a{n}"), "capabilities": rights}),
        )
    };
    let refused = |v: &Value| {
        let e = &v["error"]["data"];
        assert_eq!(
            (&e["code"], &e["reason"]),
            (&json!("refused"), &json!("transit_has_to_ask")),
            "{v}"
        );
    };
    for (given, asks) in [
        (json!(null), true),
        (json!(true), true),
        (json!(false), false),
    ] {
        let v = create(&mut o, json!([transit(given)]));
        assert_eq!(v["result"]["rights"][0]["ask"], asks, "{v}");
    }
    let v = create(
        &mut o,
        json!([{"capability": "transit.configure", "conv": "all"}]),
    );
    assert_eq!(code(&v), "invalid_params");
    // every other right as before
    let v = create(&mut o, json!([{"capability": "search"}]));
    assert_eq!(v["result"]["rights"][0]["ask"], false, "{v}");

    for other in [
        json!({"capability": "read", "conv": "all"}),
        json!({"capability": "read", "conv": "own"}),
        json!({"capability": "read", "conv": a.bob, "ttl_s": 600}),
        json!({"capability": "approvals.resolve"}),
        json!({"capability": "contacts.manage"}),
        json!({"capability": "invite.accept", "ask": true}),
    ] {
        let alone = transit(json!(false));
        refused(&create(&mut o, json!([other, alone])));
        refused(&create(&mut o, json!([alone, other])));
        let v = create(&mut o, json!([other, transit(json!(null))]));
        assert_eq!(v["result"]["rights"][1]["ask"], true, "{v}");
        // and one after the other
        let with = |id: &Value, right: &Value| {
            let mut p = right.clone();
            p["id"] = id.clone();
            p
        };
        let one = create(&mut o, json!([alone]))["result"].clone();
        refused(&o.call("agents.grant", with(&one["id"], &other)));
        let one = create(&mut o, json!([other]))["result"].clone();
        refused(&o.call("agents.grant", with(&one["id"], &alone)));
        let v = o.ok("agents.grant", with(&one["id"], &transit(json!(null))));
        assert_eq!(v["ask"], true);
        // once it has that right no more
        let gone = json!({"id": one["id"], "right": one["rights"][0]["id"]});
        o.ok("agents.revoke", gone);
        let v = o.ok("agents.grant", with(&one["id"], &alone));
        assert_eq!(v["ask"], false);
    }
    // what shows the program nothing of others goes with it
    let v = create(
        &mut o,
        json!([
            {"capability": "send", "conv": "all"},
            {"capability": "invite.create"},
            {"capability": "search"},
            {"capability": "admin"},
            transit(json!(false)),
        ]),
    );
    assert_eq!(v["result"]["rights"][4]["ask"], false, "{v}");

    // this inimd runs no router
    let v = create(&mut o, json!([transit(json!(false))]));
    let token = v["result"]["token"].as_str().expect("token");
    let mut c = Conn::open(&d.socket, token);
    let said = c.ok("transit.get", json!({}));
    let keys: Vec<&String> = said.as_object().expect("object").keys().collect();
    assert_eq!(keys, ["applied", "enabled", "max_tunnels", "share_percent"]);
    let v = c.call("transit.set", json!({"enabled": false}));
    assert_eq!(code(&v), "no_router");
    d.shutdown();
}

/// TC5: `inim`, for the owner and for the programs; and what was done without
/// a question is not forgotten when inimd ends.
#[test]
fn tc5_cli() {
    // a router that never gets ready
    let router = std::path::Path::new("/bin/true");
    let a = Alice::new(835);
    let d = a.inimd_with(router);
    let dir = &a.paths.dir;
    let file = |name: &str| {
        let f = a.tmp.path().join(name);
        f.to_str().expect("path").to_owned()
    };
    let owner = |args: &[&str]| inim(dir, args);
    let agent =
        |name: &str, args: &[&str]| inim(dir, &[&["--token-file", &file(name)], args].concat());
    let create = |name: &str, args: &[&str]| {
        let o = agent(name, &[&["agents", "create", name], args].concat());
        let notes = String::from_utf8_lossy(&o.stderr).into_owned();
        (said(o, 0), notes)
    };
    for way in ["--allow", "--ask"] {
        let (out, notes) = create(way.trim_matches('-'), &[way, "transit.configure"]);
        assert!(out.contains("transit.configure  asks"), "{out}");
        assert!(notes.contains("can see which router is yours"), "{notes}");
        assert!(notes.contains("Each change waits for your yes"), "{notes}");
    }
    let (out, notes) = create("alone", &["--transit-without-asking"]);
    assert!(
        out.contains("transit.configure") && !out.contains("asks"),
        "{out}"
    );
    assert!(notes.contains("four times a day at most"), "{notes}");
    let wrong = [
        "agents",
        "create",
        "x",
        "--read",
        "all",
        "--transit-without-asking",
    ];
    let out = said(owner(&wrong), 1);
    assert!(out.contains("transit_has_to_ask"), "{out}");
    let (out, _) = create("reads", &["--read", "all"]);
    let id = out.split("  ").next().expect("id");
    let out = said(
        owner(&["agents", "grant", id, "--transit-without-asking"]),
        1,
    );
    assert!(out.contains("transit_has_to_ask"), "{out}");
    let o = owner(&["agents", "grant", id, "--allow", "transit.configure"]);
    let notes = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(notes.contains("Each change waits for your yes"), "{notes}");
    said(o, 0);

    let off = ["transit", "set", "--enabled=false"];
    let on = ["transit", "set", "--enabled"];
    for (k, to) in [off, on, off, on].iter().enumerate() {
        let out = said(agent("alone", to), 0);
        let is = if k % 2 == 0 { "off" } else { "on" };
        assert!(out.starts_with(&format!("transit    {is}")), "{out}");
        assert!(
            out.contains("\nrouter     does not have it so yet"),
            "{out}"
        );
    }
    d.shutdown();
    let d = a.inimd_with(router);
    let out = said(agent("alone", &off), 0);
    assert_eq!(out, "waits for a yes: call:1 (inim approvals show call:1)");
    let row = said(owner(&["approvals", "list"]), 0);
    let lines: Vec<&str> = row.lines().collect();
    assert_eq!(
        lines[..2],
        ["call:1  alone  transit.set", "    enabled: false"]
    );
    assert!(
        lines[2].contains("the whole network sees this change"),
        "{row}"
    );
    let show = || said(owner(&["transit", "show"]), 0);
    assert!(show().starts_with("transit    on"), "{}", show());
    let out = said(owner(&["approvals", "accept", "call:1"]), 0);
    assert_eq!(out, "call:1  done");
    assert!(show().starts_with("transit    off"), "{}", show());
    assert!(show().contains("not ready"), "{}", show());
    d.shutdown();
}

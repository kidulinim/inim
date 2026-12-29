//! Texts at inimd as a process (Phase 6 patch P6.2a, ADR-015 §11): rows ON3,
//! ON8, ON12 and RP9 of docs/plans/p6-test-matrix.md, on the profile of `alice`.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};

use inim_core::ProfilePaths;
use serde_json::{Value, json};

mod alice;
use alice::*;

/// ON3: inimd is killed while it sends, each time a bit later; the call is
/// made again until it is answered. Nothing is lost, and nothing is there
/// twice, at neither end.
#[test]
fn on3_killed_while_sending() {
    let mut a = Alice::new(631);
    let rights = json!([{"capability": "send", "conv": a.bob}]);
    let agent = a.inimd().agent("a", rights);
    let call = |k: u32| json!({"to": a.bob, "text": format!("t{k:03}"), "idempotency_key": format!("k{k}")});
    let mut d = a.inimd();
    let took: Vec<Duration> = (1_000..1_007)
        .map(|k| {
            let mut o = d.owner();
            let began = Instant::now();
            o.ok("send_message", call(k));
            began.elapsed()
        })
        .collect();
    let mut kills = Kills::new(took);
    let mut stored = 0;
    let mut ids = BTreeSet::new();
    let mut agents = BTreeSet::new();
    let mut withdrawn = Vec::new();
    while let Some(after) = kills.next() {
        let k = kills.done;
        let by = (k % 2 == 1).then_some(agent.as_str());
        let first = d.killed(by, "send_message", &call(k), after);
        d = a.inimd();
        let mut c = match by {
            Some(t) => Conn::open(&d.socket, t),
            None => d.owner(),
        };
        let r = c.ok("send_message", call(k));
        match &first {
            Some(f) => {
                assert_eq!(f["repeated"], false);
                assert_eq!(f["app_event_id"], r["app_event_id"]);
                assert_eq!(r["repeated"], true);
            }
            None => stored += u32::from(r["repeated"] == true),
        }
        kills.was(first.is_some());
        let id = r["app_event_id"].as_str().expect("id").to_owned();
        if by.is_some() {
            agents.insert(id.clone());
        }
        assert!(ids.insert(id));
        // whose text it is was not lost either
        if k % 8 == 7 {
            let p = json!({"conv": a.bob, "app_event_id": r["app_event_id"]});
            let w = c.ok("messages.withdraw", p);
            assert_eq!(w["state"], "withdrawn", "{w}");
            withdrawn.push((k, w["gone"] == true));
        }
    }
    let texts = |without: &dyn Fn(u32) -> bool| -> Vec<String> {
        let mut t: Vec<String> = (0..kills.done)
            .filter(|k| !without(*k))
            .chain(1_000..1_007)
            .map(|k| format!("t{k:03}"))
            .collect();
        t.sort();
        t
    };
    let p = json!({"conv": a.bob, "limit": 200, "service": false});
    let l = d.owner().rows("messages.list", p, "before");
    let mut hers: Vec<String> = l
        .iter()
        .map(|m| m["text"].as_str().expect("text").to_owned())
        .collect();
    hers.sort();
    // whatever was cut off, the audit log names each text of the agent
    let l = d
        .owner()
        .rows("list_audit_log", json!({"limit": 1000}), "after");
    let named: BTreeSet<String> = l
        .iter()
        .filter(|r| r["action"] == "send_message" && r["outcome"] == "ok")
        .map(|r| serde_json::from_str(r["detail"].as_str().expect("detail")).expect("json"))
        .map(|d: Value| d["message"].as_str().expect("message").to_owned())
        .collect();
    assert_eq!(named, agents);
    // what may have left stays in her list, as withdrawn
    let gone = texts(&|k| withdrawn.contains(&(k, true)));
    assert_eq!(hers, gone, "Alice");
    drop(d);
    let bobs = texts(&|k| k % 8 == 7);
    assert_eq!(a.bobs(), bobs, "Bob");
    report(&format!(
        "ON3 inimd killed {} times while it sent (a call takes about {} ms): {} calls \
         without an answer, {stored} of these texts were stored; at both ends each text is \
         there once",
        kills.done,
        kills.took.as_millis(),
        kills.unanswered
    ));
}

/// ON8: inimd is killed while it takes back a text that has not left.
/// Whatever it got to, the key of the text sends nothing any more, and Bob
/// gets none of them.
#[test]
fn on8_killed_while_taking_back() {
    let mut a = Alice::new(681);
    let send = |k: u32| json!({"to": a.bob, "text": format!("t{k:03}"), "idempotency_key": format!("k{k}")});
    let back = |id: &Value| json!({"conv": a.bob, "app_event_id": id});
    let mut d = a.inimd();
    let mut want = a.pile(&d);
    let took: Vec<Duration> = (1_000..1_007)
        .map(|k| {
            let mut o = d.owner();
            let s = o.ok("send_message", send(k));
            let began = Instant::now();
            assert_eq!(
                o.ok("messages.withdraw", back(&s["app_event_id"]))["gone"],
                true
            );
            began.elapsed()
        })
        .collect();
    let mut kills = Kills::new(took);
    let mut gone = 0;
    while let Some(after) = kills.next() {
        let k = kills.done;
        let id = d.owner().ok("send_message", send(k))["app_event_id"].clone();
        let first = d.killed(None, "messages.withdraw", &back(&id), after);
        d = a.inimd();
        let mut o = d.owner();
        let r = o.ok("send_message", send(k));
        assert_eq!((&r["app_event_id"], &r["repeated"]), (&id, &json!(true)));
        let state = r["state"].as_str().expect("state");
        match &first {
            Some(f) => assert_eq!((&f["gone"], state), (&json!(true), "withdrawn")),
            None => gone += u32::from(state == "withdrawn"),
        }
        kills.was(first.is_some());
        if state != "withdrawn" {
            assert_eq!(state, "queued");
            let w = o.ok("messages.withdraw", back(&id));
            assert_eq!(w["gone"], true, "{w}");
        }
        let w = o.call("messages.withdraw", back(&id));
        assert_eq!(w["error"]["data"]["code"], "not_found", "{w}");
    }
    d.owner().ok("send_message", send(2_000));
    drop(d);
    want.push("t2000".to_owned());
    assert_eq!(a.bobs(), want);
    report(&format!(
        "ON8 inimd killed {} times while it took a text back (a call takes about {} ms): \
         {} calls without an answer, {gone} of these texts were gone; none was sent",
        kills.done,
        kills.took.as_millis(),
        kills.unanswered
    ));
}

/// ON12: `inim send` with a key and without, `inim messages --ids`,
/// `inim withdraw`.
#[test]
fn on12_cli() {
    let mut a = Alice::new(121);
    // one that left for Bob, who was away
    let left = a.left("on its way");
    let d = a.inimd();
    let (dir, bob) = (a.paths.dir.as_path(), a.bob.as_str());
    let ok = |args: &[&str]| said(inim(dir, args), 0);
    let send = ["send", "--to", bob, "--text", "hello"];
    let keyed = [&send[..], &["--idempotency-key", "k 1"]].concat();
    let id = |s: &str| s.split(' ').next().expect("id").to_owned();
    let (one, two) = (ok(&send), ok(&send));
    assert!(one.ends_with("(queued)") && two.ends_with("(queued)"));
    assert_ne!(id(&one), id(&two), "two commands are two messages");
    let (three, again) = (ok(&keyed), ok(&keyed));
    assert!(three.ends_with("(queued)"), "{three}");
    assert_eq!(id(&again), id(&three));
    assert!(again.contains(" (sent before, "), "{again}");
    let json: Value =
        serde_json::from_str(&ok(&[&keyed[..], &["--format", "json"]].concat())).expect("json");
    assert_eq!(
        (&json["app_event_id"], &json["repeated"]),
        (&json!(id(&three)), &json!(true))
    );
    let other = ["send", "--to", &a.conv, "--text", "x"];
    let e = said(inim(dir, &[&other[..], &keyed[5..]].concat()), 1);
    assert!(e.contains("another text"), "{e}");

    let l = ok(&["messages", bob, "--ids"]);
    for m in [&one, &two, &three] {
        assert_eq!(l.matches(&id(m)).count(), 1, "{l}");
    }
    assert!(!ok(&["messages", bob]).contains(&id(&one)));

    // one went out before: nobody can know that he did not get it
    let w = ok(&["withdraw", bob, &left]);
    assert_eq!(w, format!("it goes to nobody any more\nmay have it: {bob}"));
    // there is no router here, so this one never left (P5.5)
    let nobody = "taken back: nobody has it, and nobody will";
    assert_eq!(ok(&["withdraw", bob, &id(&one)]), nobody);
    // nor do these, for they wait
    a.pile(&d);
    for conv in [bob, &a.conv] {
        let late = id(&ok(&send));
        let args = ["withdraw", conv, &late];
        if conv == bob {
            assert_eq!(ok(&args), nobody);
        } else {
            let w = ok(&[&args[..], &["--format", "json"]].concat());
            let w: Value = serde_json::from_str(&w).expect("json");
            assert_eq!(
                (&w["gone"], &w["app_event_id"]),
                (&json!(true), &json!(late))
            );
        }
        let e = said(inim(dir, &args), 1);
        assert!(e.contains("no such message"), "{e}");
        let l = ok(&["messages", bob, "--ids", "--limit", "200"]);
        assert!(!l.contains(&late), "{l}");
    }
}

/// RP9: `inim` says which message a text answers, and reads what was said there
/// from this profile's own copy.
#[test]
fn rp9_cli() {
    let a = Alice::new(122);
    let d = a.inimd();
    let (dir, bob) = (a.paths.dir.as_path(), a.bob.as_str());
    let ok = |args: &[&str]| said(inim(dir, args), 0);
    let id = |s: &str| s.split(' ').next().expect("id").to_owned();
    let one = id(&ok(&["send", "--to", bob, "--text", "at\u{1b}[2J six?"]));
    let two = ok(&["send", "--to", &a.conv, "--text", "yes", "--reply-to", &one]);
    let two = id(&two);
    ok(&["send", "--to", bob, "--text", "good", "--reply-to", &two]);

    let l = ok(&["messages", bob]);
    let lines: Vec<&str> = l.lines().rev().take(5).collect();
    assert_eq!(lines[0], "    answers me: yes");
    assert!(lines[1].ends_with(" me: good"), "{l}");
    assert_eq!(lines[2], "    answers me: at\\u{1b}[2J six?");
    assert!(lines[3].ends_with(" me: yes"), "{l}");
    assert!(!lines[4].contains("answers"), "{l}");
    // the one before is on another page, and is looked up all the same
    let l = ok(&["messages", bob, "--limit", "1"]);
    assert!(l.ends_with("\n    answers me: yes"), "{l}");
    // a program gets what the API says and nothing else
    let args = ["messages", bob, "--limit", "1", "--format", "json"];
    let v: Value = serde_json::from_str(&ok(&args)).expect("json");
    let m = &v["messages"][0];
    assert_eq!(
        (&m["reply_to"], &m["answered"]),
        (&json!(two), &json!(null))
    );

    // to what is not there, and to what is taken back
    let args = ["send", "--to", bob, "--text", "x", "--reply-to"];
    let e = said(inim(dir, &[&args[..], &["ab"]].concat()), 1);
    assert!(e.contains("64 hex digits"), "{e}");
    let none = "ab".repeat(32);
    let e = said(inim(dir, &[&args[..], &[&none[..]]].concat()), 1);
    assert!(e.contains("no_such_message"), "{e}");
    ok(&["withdraw", bob, &two]);
    let l = ok(&["messages", bob]);
    let gone = format!("\n    answers a message that cannot be shown: {two}");
    assert!(l.ends_with(&gone), "{l}");

    // who is asked for a yes sees it too
    let file = a.tmp.path().join("helper.token");
    let token = file.to_str().expect("path");
    ok(&[
        "--token-file",
        token,
        "agents",
        "create",
        "helper",
        "--ask-send",
        bob,
    ]);
    let args = ["--token-file", token, "send", "--to", bob, "--text", "I do"];
    ok(&[&args[..], &["--reply-to", &one]].concat());
    let l = ok(&["approvals", "list"]);
    assert_eq!(
        l.lines().nth(1),
        Some("    answers me: at\\u{1b}[2J six?"),
        "{l}"
    );
    assert_eq!(l.lines().nth(2), Some("    text: I do"), "{l}");
    // the agent may not read there: it knows the id alone
    let l = ok(&["--token-file", token, "approvals", "show", "call:1"]);
    let its = format!("    answers a message that cannot be shown: {one}");
    assert_eq!(l.lines().nth(1), Some(&its[..]), "{l}");
    d.shutdown();
}

/// ON12: `inim send` names the key it used when the text may have gone, and
/// only then.
#[test]
fn on12_no_answer() {
    let t = tempfile::tempdir().expect("tmp");
    let dir = t.path().join("p");
    inim_core::profile::ensure_private_dir(&dir).expect("dir");
    let paths = ProfilePaths::new(&dir);
    inim_ipc::write_token(&paths.token()).expect("token");
    let l = UnixListener::bind(paths.socket()).expect("socket");
    // an inimd that answers a text with this error, or dies when it has it
    let errors = [None, Some("node_failed"), Some("storage"), Some("refused")];
    let inimd = std::thread::spawn(move || {
        errors.map(|error| {
            let (s, _) = l.accept().expect("accept");
            let mut r = BufReader::new(s);
            let mut next = |answer: Option<Value>| {
                let mut q = String::new();
                r.read_line(&mut q).expect("read");
                let q: Value = serde_json::from_str(&q).expect("json");
                if let Some(mut a) = answer {
                    a["jsonrpc"] = json!("2.0");
                    a["id"] = q["id"].clone();
                    writeln!(r.get_mut(), "{a}").expect("write");
                }
                q
            };
            next(Some(json!({"result": {}})));
            let e = |c| json!({"error": {"code": 1, "message": c, "data": {"code": c}}});
            next(error.map(e))
        })
    });
    let said: Vec<String> = errors
        .iter()
        .map(|_| said(inim(&dir, &["send", "--to", "x", "--text", "hello"]), 1))
        .collect();
    let asked = inimd.join().expect("asked");
    for ((error, said), q) in errors.iter().zip(said).zip(asked) {
        let key = q["params"]["idempotency_key"].as_str().expect("key");
        assert_eq!(key.len(), 32);
        assert_eq!(
            said.contains(&format!("--idempotency-key {key}")),
            *error != Some("refused"),
            "{error:?}: {said}"
        );
        assert!(said.contains(error.unwrap_or("closed the connection")));
    }
}

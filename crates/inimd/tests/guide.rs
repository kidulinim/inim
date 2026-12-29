//! Rows SF20 and MC13 of docs/plans/p6-test-matrix.md: the examples of
//! docs/agent-guide.md do what it says.

mod alice;
#[path = "../../inim-mcp/tests/client/mod.rs"]
mod client;
mod programs;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::alice::*;
use crate::client::Mcp;
use crate::programs::{Unit, blocks, ours, path};

/// What the guide writes as `7a31…`, and what it is here.
type Names = BTreeMap<String, String>;

/// A call of the guide with the names there are here.
fn here(v: &Value, names: &Names) -> Value {
    match v {
        Value::String(s) if s.ends_with('…') => {
            json!(names.get(s).expect("a name that was read"))
        }
        Value::Array(l) => l.iter().map(|v| here(v, names)).collect(),
        Value::Object(o) => {
            let all = o.iter().map(|(k, v)| (k.clone(), here(v, names)));
            Value::Object(all.collect())
        }
        v => v.clone(),
    }
}

/// Whether `is` looks as the guide shows it: `"…"` stands for anything,
/// `"7a31…"` for one name all along, a number for any, and `"…": "…"` for
/// fields that are left out.
fn like(shown: &Value, is: &Value, names: &mut Names, at: &str) {
    match (shown, is) {
        (Value::String(s), _) if s == "…" => {}
        (Value::String(s), Value::String(is)) if s.ends_with('…') => {
            let before = names.entry(s.clone()).or_insert_with(|| is.clone());
            assert_eq!(before, is, "{at}: {s}");
        }
        (Value::Number(_), Value::Number(_)) => {}
        (Value::Array(l), Value::Array(_)) if *l == [json!("…")] => {}
        (Value::Array(l), Value::Array(is)) => {
            assert_eq!(l.len(), is.len(), "{at}: {is:?}");
            for (k, (shown, is)) in l.iter().zip(is).enumerate() {
                like(shown, is, names, &format!("{at}[{k}]"));
            }
        }
        (Value::Object(o), Value::Object(is)) => {
            for (k, shown) in o.iter().filter(|(k, _)| *k != "…") {
                let is = is.get(k).unwrap_or_else(|| panic!("{at}: no {k}"));
                like(shown, is, names, &format!("{at}.{k}"));
            }
            for k in is.keys() {
                let known = o.contains_key(k) || o.contains_key("…");
                assert!(known, "{at}: the guide does not show {k}");
            }
        }
        _ => assert_eq!(shown, is, "{at}"),
    }
}

/// A new file with an agent's token.
fn token_file(a: &Alice, d: &Daemon, name: &str, rights: &[&str]) -> PathBuf {
    let path = a.tmp.path().join(format!("{name}.token"));
    let file = path.to_str().expect("path");
    let args = [&["agents", "create", name], rights, &["--token-file", file]].concat();
    said(inim(&a.paths.dir, &args), 0);
    assert!(d.log().contains("inimd ready"));
    path
}

/// The examples call by call, over one `inim agent`.
#[test]
fn sf20_the_calls() {
    let a = Alice::new(941);
    let d = a.inimd();
    d.owner()
        .ok("send_message", json!({"to": a.bob, "text": "before"}));
    let token = token_file(&a, &d, "helper", &["--read", "all", "--send", "all"]);
    let mut agent = inim_with(
        &a.paths.dir,
        &["agent", "--token-file", token.to_str().expect("path")],
    )
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .spawn()
    .expect("inim agent");
    let mut to = agent.stdin.take().expect("stdin");
    let mut from = BufReader::new(agent.stdout.take().expect("stdout")).lines();
    let mut names = Names::from([("npub1bob…".to_owned(), a.bob.clone())]);
    let mut n = 0;
    for block in blocks("jsonl") {
        let mut lines = block.lines();
        while let (Some(call), Some(answer)) = (lines.next(), lines.next()) {
            let read = |l: &str, mark: &str| -> Value {
                let l = l.strip_prefix(mark).unwrap_or_else(|| panic!("{l}"));
                serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}"))
            };
            let call = here(&read(call, "→ "), &names);
            writeln!(to, "{call}").expect("write");
            let is = from.next().expect("an answer").expect("read");
            let is: Value = serde_json::from_str(&is).expect("json");
            let shown = read(answer, "← ");
            like(&shown, &is, &mut names, &format!("{}", call["method"]));
            n += 1;
        }
    }
    assert!(n >= 9, "{n} calls");
    drop(to);
    assert!(agent.wait().expect("wait").success());
    d.shutdown();
}

/// Whatever goes wrong, no inimd is left behind.
struct Stop<'a>(&'a dyn Fn());

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0();
    }
}

/// The commands, by a shell that stops at the first that fails: a profile for
/// an agent on its own, and one more agent in it.
#[test]
fn sf20_the_commands() {
    let t = tempfile::tempdir().expect("tmp");
    let sh = |script: &str| {
        let mut c = Command::new("sh");
        c.args(["-e", "-c", script])
            .current_dir(t.path())
            .env_clear()
            .env("PATH", path())
            .env("HOME", t.path())
            .stdin(Stdio::null());
        c.output().expect("sh")
    };
    let stop = || drop(sh("inim daemon stop"));
    let _stop = Stop(&stop);
    let run = |script: &str| said(sh(script), 0);
    let [begin, _mcp, alone] = &blocks("sh")[..] else {
        panic!("three scripts");
    };
    run(alone);
    run(begin);
    let l = run("inim agents list");
    for says in [
        "  me  ",
        "  helper  ",
        "send              all",
        "approvals.resolve",
    ] {
        assert!(l.contains(says), "{says}: {l}");
    }
    let info = r#"echo '{"jsonrpc": "2.0", "id": 1, "method": "info"}' | inim agent --token-file "#;
    for (file, name) in [("me.token", "me"), ("helper.token", "helper")] {
        let v: Value = serde_json::from_str(&run(&format!("{info}{file}"))).expect("json");
        assert_eq!(v["result"]["agent"]["name"], name);
    }
}

/// The units: systemd has nothing against them, and they say what the rows of
/// an agent alone do in its place (`e2e_agent.rs`).
#[test]
fn sf20_the_units() {
    let units = Unit::all();
    let names: Vec<&str> = units.iter().map(|u| u.name.as_str()).collect();
    assert_eq!(names, ["inimd.service", "bot.service"]);
    let t = tempfile::tempdir().expect("tmp");
    let mut check = Command::new("systemd-analyze");
    check.args(["verify", "--man=no", "--recursive-errors=no"]);
    for u in &units {
        let again = ["Restart", "RestartSec", "StartLimitIntervalSec"].map(|k| u.says(k));
        assert_eq!(again, [Some("always"), Some("1"), Some("0")], "{}", u.name);
        // the program has to be there, or systemd says so
        let text = u.text.replace("/usr/local/bin/inimd", &ours("inimd"));
        let file = t.path().join(&u.name);
        std::fs::write(&file, text).expect("write");
        check.arg(file);
    }
    assert_eq!(units[0].says("KillMode"), Some("mixed"));
    // inimd knows every option before it, or it would not come so far
    let line = units[0].line(&[]);
    let mut help = Command::new(ours("inimd"));
    said(
        help.args(&line[1..]).arg("--help").output().expect("inimd"),
        0,
    );
    match check.output() {
        // not every machine has it; CI does
        Err(_) if std::env::var_os("CI").is_none() => println!("no systemd-analyze"),
        o => {
            let o = o.expect("systemd-analyze");
            // it may have something to say of other units of this machine
            let said = String::from_utf8_lossy(&o.stderr);
            assert!(!names.iter().any(|n| said.contains(n)), "{said}");
            assert!(o.status.success(), "{said}");
        }
    }
}

/// The program, as whoever copies it runs it.
struct Bot {
    child: Child,
}

impl Bot {
    fn new(a: &Alice, token: &Path, state: &Path) -> Bot {
        let program = a.tmp.path().join("bot.py");
        std::fs::write(&program, &blocks("python")[0]).expect("write");
        let child = Command::new("python3")
            .arg(&program)
            .args([token, state])
            .env("PATH", path())
            .env("INIM_PROFILE", &a.paths.dir)
            .stdin(Stdio::null())
            .spawn()
            .expect("python3");
        Bot { child }
    }

    fn dies(&mut self) {
        self.child.kill().expect("kill");
        self.child.wait().expect("wait");
    }
}

impl Drop for Bot {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The program: every text from Bob gets one answer, also when the program
/// and inimd are killed in the middle, and it goes on by itself.
#[test]
fn sf20_the_program() {
    let mut a = Alice::new(942);
    let ids = a.hears(&[0, 1, 2].map(|k| format!("text {k}")));

    let d = a.inimd();
    let token = token_file(&a, &d, "bot", &["--read", "all", "--send", "all"]);
    let state = a.tmp.path().join("state");
    // as if it had begun before he wrote
    let end = d.owner().ok("wait_events", json!({"last": 0}));
    let begun = json!({"run": end["run"], "next": end["next"], "places": {}});
    std::fs::write(&state, begun.to_string()).expect("state");
    d.shutdown();
    a.come([&ids[2]]);

    let hers = |d: &Daemon| -> Vec<String> {
        let mut o = d.owner();
        let p = json!({"conv": a.conv, "limit": 200, "service": false});
        let all = o.rows("messages.list", p, "before");
        let mine = all.iter().filter(|m| m["direction"] == "out");
        mine.map(|m| m["text"].as_str().expect("text").to_owned())
            .collect()
    };
    let until = |what: &str, f: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_secs(60);
        while !f() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let mut d = a.inimd();
    let mut bot = Bot::new(&a, &token, &state);
    until("no answer", &|| hers(&d).len() == 3);
    // both die, and what it knew is a while old: it does the last piece again
    bot.dies();
    let old: Value = serde_json::from_slice(&std::fs::read(&state).expect("state")).expect("json");
    let mut older = old.clone();
    older["places"][&a.conv] = json!(1);
    std::fs::write(&state, older.to_string()).expect("state");
    d.child.kill().expect("kill");
    d.child.wait().expect("wait");
    a.come([&ids[0]]);
    let mut bot = Bot::new(&a, &token, &state);
    std::thread::sleep(Duration::from_secs(1));
    // it began without an inimd: it says so by itself when there is one
    let d = a.inimd();
    until("it does not go on", &|| {
        let v = std::fs::read(&state).ok();
        let v: Option<Value> = v.and_then(|v| serde_json::from_slice(&v).ok());
        v.is_some_and(|v| v["next"].as_u64() > old["next"].as_u64())
    });
    let want = ["text 0", "text 1", "text 2"].map(|t| format!("You said: {t}"));
    assert_eq!(hers(&d), want);
    assert!(bot.child.try_wait().expect("bot").is_none(), "it has ended");
    bot.dies();
    // begun anew it answers nothing that was there before
    std::fs::remove_file(&state).expect("state");
    let mut bot = Bot::new(&a, &token, &state);
    until("it does not begin", &|| state.exists());
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(hers(&d).len(), 3);
    bot.dies();
    d.shutdown();
    let mut got = a.bobs();
    got.retain(|t| t.starts_with("You said"));
    assert_eq!(got, want, "Bob has each once");
}

/// MC13: what the guide tells other programs starts a server that has the
/// tools of the token.
#[test]
fn mc13_the_guide() {
    let a = Alice::new(943);
    let d = a.inimd();
    let token = token_file(&a, &d, "helper", &["--read", "all"]);
    // Claude Code, as far as it goes here: it keeps what comes after `--`
    let stub = a.tmp.path().join("claude");
    let kept = a.tmp.path().join("kept");
    let script = format!(
        "#!/bin/sh\n[ \"$1 $2 $3 $4\" = 'mcp add inim --' ] || exit 9\nshift 4\n\
         for a in \"$@\"; do echo \"$a\"; done > '{}'\n",
        kept.to_str().expect("path")
    );
    std::fs::write(&stub, script).expect("stub");
    said(
        Command::new("chmod")
            .arg("755")
            .arg(&stub)
            .output()
            .expect("chmod"),
        0,
    );
    let [_, claude, _] = &blocks("sh")[..] else {
        panic!("three scripts");
    };
    let mut sh = Command::new("sh");
    let dir = a.tmp.path().to_str().expect("path");
    sh.args(["-e", "-c", claude]).current_dir(dir);
    said(
        sh.env("PATH", format!("{dir}:{}", path()))
            .output()
            .expect("sh"),
        0,
    );
    let kept = std::fs::read_to_string(&kept).expect("it was called");
    let kept: Vec<String> = kept.lines().map(str::to_owned).collect();
    assert_eq!(kept.last().expect("a file"), token.to_str().expect("path"));

    let [json] = &blocks("json")[..] else {
        panic!("one file");
    };
    let v: Value = serde_json::from_str(json).expect("json");
    let v = &v["mcpServers"]["inim"];
    let mut listed = vec![v["command"].as_str().expect("command").to_owned()];
    let args = v["args"].as_array().expect("args").iter();
    listed.extend(args.map(|a| a.as_str().expect("text").to_owned()));
    // TOML writes these two as JSON does
    let [toml] = &blocks("toml")[..] else {
        panic!("one file");
    };
    for (name, value) in [("command", &v["command"]), ("args", &v["args"])] {
        let line = toml
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{name} = ")));
        let is: Value = serde_json::from_str(line.expect("a line")).expect("json");
        assert_eq!(is, *value, "{name}");
    }

    listed.pop();
    listed.push(kept.last().expect("a file").clone());
    for run in [kept, listed] {
        let mut c = Command::new(&run[0]);
        c.args(&run[1..])
            .current_dir("/")
            .env_clear()
            .env("PATH", path())
            // where `inim` looks for the profile if nobody says it
            .env("INIM_PROFILE", &a.paths.dir);
        let mut m = Mcp::start(c);
        assert_eq!(m.names().len(), 6);
        assert_eq!(m.ok("inim_info", json!({}))["agent"]["name"], "helper");
    }
    d.shutdown();
}

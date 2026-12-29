//! The programs we give to others, as they run them: the commands, the units
//! and the program of docs/agent-guide.md, `inim`, and `inim-mcp` with a
//! script where a model would be. For the guide's own tests (`guide.rs`), an
//! agent alone over real routers (`e2e_agent.rs`) and on the real network
//! (`real_net.rs`).

// each test file is a crate of its own and uses a part of this
#![allow(dead_code)]

use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value, json};

use crate::client::Mcp;

const GUIDE: &str = include_str!("../../../../docs/agent-guide.md");

/// What stands between "```lang" and "```", block by block.
pub fn blocks(lang: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut lines = GUIDE.lines();
    while let Some(l) = lines.next() {
        if l == format!("```{lang}") {
            let block = lines.by_ref().take_while(|l| *l != "```");
            out.push(block.map(|l| format!("{l}\n")).collect());
        }
    }
    assert!(!out.is_empty(), "no {lang}");
    out
}

/// The directory of `inim` and `inimd`, before all others.
pub fn path() -> String {
    let bin = Path::new(env!("CARGO_BIN_EXE_inimd")).parent();
    let bin = bin.expect("directory").to_str().expect("path");
    format!("{bin}:{}", std::env::var("PATH").unwrap_or_default())
}

/// Where a program of ours is: beside `inimd`.
pub fn ours(name: &str) -> String {
    let p = Path::new(env!("CARGO_BIN_EXE_inimd")).with_file_name(name);
    assert!(p.exists(), "cargo build -p inim-cli -p inim-mcp");
    p.display().to_string()
}

/// A unit of the guide.
pub struct Unit {
    /// `<name>.service`.
    pub name: String,
    pub text: String,
}

impl Unit {
    pub fn all() -> Vec<Unit> {
        let unit = |text: String| {
            let place = text.lines().next().expect("a line");
            let name = place.strip_prefix("# /etc/systemd/system/");
            let name = name.expect("where it belongs").to_owned();
            Unit { name, text }
        };
        blocks("ini").into_iter().map(unit).collect()
    }

    pub fn named(name: &str) -> Unit {
        let its = Unit::all().into_iter().find(|u| u.name == name);
        its.unwrap_or_else(|| panic!("the guide has no {name}"))
    }

    /// Its line `key=…`, if there is one.
    pub fn says(&self, key: &str) -> Option<&str> {
        let value = |l: &'_ str| l.strip_prefix(key).is_some_and(|l| l.starts_with('='));
        let l = self.text.lines().find(|l| value(l))?;
        Some(&l[key.len() + 1..])
    }

    /// Its command line; `here`: what this machine has in place of a word.
    pub fn line(&self, here: &[(&str, &str)]) -> Vec<String> {
        let line = self.says("ExecStart").expect("a command line");
        for (word, _) in here {
            assert!(line.split(' ').any(|w| w == *word), "{}: {word}", self.name);
        }
        let there = |w| here.iter().find(|(word, _)| *word == w);
        line.split(' ')
            .map(|w| there(w).map_or(w, |(_, is)| is).to_owned())
            .collect()
    }
}

/// Runs programs under a tracer: `cmd` is its command line without the output
/// file, which is `<dir>/<home>.<program>.<run>.strace`.
#[derive(Clone)]
pub struct Tracing {
    pub cmd: Vec<String>,
    pub dir: PathBuf,
}

/// Somebody's home directory. What is begun here knows nothing else of this
/// machine's user.
#[derive(Clone)]
pub struct Home {
    pub name: &'static str,
    pub dir: PathBuf,
    pub tracing: Option<Tracing>,
}

impl Home {
    pub fn new(base: &Path, name: &'static str, tracing: Option<Tracing>) -> Home {
        let dir = base.join(name);
        std::fs::create_dir_all(&dir).expect("home");
        Home { name, dir, tracing }
    }

    /// Where the programs look for the profile if nobody says it.
    pub fn profile(&self) -> PathBuf {
        self.dir.join(".local/share/inim/profiles/default")
    }

    /// The token in a file here.
    pub fn token(&self, file: &str) -> String {
        let t = std::fs::read_to_string(self.dir.join(file));
        t.expect("a file with a token").trim().to_owned()
    }

    fn at_home(&self, mut c: Command) -> Command {
        c.current_dir(&self.dir)
            .env_clear()
            .env("PATH", path())
            .env("HOME", &self.dir);
        c
    }

    /// A shell that stops at the first command that fails: what it said.
    #[track_caller]
    pub fn sh(&self, script: &str) -> String {
        let mut c = Command::new("sh");
        c.args(["-e", "-c", script]).stdin(Stdio::null());
        let o = self.at_home(c).output().expect("sh");
        let said = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{}: {said}", self.name);
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    /// A command line, under the tracer if there is one.
    fn command(&self, line: &[String], run: &str) -> Command {
        let Some(t) = &self.tracing else {
            let mut c = Command::new(&line[0]);
            c.args(&line[1..]);
            return self.at_home(c);
        };
        let file = t.dir.join(format!("{}.{run}.strace", self.name));
        let mut c = Command::new(&t.cmd[0]);
        c.args(&t.cmd[1..])
            // what starts the tracer as root may drop these
            .arg("-E")
            .arg(format!("PATH={}", path()))
            .arg("-E")
            .arg(format!("HOME={}", self.dir.display()))
            .arg("-o")
            .arg(file)
            .arg("--")
            .args(line);
        self.at_home(c)
    }
}

// ---- processes -----------------------------------------------------------------

/// The processes below `root`, the nearest first, with the names the system
/// has for them (15 bytes of one); those that are over are none.
pub fn below(root: u32) -> Vec<(u32, String)> {
    let mut all = Vec::new();
    for d in std::fs::read_dir("/proc").expect("/proc").flatten() {
        let Some(pid) = d.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        // "pid (name) state parent …", and a name may hold anything
        let stat = std::fs::read(d.path().join("stat")).unwrap_or_default();
        let stat = String::from_utf8_lossy(&stat);
        let Some((begin, rest)) = stat.rsplit_once(") ") else {
            continue;
        };
        let mut rest = rest.split(' ');
        let over = matches!(rest.next(), None | Some("Z" | "X"));
        let parent = rest.next().and_then(|p| p.parse::<u32>().ok());
        if let (false, Some(parent), Some((_, name))) = (over, parent, begin.split_once('(')) {
            all.push((parent, pid, name.to_owned()));
        }
    }
    let mut found: Vec<(u32, String)> = Vec::new();
    let mut level = vec![root];
    while !level.is_empty() {
        let next = all.iter().filter(|(parent, _, _)| level.contains(parent));
        let next: Vec<(u32, String)> = next.map(|(_, pid, name)| (*pid, name.clone())).collect();
        level = next.iter().map(|(pid, _)| *pid).collect();
        found.extend(next);
    }
    found
}

/// The nearest process below `root` that runs the program `name`.
pub fn the(name: &str, root: u32) -> Option<u32> {
    let name = &name[..name.len().min(15)];
    let all = below(root);
    all.iter().find(|(_, n)| n == name).map(|(pid, _)| *pid)
}

fn signal(pid: u32, s: Signal) {
    if let Some(p) = Pid::from_raw(pid as i32) {
        // it may be over
        let _ = kill_process(p, s);
    }
}

/// `0`, or how else it ended.
pub fn how(s: Option<ExitStatus>) -> String {
    match s.map(|s| (s.code(), s.signal())) {
        None => "not at all".into(),
        Some((Some(code), _)) => code.to_string(),
        Some((None, s)) => format!("signal {}", s.unwrap_or(0)),
    }
}

// ---- a service -----------------------------------------------------------------

/// What systemd does for a unit: it starts the command line, and the same
/// again when that is over.
pub struct Service {
    home: Home,
    name: String,
    line: Vec<String>,
    /// `KillMode=mixed`: only the process itself is told to end.
    mixed: bool,
    log: PathBuf,
    /// Those of all starts, or their tracers.
    children: Vec<Child>,
}

impl Service {
    /// `more`: what this machine has behind the command line; `log`: for
    /// whatever it writes, over all starts.
    pub fn start(
        home: &Home,
        unit: &Unit,
        here: &[(&str, &str)],
        more: &[String],
        log: &Path,
    ) -> Service {
        let mut s = Service {
            home: home.clone(),
            name: unit.name.trim_end_matches(".service").to_owned(),
            line: [unit.line(here), more.to_vec()].concat(),
            mixed: unit.says("KillMode") == Some("mixed"),
            log: log.to_owned(),
            children: Vec::new(),
        };
        s.again();
        s
    }

    /// Starts it, the first time and every other.
    pub fn again(&mut self) {
        let mut log = std::fs::OpenOptions::new();
        let log = log.create(true).append(true).mode(0o600).open(&self.log);
        let log = log.expect("log");
        let run = format!("{}.{}", self.name, self.starts() + 1);
        let mut c = self.home.command(&self.line, &run);
        c.stdin(Stdio::null())
            .stdout(log.try_clone().expect("dup"))
            .stderr(log);
        self.children.push(c.spawn().expect("spawn"));
    }

    pub fn starts(&self) -> usize {
        self.children.len()
    }

    pub fn log(&self) -> &Path {
        &self.log
    }

    pub fn said(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// The process itself, never its tracer.
    pub fn pid(&self) -> Option<u32> {
        let child = self.children.last()?.id();
        if self.home.tracing.is_none() {
            return Some(child);
        }
        let program = Path::new(&self.line[0]).file_name()?;
        the(program.to_str()?, child)
    }

    fn over(&mut self) -> Option<ExitStatus> {
        self.children.last_mut()?.try_wait().ok()?
    }

    /// Whether it runs: nobody but the test ends one.
    pub fn runs(&mut self) -> bool {
        self.over().is_none()
    }

    /// Ends it as systemd does, and says how it ended.
    pub fn stop(&mut self, secs: u64) -> Option<ExitStatus> {
        if let Some(pid) = self.pid() {
            let others = if self.mixed { Vec::new() } else { below(pid) };
            signal(pid, Signal::TERM);
            others.iter().for_each(|(p, _)| signal(*p, Signal::TERM));
        }
        let end = Instant::now() + Duration::from_secs(secs);
        while self.runs() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.over()
    }

    /// Whether nothing of all its starts is left.
    pub fn all_over(&mut self) -> bool {
        let mut all = self.children.iter_mut();
        all.all(|c| matches!(c.try_wait(), Ok(Some(_))))
    }
}

impl Drop for Service {
    /// After a failed row. It waits for nothing without end: a tracer that is
    /// root's cannot be killed from here, only what it follows.
    fn drop(&mut self) {
        if self.runs() && self.stop(30).is_none() {
            if let Some(pid) = self.pid() {
                signal(pid, Signal::KILL);
            }
            if let Some(c) = self.children.last_mut() {
                let _ = c.kill();
            }
        }
    }
}

// ---- a shell -------------------------------------------------------------------

/// An agent whose program is a shell: `inim --token-file …`, command by
/// command.
pub struct Shell {
    home: Home,
    token: &'static str,
    runs: u32,
    /// Its place in the log of events, and all it has heard.
    at: Value,
    pub heard: Vec<Value>,
    /// What its commands wrote to standard error.
    pub stderr: String,
}

impl Shell {
    /// From now on it hears of everything.
    pub fn new(home: &Home, token: &'static str) -> Shell {
        let mut s = Shell {
            home: home.clone(),
            token,
            runs: 0,
            at: Value::Null,
            heard: Vec::new(),
            stderr: String::new(),
        };
        s.at = s.ok(&["events", "--last", "0"]);
        s
    }

    /// What a command answers, or its error.
    pub fn run(&mut self, args: &[&str]) -> Result<Value, Value> {
        self.runs += 1;
        let inim = ours("inim");
        let line = [&inim, "--token-file", self.token, "--format", "json"];
        let line: Vec<String> = line.iter().chain(args).map(|a| (*a).to_owned()).collect();
        let run = format!("{}.{}", self.token, self.runs);
        let mut c = self.home.command(&line, &run);
        let o = c.stdin(Stdio::null()).output().expect("inim");
        self.stderr += &String::from_utf8_lossy(&o.stderr);
        let v: Value = serde_json::from_slice(&o.stdout).unwrap_or(Value::Null);
        if o.status.success() {
            Ok(v)
        } else {
            Err(v["error"].clone())
        }
    }

    #[track_caller]
    pub fn ok(&mut self, args: &[&str]) -> Value {
        let r = self.run(args);
        r.unwrap_or_else(|e| panic!("{}: inim {args:?}: {e}", self.home.name))
    }

    /// What happened since it last asked; waits for something, `secs` at most.
    #[track_caller]
    pub fn news(&mut self, secs: u64) -> Vec<Value> {
        let (since, wait) = (self.at["next"].to_string(), secs.to_string());
        let run = self.at["run"].as_str().expect("run").to_owned();
        let v = self.ok(&["events", "--since", &since, "--run", &run, "--wait", &wait]);
        assert!(v["reset"] == false && v["gap"] == false, "{v}");
        let news = v["events"].as_array().expect("events").clone();
        self.at = v;
        self.heard.extend_from_slice(&news);
        news
    }

    /// Waits for an event, `secs` at most.
    #[track_caller]
    pub fn hears(&mut self, secs: u64, is: impl Fn(&Value) -> bool) -> Option<Value> {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            let left = end.saturating_duration_since(Instant::now()).as_secs();
            if let Some(e) = self.news(left.min(30)).into_iter().find(&is) {
                return Some(e);
            }
            if left == 0 {
                return None;
            }
        }
    }
}

// ---- a model -------------------------------------------------------------------

/// Stands where a model would be, which costs money and is another one every
/// day. It does what the instructions of `inim-mcp` say, and starts the server
/// again when that has ended, as programs with a model do.
pub struct Model {
    home: Home,
    token: &'static str,
    mcp: Option<Mcp>,
    pub starts: u32,
    /// Calls made again: there was no answer, or one that said to come back.
    pub again: u32,
    /// Texts that had gone before when they were sent again.
    pub repeated: u32,
    /// Answers it did not expect.
    pub errors: Vec<Value>,
    /// What the servers wrote to standard error.
    pub stderr: String,
    /// Its place in the log of events.
    at: Value,
    /// The conversation it is in, and its place there.
    conv: String,
    place: u64,
    pub sent: Vec<(String, Instant)>,
    /// What others wrote, as it read it.
    pub read: Vec<(String, Instant)>,
    /// When it gives up.
    pub until: Instant,
}

/// How long such a program waits before it starts its server again.
const PAUSE: Duration = Duration::from_secs(1);

impl Model {
    pub fn new(home: &Home, token: &'static str, until: Instant) -> Model {
        let mut m = Model {
            home: home.clone(),
            token,
            mcp: None,
            starts: 0,
            again: 0,
            repeated: 0,
            errors: Vec::new(),
            stderr: String::new(),
            at: Value::Null,
            conv: String::new(),
            place: 0,
            sent: Vec::new(),
            read: Vec::new(),
            until,
        };
        m.begin();
        m
    }

    fn begin(&mut self) {
        self.starts += 1;
        let token = self.home.dir.join(self.token).display().to_string();
        let line = [ours("inim-mcp"), "--token-file".into(), token];
        let c = self.home.command(&line, &format!("mcp.{}", self.starts));
        self.mcp = Some(Mcp::start(c));
    }

    /// Ends the server: its status.
    pub fn end(&mut self) -> Option<i32> {
        let ended = self.mcp.take()?.end();
        self.stderr += &ended.stderr;
        ended.status
    }

    /// The answer of a tool. Without one, or when it says when to come back,
    /// the same call is made again.
    pub fn call(&mut self, tool: &str, args: Value) -> Result<Value, Value> {
        loop {
            if self.mcp.is_none() {
                std::thread::sleep(PAUSE);
                self.begin();
            }
            let answer = self.mcp.as_mut().and_then(|m| m.try_tool(tool, &args));
            let pause = match answer {
                Some((false, v)) => return Ok(v),
                Some((true, v)) => {
                    let e = &v["error"];
                    match e["retry_after_s"].as_u64() {
                        Some(s) if Instant::now() < self.until => Duration::from_secs(s),
                        _ => return Err(e.clone()),
                    }
                }
                None => {
                    self.end();
                    if Instant::now() > self.until {
                        return Err(json!({"code": "no_answer"}));
                    }
                    Duration::ZERO
                }
            };
            self.again += 1;
            std::thread::sleep(pause);
        }
    }

    /// The same, of a call that nothing speaks against.
    fn ok(&mut self, tool: &str, args: Value) -> Option<Value> {
        let r = self.call(tool, args);
        r.map_err(|e| {
            self.errors.push(json!({ tool: e }));
            // whatever it is, not at once again
            std::thread::sleep(PAUSE);
        })
        .ok()
    }

    /// Uses an invitation and waits until it has a conversation with whoever
    /// made it: that npub and the conversation.
    pub fn accepts(&mut self, uri: &str, name: &str) -> Option<(String, String)> {
        self.at = self.ok("inim_wait_events", json!({}))?;
        let asked = self.ok("inim_invite_accept", json!({"uri": uri, "name": name}))?;
        let who = asked["inviter"].as_str()?.to_owned();
        let there = |e: &Value| e["type"] == "enrollment.established" && e["npub"] == who.as_str();
        while !self.news(self.until).iter().any(there) {
            if Instant::now() > self.until {
                return None;
            }
        }
        let all = self.ok("inim_contacts", json!({}))?;
        let its = inim_ipc::list_of(&all).iter().find(|c| c["npub"] == who)?;
        self.conv = its["conversation"].as_str()?.to_owned();
        Some((who, self.conv.clone()))
    }

    /// What happened after its place in the log; waits for something, until
    /// `end` at most.
    fn news(&mut self, end: Instant) -> Vec<Value> {
        let left = end.saturating_duration_since(Instant::now());
        let ms = left.min(Duration::from_secs(25)).as_millis() as u64;
        let (since, run) = (&self.at["next"], &self.at["run"]);
        let args = json!({"since": since, "run": run, "timeout_ms": ms});
        let Some(v) = self.ok("inim_wait_events", args) else {
            return Vec::new();
        };
        let mut news = v["events"].as_array().expect("events").clone();
        if v["reset"] == true || v["gap"] == true {
            news.push(json!({"type": "resync"}));
        }
        self.at = v;
        news
    }

    /// Waits until somebody writes in its conversation, until `end` at most,
    /// and reads it.
    pub fn listens(&mut self, end: Instant) {
        while Instant::now() < end {
            let news = self.news(end);
            let its = |e: &Value| {
                e["type"] == "message" && e["group"] == *self.conv || e["type"] == "resync"
            };
            if news.iter().any(its) {
                return self.reads();
            }
        }
    }

    /// Reads its conversation on.
    fn reads(&mut self) {
        loop {
            let args = json!({"conv": self.conv, "after": self.place});
            let Some(page) = self.ok("inim_read", args) else {
                return;
            };
            for m in inim_ipc::list_of(&page) {
                self.place = m["place"].as_u64().expect("place");
                let theirs = m["direction"] == "in";
                assert_eq!(m["untrusted"], theirs, "whose it is: {m}");
                if let (true, Some(text)) = (theirs, m["text"].as_str()) {
                    self.read.push((text.to_owned(), Instant::now()));
                }
            }
            if page["next"].is_null() {
                return;
            }
        }
    }

    /// Sends a text, under a key that is its own.
    pub fn sends(&mut self, to: &str, text: &str) {
        self.sent.push((text.to_owned(), Instant::now()));
        let args = json!({"to": to, "text": text, "idempotency_key": text});
        if let Some(v) = self.ok("inim_send", args) {
            self.repeated += u32::from(v["repeated"] == true);
        }
    }

    pub fn has_read(&self, text: &str) -> bool {
        self.read.iter().any(|(t, _)| t == text)
    }

    /// Listens until it has read `text`, until `end` at most.
    pub fn hears(&mut self, text: &str, end: Instant) -> bool {
        while !self.has_read(text) && Instant::now() < end {
            self.listens(end);
        }
        self.has_read(text)
    }

    /// How long after a text it read `answer`.
    pub fn took(&self, text: &str, answer: &str) -> Option<Duration> {
        let at =
            |l: &[(String, Instant)], t: &str| l.iter().find(|(x, _)| x == t).map(|(_, at)| *at);
        Some(at(&self.read, answer)?.duration_since(at(&self.sent, text)?))
    }
}

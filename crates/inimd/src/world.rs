//! For the tests of this crate: Alice's inimd and those of other people,
//! their nodes on a simulated network. A call takes the way it takes in
//! inimd, from the node's thread on.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use inim_core::agents::{AgentId, NewAgent};
use inim_core::keystore::read_kek_file;
use inim_core::profile::ensure_private_dir;
use inim_core::{Core, CoreConfig, InitRequest, InitUnlock, Key32, ProfilePaths, UnlockSecret};
use inim_core::{audit, events as kept};
use inim_ipc::RpcError;
use inim_ipc::agents::{CAPABILITIES, Form, GiveCapability};
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::host::Host;
use inim_node::NodeEvent;
use inim_node::profile::INIM_APP_KIND;
use inim_node::sim::{SimNet, key_of};
use inim_wire::contact::{D_TAG_CARD_UPDATE, b64url_encode};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::agent_gate::{Gate, TRANSIT, for_owner};
use crate::agents::{Found, make_rights, named};
use crate::events::{self, whole};
use crate::node_api::npub_str;
use crate::server::Daemon;

pub type Answer = Result<Value, RpcError>;

pub const MIN: u64 = 60_000;
pub const HOUR: u64 = 60 * MIN;

pub const DENIED: &str = "permission_denied";

/// Prints a line and, when `INIM_P3_REPORT` names a file, appends it there
/// (CI keeps it as evidence: check C8 of `crates/ci/core-evidence.sh`).
pub fn report(line: &str) {
    use std::io::Write;
    println!("{line}");
    if let Some(path) = std::env::var_os("INIM_P3_REPORT") {
        let mut f = std::fs::OpenOptions::new();
        let f = f.create(true).append(true).open(path);
        writeln!(f.expect("report file"), "{line}").expect("write the report");
    }
}

pub fn raw(p: &Value) -> Box<RawValue> {
    RawValue::from_string(p.to_string()).expect("raw")
}

/// Code and `needs` of a refusal.
pub fn refusal(r: &Answer) -> (&str, Option<&str>) {
    let e = r.as_ref().expect_err("refused");
    let d = e.data.as_ref().expect("data");
    (&d.code, d.needs.as_deref().or(d.reason.as_deref()))
}

/// The bytes a caller gets.
pub fn line(r: Answer) -> Vec<u8> {
    inim_ipc::response_line(&raw(&json!(1)), r)
}

/// The answer, if it is what the schema says.
pub fn as_described(method: &str, r: Answer) -> Answer {
    if let Err(why) = inim_ipc::schema::check(method, &r) {
        panic!("not as described: {why}");
    }
    r
}

/// The rows of a list, which has to be whole.
pub fn rows(answer: &Value) -> &Vec<Value> {
    let o = answer.as_object().expect("a page");
    assert!(o["next"].is_null(), "there is more: {}", o["next"]);
    let mut lists = o.values().filter_map(Value::as_array);
    let list = lists.next().expect("a list");
    assert!(lists.next().is_none(), "one list");
    list
}

/// Numbers that look random and are the same in every run (splitmix64).
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }

    pub fn shuffle<T>(&mut self, l: &mut [T]) {
        for i in (1..l.len()).rev() {
            l.swap(i, self.below(i + 1));
        }
    }
}

type Files = Vec<(OsString, Vec<u8>)>;

/// The files of such a profile and its key.
fn made_once() -> (Files, Key32) {
    let tmp = tempfile::tempdir().expect("tmp");
    let (dir, kek) = (tmp.path().join("p"), tmp.path().join("kek"));
    ensure_private_dir(&dir).expect("dir");
    let paths = ProfilePaths::new(&dir);
    let mut core = Core::open(paths.clone(), CoreConfig::default()).expect("open");
    core.initialize(InitRequest {
        unlock: InitUnlock::KeyFile(kek.clone()),
        lock_timeout_s: None,
    })
    .expect("initialize");
    core.generate_identity().expect("identity");
    let root = core.node_keys().expect("keys").root;
    drop(core);
    let engine = paths.engine_db();
    drop(Host::open_with(&engine, &root, &key_of("nostr/alice"), None, None).expect("engine"));
    let files = std::fs::read_dir(&dir).expect("list").map(|f| {
        let f = f.expect("file");
        (f.file_name(), std::fs::read(f.path()).expect("read"))
    });
    (files.collect(), read_kek_file(&kek).expect("key"))
}

/// A new profile in `dir`, unlocked, with an identity and the database of an
/// engine whose key is Alice's. Making one takes longer than most of what is
/// tested: it is made once in a process, and copied. In a thread that has its
/// random bytes by its name (docs/plans/ci-seeds.md), so that it is the same one
/// whichever test comes first.
pub fn new_profile(dir: &Path) -> Core {
    static MADE: OnceLock<(Files, Key32)> = OnceLock::new();
    let (files, kek) = MADE.get_or_init(|| {
        let named = std::thread::Builder::new().name("once a profile".to_owned());
        let made = named.spawn(made_once).expect("thread");
        made.join().expect("made")
    });
    ensure_private_dir(dir).expect("dir");
    for (name, bytes) in files {
        std::fs::write(dir.join(name), bytes).expect("write");
    }
    let mut core = Core::open(ProfilePaths::new(dir), CoreConfig::default()).expect("open");
    core.unlock(UnlockSecret::Kek(kek.clone())).expect("unlock");
    core
}

/// Alice's inimd, its node on a simulated network with other people's. The
/// node lives in the profile of inimd, as it does when inimd runs it.
pub struct World {
    pub net: SimNet,
    pub d: Arc<Daemon>,
    /// The inimd of the others, once they are asked for something.
    others: BTreeMap<String, Arc<Daemon>>,
    /// The fields all answers so far had.
    pub seen: BTreeSet<String>,
    tmp: TempDir,
}

impl World {
    /// Alice and `others`, nobody knows anybody.
    pub fn new(others: &[&str], seed: u64) -> World {
        let tmp = tempfile::tempdir().expect("tmp");
        let names: Vec<&str> = ["alice"].iter().chain(others).copied().collect();
        let mut net = SimNet::unpaired(&names, seed).expect("net");
        net.crash(0);
        let mut core = new_profile(&tmp.path().join("alice"));
        let (o, p) = (&mut net.nodes[0].opts, core.paths().clone());
        (o.inim_db, o.engine_db) = (p.db(), p.engine_db());
        o.root = core.node_keys().expect("keys").root;
        o.event_row = Some(events::rows());
        net.start(0).expect("alice");
        net.run_for(MIN).expect("run");
        World {
            net,
            d: Daemon::with_core(core, false),
            others: BTreeMap::new(),
            seen: BTreeSet::new(),
            tmp,
        }
    }

    /// Alice with a conversation with each of `others`.
    pub fn with_contacts(others: &[&str], seed: u64) -> World {
        let mut w = World::new(others, seed);
        for o in others {
            w.enroll(o);
        }
        w
    }

    pub fn npub(&self, who: &str) -> String {
        npub_str(&self.net.npub(who))
    }

    pub fn run(&mut self, ms: u64) {
        let until = self.net.now + ms;
        while self.net.next_event().is_some_and(|t| t <= until) {
            let told = self.net.nodes[0].events.len();
            self.net.step().expect("run");
            if self.net.nodes[0].events.len() != told {
                self.between_steps();
            }
        }
        self.net.run_until(until).expect("run");
    }

    /// Alice's gate, as if her inimd had a router that is not ready yet.
    pub fn gate(&self) -> Gate {
        let (d, transit) = (&self.d, Some(self.d.transit.clone()));
        Gate::of(d.agents.clone(), d.core.clone(), d.events.clone(), transit)
    }

    /// What the thread of Alice's node does after a step that told something,
    /// and before a call.
    pub fn between_steps(&self) {
        self.gate().settle();
    }

    fn inimd(&mut self, who: &str) -> Arc<Daemon> {
        if who == "alice" {
            return self.d.clone();
        }
        let dir = self.tmp.path().join(who);
        self.others
            .entry(who.to_owned())
            .or_insert_with(|| Daemon::with_core(new_profile(&dir), false))
            .clone()
    }

    /// What SQL says of the database of Alice's inimd.
    pub fn number(&self, sql: &str) -> i64 {
        let c = self.d.core.lock().expect("core");
        let conn = c.for_agents().expect("db");
        conn.query_row(sql, [], |r| r.get(0)).expect("query")
    }

    pub fn change(&self, sql: &str) {
        let c = self.d.core.lock().expect("core");
        let conn = c.for_agents().expect("db");
        conn.execute_batch(sql).expect("change");
    }

    /// The last number of Alice's log.
    pub fn last_event(&self) -> u64 {
        let c = self.d.core.lock().expect("core");
        kept::log(c.for_agents().expect("db")).expect("log").last
    }

    /// All events of Alice's log after the number `since`.
    pub fn events_after(&self, since: u64) -> Vec<Value> {
        let all = self.log_after(since);
        for e in &all {
            inim_ipc::schema::check_event(e).expect("as described");
        }
        all
    }

    /// The same, also those no schema knows.
    pub fn log_after(&self, since: u64) -> Vec<Value> {
        let c = self.d.core.lock().expect("core");
        let rows = kept::after(c.for_agents().expect("db"), since, usize::MAX >> 1);
        let rows = rows.expect("events");
        rows.iter().map(|e| whole(e).expect("event")).collect()
    }

    /// Somebody at their own inimd, with the owner token.
    pub fn of(&mut self, who: &str, method: &str, p: Value) -> Answer {
        let gate = match who {
            "alice" => self.gate(),
            _ => Gate::new(&self.inimd(who)),
        };
        let job = gate
            .owner_job(method, Some(&raw(&p)))
            .expect("a node method")?;
        self.between_steps();
        let r = self.net.call(who, |n, now| Ok(job(n, now))).expect("node");
        self.described(method, r)
    }

    fn described(&mut self, method: &str, r: Answer) -> Answer {
        let r = as_described(method, r)?;
        self.seen
            .append(&mut inim_ipc::schema::answer_fields(method, Some(&r)));
        Ok(r)
    }

    pub fn owner(&mut self, method: &str, p: Value) -> Answer {
        self.of("alice", method, p)
    }

    /// The agent `id` of Alice.
    pub fn agent(&mut self, id: &AgentId, method: &str, p: Value) -> Answer {
        let gate = self.gate();
        self.between_steps();
        let r = self
            .net
            .call("alice", |n, now| {
                Ok(gate.run(n, now, id, method, Some(&raw(&p))))
            })
            .expect("node");
        // what `agents::call` makes of it
        let r = r.map(|v| match method {
            TRANSIT if v.is_null() => {
                let mut v = self.d.transit.for_an_agent(None);
                v["state"] = json!("saved");
                v
            }
            _ => v,
        });
        self.described(method, r)
    }

    /// A token for Alice's profile: `(capability, conversation)`; `?` before
    /// the capability: whatever changes something waits for a yes.
    pub fn token(&mut self, name: &str, rights: &[(&str, &str)], sends_per_min: u32) -> AgentId {
        let give: Vec<GiveCapability> = rights
            .iter()
            .map(|(c, conv)| GiveCapability {
                capability: c.trim_start_matches('?').to_owned(),
                conv: (!conv.is_empty()).then(|| (*conv).to_owned()),
                ask: Some(c.starts_with('?')),
                ttl_s: None,
            })
            .collect();
        let found: Vec<Found> = named(&give)
            .expect("rights")
            .iter()
            .map(|c| {
                self.net
                    .call("alice", |n, _| Ok(for_owner(n, c)))
                    .expect("node")
                    .expect("conversation")
            })
            .collect();
        let now = self.net.now / 1000;
        let new = NewAgent {
            name: name.to_owned(),
            sends_per_min,
            expires_at: u32::MAX.into(),
            rights: make_rights(&give, found, now).expect("rights"),
        };
        let mut c = self.d.core.lock().expect("core");
        let (a, _) =
            inim_core::agents::create(c.for_owner().expect("db"), now, &new).expect("agent");
        self.d.agents.load(&c).expect("load");
        a.id
    }

    /// The owner lets agents make invitations that accept whoever uses them,
    /// or not.
    pub fn auto_accept(&self, on: bool) {
        let c = self.d.core.lock().expect("core");
        let conn = c.for_agents().expect("db");
        inim_core::agents::set_auto_accept(conn, 1, on).expect("policy");
        self.d.agents.load(&c).expect("load");
    }

    /// A token with every right an agent can have, the export of the key and
    /// transit with a yes each time.
    pub fn token_for_all(&mut self, name: &str, sends_per_min: u32) -> AgentId {
        let rights: Vec<(&str, &str)> = CAPABILITIES
            .iter()
            .map(|c| {
                let name = match c.form() {
                    Form::Ask => "?identity.export",
                    _ if c.asks_unless_said() => "?transit.configure",
                    _ => c.as_str(),
                };
                (name, if c.is_scoped() { "all" } else { "" })
            })
            .collect();
        self.token(name, &rights, sends_per_min)
    }

    /// `who` becomes a contact of Alice's by an invitation she accepts.
    pub fn enroll(&mut self, who: &str) {
        let i = self
            .of("alice", "invite.create", json!({"auto_accept": true}))
            .expect("invitation");
        self.of(who, "invite.accept", json!({"uri": i["uri"]}))
            .expect("request");
        self.run(2 * MIN);
    }

    /// The 1:1 conversations of `who` with `with`, former ones too.
    pub fn conversations(&mut self, who: &str, with: &str) -> Vec<String> {
        let with = self.npub(with);
        rows(&self.of(who, "contacts.list", json!({})).expect("contacts"))
            .iter()
            .filter(|c| c["npub"] == with.as_str())
            .flat_map(|c| c["conversations"].as_array().expect("list").clone())
            .map(|g| g.as_str().expect("hex").to_owned())
            .collect()
    }

    /// The whole conversation of `who`, page by page, the oldest first.
    pub fn messages(&mut self, who: &str, conv: &str) -> Vec<Value> {
        let mut all = VecDeque::new();
        let mut before = Value::Null;
        loop {
            let p = json!({"conv": conv, "limit": 200, "before": before});
            let v = self.of(who, "messages.list", p).expect("messages");
            for m in v["messages"].as_array().expect("list").iter().rev() {
                all.push_front(m.clone());
            }
            before = v["next"].clone();
            if before.is_null() {
                return all.into();
            }
        }
    }

    pub fn texts(&mut self, who: &str, conv: &str) -> Vec<String> {
        self.messages(who, conv)
            .iter()
            .filter_map(|m| m["text"].as_str().map(str::to_owned))
            .collect()
    }

    /// From now on nothing Alice writes in `conv` leaves: a change of the
    /// group is before it, and `who`, who has to take it, is away.
    pub fn hold(&mut self, who: &str, conv: &str) {
        self.away(who);
        self.rename(conv);
    }

    pub fn away(&mut self, who: &str) {
        let i = self.net.idx(who);
        self.net.crash(i);
    }

    pub fn back(&mut self, who: &str) {
        let i = self.net.idx(who);
        self.net.start(i).expect("start");
    }

    /// Alice makes a change of the group.
    pub fn rename(&mut self, conv: &str) {
        let g = hex::decode(conv).expect("hex");
        self.net
            .call("alice", |n, now| n.rename(&g, "a change", now))
            .expect("rename");
    }

    /// A group of Alice's with `members`.
    pub fn group(&mut self, members: &[&str]) -> String {
        self.group_run_by(members, &[])
    }

    /// The same; some of its members may change it.
    pub fn group_run_by(&mut self, members: &[&str], admins: &[&str]) -> String {
        let [m, a] =
            [members, admins].map(|l| l.iter().map(|w| self.net.npub(w)).collect::<Vec<_>>());
        let from = self.net.nodes[0].events.len();
        self.net
            .call("alice", |n, now| n.create_group("some", &m, &a, now))
            .expect("group");
        self.run(5 * MIN);
        self.net.nodes[0].events[from..]
            .iter()
            .find_map(|e| match e {
                NodeEvent::GroupCreated { group, .. } => Some(hex::encode(group)),
                _ => None,
            })
            .expect("group.created")
    }
}

/// What the program of `who` says of itself, in a version to come: `{"v": 3}`.
pub fn card_to_come(w: &World, who: &str) -> MarmotAppEvent {
    MarmotAppEvent::new(
        hex::encode(w.net.npub(who)),
        w.net.now / 1000,
        INIM_APP_KIND,
        vec![vec!["d".into(), D_TAG_CARD_UPDATE.into()]],
        b64url_encode(&[0xa1, 0x61, b'v', 3]),
    )
}

/// What was made in [`World::much`].
pub struct Much {
    /// An agent's invitation, which Dave used.
    pub its: Value,
    /// Another of that agent's, which nobody used.
    pub ends: Value,
    /// Erin's, which an agent used.
    pub erins: Value,
    /// An agent's search.
    pub search: Value,
}

impl World {
    /// Alice and five others; Bob and Carol are her contacts.
    pub fn before_much(seed: u64) -> World {
        let mut w = World::new(&["bob", "carol", "dave", "erin", "frank"], seed);
        w.enroll("bob");
        w.enroll("carol");
        w
    }

    /// Much happens at Alice's. The agents: one that invites, one that
    /// accepts invitations, one that searches.
    pub fn much(&mut self, [invites, accepts, searches]: [AgentId; 3]) -> Much {
        let three = self.group(&["bob", "carol"]);
        let (alice, bob, carol) = (self.npub("alice"), self.npub("bob"), self.npub("carol"));
        for (who, to, text) in [
            ("alice", &bob, "hello"),
            ("alice", &carol, "hello"),
            ("bob", &alice, "hello"),
            ("carol", &alice, "hello"),
            ("bob", &three, "hello, you two"),
        ] {
            self.of(who, "send_message", json!({"to": to, "text": text}))
                .expect("send");
        }
        // an agent's invitation, used by Dave; the owner lets him in
        let its = self
            .agent(&invites, "invite.create", json!({}))
            .expect("invitation");
        self.of("dave", "invite.accept", json!({"uri": its["uri"]}))
            .expect("request");
        self.run(2 * MIN);
        let dave = self.npub("dave");
        self.owner("requests.accept", json!({"id": its["id"], "npub": dave}))
            .expect("accept");
        // Erin's invitation, used by an agent
        let erins = self
            .of("erin", "invite.create", json!({"auto_accept": true}))
            .expect("invitation");
        self.agent(&accepts, "invite.accept", json!({"uri": erins["uri"]}))
            .expect("request");
        let search = self
            .agent(&searches, "search.start", json!({"npub": stranger(1)}))
            .expect("search");
        self.owner("search.start", json!({"npub": stranger(2)}))
            .expect("the owner's");
        let ends = self
            .agent(&invites, "invite.create", json!({}))
            .expect("nobody uses it");
        self.owner("invite.create", json!({}))
            .expect("nor this one");
        let link = self.owner("link.create", json!({})).expect("link");
        self.of("frank", "invite.accept", json!({"uri": link["uri"]}))
            .expect("request");
        self.run(20 * MIN);
        self.owner("contacts.revoke", json!({"npub": carol}))
            .expect("removed");
        self.agent(&searches, "search.withdraw", json!({"id": search["id"]}))
            .expect("withdrawn");
        self.run(2 * MIN);
        Much {
            its,
            ends,
            erins,
            search,
        }
    }
}

/// An npub Alice never met.
pub fn stranger(k: u8) -> String {
    npub_str(&inim_wire::contact::npub_of(&[k; 32]).expect("npub"))
}

/// The last rows of Alice's audit log, the oldest first.
pub fn audit_rows(w: &World, last: u32) -> Vec<audit::AuditEntry> {
    let c = w.d.core.lock().expect("core");
    let mut rows = audit::recent(c.for_agents().expect("db"), last).expect("audit");
    rows.reverse();
    rows
}

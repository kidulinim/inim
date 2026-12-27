//! For the tests of this crate: Alice's inimd and those of other people,
//! their nodes on a simulated network. A call takes the way it takes in
//! inimd, from the node's thread on.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use inim_core::agents::{AgentId, NewAgent};
use inim_core::keystore::read_kek_file;
use inim_core::profile::ensure_private_dir;
use inim_core::{Core, CoreConfig, InitRequest, InitUnlock, Key32, ProfilePaths, UnlockSecret};
use inim_core::{audit, events as kept};
use inim_ipc::RpcError;
use inim_ipc::agents::GiveCapability;
use inim_mls::host::Host;
use inim_node::NodeEvent;
use inim_node::sim::{SimNet, key_of};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::agent_gate::{Gate, for_owner};
use crate::agents::{Found, make_rights, named};
use crate::events::{self, whole};
use crate::node_api::npub_str;
use crate::server::Daemon;

pub type Answer = Result<Value, RpcError>;

pub const MIN: u64 = 60_000;
pub const HOUR: u64 = 60 * MIN;

pub const DENIED: &str = "permission_denied";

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
    inim_ipc::response_line(&json!(1), r)
}

/// A new profile in `dir`, unlocked, with an identity and the database of an
/// engine whose key is Alice's. Making one takes longer than most of what is
/// tested: it is made once in a process, and copied.
pub fn new_profile(dir: &Path) -> Core {
    type Files = Vec<(OsString, Vec<u8>)>;
    static MADE: OnceLock<(Files, Key32)> = OnceLock::new();
    let (files, kek) = MADE.get_or_init(|| {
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

    /// What the thread of Alice's node does after a step that told something,
    /// and before a call.
    pub fn between_steps(&self) {
        Gate::new(&self.d).settle();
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
        let c = self.d.core.lock().expect("core");
        let rows = kept::after(c.for_agents().expect("db"), since, usize::MAX >> 1);
        let rows = rows.expect("events");
        rows.iter().map(|e| whole(e).expect("event")).collect()
    }

    /// Somebody at their own inimd, with the owner token.
    pub fn of(&mut self, who: &str, method: &str, p: Value) -> Answer {
        let job = Gate::new(&self.inimd(who))
            .owner_job(method, Some(&raw(&p)))
            .expect("a node method")?;
        self.between_steps();
        self.net.call(who, |n, now| Ok(job(n, now))).expect("node")
    }

    pub fn owner(&mut self, method: &str, p: Value) -> Answer {
        self.of("alice", method, p)
    }

    /// The agent `id` of Alice.
    pub fn agent(&mut self, id: &AgentId, method: &str, p: Value) -> Answer {
        let gate = Gate::new(&self.d);
        self.between_steps();
        self.net
            .call("alice", |n, now| {
                Ok(gate.run(n, now, id, method, Some(&raw(&p))))
            })
            .expect("node")
    }

    /// A token for Alice's profile: `(capability, conversation)`; `?` before
    /// the capability: whatever changes something waits for a yes.
    pub fn token(&mut self, name: &str, rights: &[(&str, &str)], sends_per_min: u32) -> AgentId {
        let give: Vec<GiveCapability> = rights
            .iter()
            .map(|(c, conv)| GiveCapability {
                capability: c.trim_start_matches('?').to_owned(),
                conv: (!conv.is_empty()).then(|| (*conv).to_owned()),
                ask: c.starts_with('?'),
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
        self.of(who, "contacts.list", json!({}))
            .expect("contacts")
            .as_array()
            .expect("list")
            .iter()
            .filter(|c| c["npub"] == with.as_str())
            .flat_map(|c| c["conversations"].as_array().expect("list").clone())
            .map(|g| g.as_str().expect("hex").to_owned())
            .collect()
    }

    pub fn texts(&mut self, who: &str, conv: &str) -> Vec<String> {
        let m = self
            .of(who, "messages.list", json!({"conv": conv, "limit": 1000}))
            .expect("messages");
        m["messages"]
            .as_array()
            .expect("list")
            .iter()
            .filter_map(|m| m["text"].as_str().map(str::to_owned))
            .collect()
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

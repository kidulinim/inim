//! For the tests of this crate: Alice's inimd and those of other people,
//! their nodes on a simulated network. A call takes the way it takes in
//! inimd, from the node's thread on.

use std::collections::BTreeMap;
use std::sync::Arc;

use inim_core::agents::{AgentId, NewAgent};
use inim_core::audit;
use inim_ipc::RpcError;
use inim_ipc::agents::GiveCapability;
use inim_node::NodeEvent;
use inim_node::sim::SimNet;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::agent_gate::{Gate, for_owner};
use crate::agents::{Found, make_rights, named};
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

/// Alice's inimd, its node on a simulated network with other people's.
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
        net.run_for(MIN).expect("run");
        World {
            net,
            d: Daemon::for_tests(tmp.path(), None, false),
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
        self.net.run_for(ms).expect("run");
    }

    fn inimd(&mut self, who: &str) -> Arc<Daemon> {
        if who == "alice" {
            return self.d.clone();
        }
        let tmp = self.tmp.path().join(who);
        self.others
            .entry(who.to_owned())
            .or_insert_with(|| {
                std::fs::create_dir(&tmp).expect("dir");
                Daemon::for_tests(&tmp, None, false)
            })
            .clone()
    }

    /// Somebody at their own inimd, with the owner token.
    pub fn of(&mut self, who: &str, method: &str, p: Value) -> Answer {
        let job = Gate::new(&self.inimd(who))
            .owner_job(method, Some(&raw(&p)))
            .expect("a node method")?;
        self.net.call(who, |n, now| Ok(job(n, now))).expect("node")
    }

    pub fn owner(&mut self, method: &str, p: Value) -> Answer {
        self.of("alice", method, p)
    }

    /// The agent `id` of Alice.
    pub fn agent(&mut self, id: &AgentId, method: &str, p: Value) -> Answer {
        let gate = Gate::new(&self.d);
        self.net
            .call("alice", |n, now| {
                Ok(gate.run(n, now, id, method, Some(&raw(&p))))
            })
            .expect("node")
    }

    /// A token for Alice's profile: `(capability, conversation)`.
    pub fn token(&mut self, name: &str, rights: &[(&str, &str)], sends_per_min: u32) -> AgentId {
        let give: Vec<GiveCapability> = rights
            .iter()
            .map(|(c, conv)| GiveCapability {
                capability: (*c).to_owned(),
                conv: (!conv.is_empty()).then(|| (*conv).to_owned()),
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
        let m: Vec<_> = members.iter().map(|w| self.net.npub(w)).collect();
        let from = self.net.nodes[0].events.len();
        self.net
            .call("alice", |n, now| n.create_group("some", &m, &[], now))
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

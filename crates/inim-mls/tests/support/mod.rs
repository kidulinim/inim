//! E-0 test network: parties with encrypted file-backed engine databases,
//! an in-process bus standing in for I2P (store-and-forward, ACK after
//! ingest), and the host contract H1–H4 from `inim_mls::host`.
#![allow(dead_code, reason = "each E-0 test binary uses part of the support")]

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use inim_core::Key32;
use inim_mls::cgka_engine::{ConvergenceClock, ManualConvergenceClock};
use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::cgka_traits::engine::{CgkaEngine, CreateGroupRequest, GroupEvent};
use inim_mls::cgka_traits::transport::{TransportEnvelope, TransportMessage};
use inim_mls::cgka_traits::types::{GroupId, MemberId};
use inim_mls::host::{Host, Received, Wire};
use sha2::{Digest, Sha256};

/// Prints an E-0 measurement and, when `INIM_E0_REPORT` names a file,
/// appends it there (CI keeps that file as evidence; test.log stays clean).
pub fn report(line: &str) {
    println!("{line}");
    if let Some(path) = std::env::var_os("INIM_E0_REPORT") {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .expect("E-0 report file");
        writeln!(f, "{line}").expect("write E-0 report");
    }
}

pub fn key_of(label: &str) -> Key32 {
    let d = Sha256::digest(label.as_bytes());
    let mut b = [0u8; 32];
    b.copy_from_slice(&d);
    Key32::from_bytes(b)
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub from: MemberId,
    pub to: MemberId,
    pub msg: TransportMessage,
}

/// Collects what a host sends during one call.
#[derive(Debug, Default)]
pub struct Outbox(pub Vec<Frame>);

impl Wire for Outbox {
    fn send(&mut self, from: &MemberId, to: &MemberId, msg: &TransportMessage) {
        self.0.push(Frame {
            from: from.clone(),
            to: to.clone(),
            msg: msg.clone(),
        });
    }
}

#[derive(Debug)]
pub struct Party {
    pub name: String,
    pub db: PathBuf,
    pub root: Key32,
    pub nostr: Key32,
    pub id: MemberId,
    pub host: Option<Host>,
    /// INIM store stand-in: app event id → (author hex, content). Durable
    /// across a simulated crash (it is INIM's committed state).
    pub projected: BTreeMap<String, (String, String)>,
    /// How often the sink saw each app event id.
    pub sink_calls: BTreeMap<String, usize>,
    pub events: Vec<GroupEvent>,
}

impl Party {
    pub fn h(&mut self) -> &mut Host {
        self.host.as_mut().expect("party is running")
    }

    pub fn drain(&mut self) {
        if let Some(h) = self.host.as_mut() {
            let ev = h.engine.drain_events();
            self.events.extend(ev);
        }
    }

    /// H3 projection into the INIM store stand-in.
    pub fn project(&mut self) {
        let Some(host) = self.host.as_mut() else {
            return;
        };
        let projected = &mut self.projected;
        let calls = &mut self.sink_calls;
        host.project(|event| {
            if let GroupEvent::MessageReceived {
                sender, payload, ..
            } = event
            {
                let app = MarmotAppEvent::decode(payload).map_err(|e| e.to_string())?;
                *calls.entry(app.id.clone()).or_default() += 1;
                projected
                    .entry(app.id)
                    .or_insert((hex::encode(sender.as_slice()), app.content));
            }
            Ok(())
        })
        .expect("project");
    }

    pub fn contents(&self) -> Vec<String> {
        self.projected.values().map(|(_, c)| c.clone()).collect()
    }

    pub fn has(&self, content: &str) -> bool {
        self.projected.values().any(|(_, c)| c == content)
    }
}

#[derive(Debug)]
pub struct Net {
    pub dir: tempfile::TempDir,
    pub clock: ManualConvergenceClock,
    pub parties: Vec<Party>,
    pub queue: VecDeque<Frame>,
    /// Every frame ever put on the bus.
    pub log: Vec<Frame>,
    /// Cutoff delays the engines asked for.
    pub delays: Vec<u64>,
    /// Welcomes the receiver refused (with the error).
    pub refused_welcomes: Vec<String>,
}

impl Net {
    pub fn new(names: &[&str]) -> Net {
        let dir = tempfile::tempdir().expect("tempdir");
        let clock = ManualConvergenceClock::new(1_000, 1_765_000_000_000);
        let mut net = Net {
            dir,
            clock,
            parties: Vec::new(),
            queue: VecDeque::new(),
            log: Vec::new(),
            delays: Vec::new(),
            refused_welcomes: Vec::new(),
        };
        for name in names {
            let db = net.dir.path().join(format!("{name}.engine.db"));
            let root = key_of(&format!("root/{name}"));
            let nostr = key_of(&format!("nostr/{name}"));
            let signer = inim_mls::NostrProofSigner::new(&nostr).expect("nostr key");
            net.parties.push(Party {
                name: (*name).to_owned(),
                db,
                root,
                nostr,
                id: signer.member_id(),
                host: None,
                projected: BTreeMap::new(),
                sink_calls: BTreeMap::new(),
                events: Vec::new(),
            });
            net.start(name);
        }
        net
    }

    fn idx(&self, name: &str) -> usize {
        self.parties
            .iter()
            .position(|p| p.name == name)
            .unwrap_or_else(|| panic!("no party {name}"))
    }

    fn idx_of(&self, id: &MemberId) -> usize {
        self.parties
            .iter()
            .position(|p| &p.id == id)
            .expect("frame to an unknown member")
    }

    pub fn p(&mut self, name: &str) -> &mut Party {
        let i = self.idx(name);
        &mut self.parties[i]
    }

    pub fn id(&self, name: &str) -> MemberId {
        self.parties[self.idx(name)].id.clone()
    }

    pub fn now(&self) -> u64 {
        self.clock.now().wall_ms
    }

    /// H4: open + hydrate, drain hydration events, project pending events,
    /// resume frozen fanouts and owed Welcomes.
    pub fn start(&mut self, name: &str) {
        let i = self.idx(name);
        let clock: Arc<dyn ConvergenceClock> = Arc::new(self.clock.clone());
        let p = &mut self.parties[i];
        p.host = Some(Host::open(&p.db, &p.root, &p.nostr, Some(clock)).expect("open host"));
        p.drain();
        p.project();
        let now = self.now();
        let mut out = Outbox::default();
        self.parties[i].h().resume(now, &mut out).expect("resume");
        self.push(out);
    }

    /// A crash: every handle is dropped without finishing anything.
    pub fn crash(&mut self, name: &str) {
        let p = self.p(name);
        p.drain();
        p.host = None;
    }

    pub fn restart(&mut self, name: &str) {
        self.crash(name);
        self.start(name);
    }

    pub fn push(&mut self, out: Outbox) {
        for f in out.0 {
            self.log.push(f.clone());
            self.queue.push_back(f);
        }
    }

    /// Runs `f` on a party's host with a fresh outbox; queued frames go on
    /// the bus.
    pub fn with<R>(&mut self, name: &str, f: impl FnOnce(&mut Host, u64, &mut Outbox) -> R) -> R {
        let now = self.now();
        let mut out = Outbox::default();
        let r = f(self.p(name).h(), now, &mut out);
        self.p(name).drain();
        self.push(out);
        r
    }

    /// Delivers one frame (H3) and routes its ACK (H2). Frames to a
    /// stopped party stay queued (store-and-forward); an ACK to a stopped
    /// sender is lost (the sender re-sends on resume).
    pub fn deliver(&mut self, frame: Frame) -> Option<Received> {
        let r = self.idx_of(&frame.to);
        if self.parties[r].host.is_none() {
            self.queue.push_back(frame);
            return None;
        }
        let received = match self.parties[r].h().receive(frame.msg.clone()) {
            Ok(received) => received,
            // A replacement Welcome for a group this member already holds
            // waits for the recipient's consent (a rejoin offer): kept by
            // the engine, refused to the caller.
            Err(e) if matches!(frame.msg.envelope, TransportEnvelope::Welcome { .. }) => {
                self.refused_welcomes.push(format!("{e}"));
                return None;
            }
            Err(e) => panic!("receive: {e:?}"),
        };
        self.parties[r].drain();
        self.parties[r].project();
        if received.ackable() {
            let s = self.idx_of(&frame.from);
            if self.parties[s].host.is_some() {
                let mut out = Outbox::default();
                let to = frame.to.clone();
                match frame.msg.envelope {
                    TransportEnvelope::Welcome { .. } => {
                        self.parties[s]
                            .h()
                            .on_welcome_ack(&frame.msg.id)
                            .expect("welcome ack");
                    }
                    TransportEnvelope::GroupMessage { .. } => self.parties[s]
                        .h()
                        .on_ack(&frame.msg.id, &to, &mut out)
                        .expect("ack"),
                }
                self.parties[s].drain();
                self.push(out);
            }
        }
        Some(received)
    }

    /// Delivers everything deliverable, FIFO.
    pub fn deliver_all(&mut self) {
        let mut budget = 10_000;
        loop {
            let n = self.queue.len();
            let mut progressed = false;
            for _ in 0..n {
                let Some(f) = self.queue.pop_front() else {
                    break;
                };
                let to_running = self.parties[self.idx_of(&f.to)].host.is_some();
                self.deliver(f);
                progressed |= to_running;
                budget -= 1;
                assert!(budget > 0, "bus did not drain");
            }
            if !progressed || self.queue.is_empty() {
                break;
            }
        }
    }

    /// Takes the queued frames out of the bus (the test then delivers them
    /// in the order it wants).
    pub fn take(&mut self) -> Vec<Frame> {
        self.queue.drain(..).collect()
    }

    /// Advances convergence on every running member until no engine asks
    /// for another cutoff and the bus is empty.
    pub fn settle(&mut self, gid: &GroupId) {
        for _ in 0..200 {
            self.deliver_all();
            let mut wait: Option<u64> = None;
            let names: Vec<String> = self.parties.iter().map(|p| p.name.clone()).collect();
            for name in &names {
                if self.p(name).host.is_none() {
                    continue;
                }
                let known = self.p(name).h().engine.epoch(gid).is_ok();
                if !known {
                    continue;
                }
                let d = self
                    .with(name, |h, now, out| h.advance(gid, now, out))
                    .expect("advance");
                self.p(name).project();
                if let Some(d) = d {
                    wait = Some(wait.map_or(d, |w| w.max(d)));
                }
            }
            match wait {
                Some(d) => {
                    self.delays.push(d);
                    self.clock.advance_ms(d.max(1));
                }
                None if self.queue.is_empty() => return,
                None => {}
            }
        }
        panic!("convergence did not settle");
    }

    /// Founds a group from `founder` with `members` (KeyPackages handed over
    /// directly; INIM moves them over the I2P session, spec §6.5), delivers
    /// the Welcomes, settles.
    pub fn found(&mut self, founder: &str, members: &[&str], admins: &[&str]) -> GroupId {
        let mut kps = Vec::new();
        for m in members {
            kps.push(
                self.p(m)
                    .h()
                    .engine
                    .fresh_key_package()
                    .expect("key package"),
            );
        }
        let admins: Vec<MemberId> = admins.iter().map(|a| self.id(a)).collect();
        let gid = self
            .with(founder, |h, _now, out| {
                h.create_group(
                    CreateGroupRequest {
                        name: "e0".into(),
                        description: String::new(),
                        members: kps,
                        required_features: vec![],
                        app_components: vec![],
                        initial_admins: admins,
                    },
                    out,
                )
            })
            .expect("create group");
        self.settle(&gid);
        gid
    }

    pub fn say(&mut self, who: &str, gid: &GroupId, created_at: u64, text: &str) -> String {
        let (_, app_id) = self
            .with(who, |h, now, out| {
                h.send_app(gid, created_at, text, now, out)
            })
            .expect("send app");
        app_id
    }

    pub fn exporter(&mut self, who: &str, gid: &GroupId) -> Vec<u8> {
        self.p(who).h().exporter(gid).expect("exporter")
    }

    pub fn epoch(&mut self, who: &str, gid: &GroupId) -> u64 {
        self.p(who).h().engine.epoch(gid).expect("epoch").0
    }

    pub fn group_name(&mut self, who: &str, gid: &GroupId) -> String {
        self.p(who)
            .h()
            .engine
            .group_record(gid)
            .expect("group record")
            .name
    }

    pub fn members(&mut self, who: &str, gid: &GroupId) -> Vec<MemberId> {
        let mut m: Vec<MemberId> = self
            .p(who)
            .h()
            .engine
            .members(gid)
            .expect("members")
            .into_iter()
            .map(|m| m.id)
            .collect();
        m.sort_by(|a, b| a.as_slice().cmp(b.as_slice()));
        m
    }
}

/// Whether `needle` occurs in `hay`.
pub fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

// ---- E0-5 checks, run by every E-0 test that creates a group ----

use inim_mls::cgka_traits::app_components::{
    AGENT_TEXT_STREAM_QUIC_COMPONENT_ID, GROUP_AVATAR_URL_COMPONENT_ID,
    GROUP_BLOSSOM_IMAGE_COMPONENT_ID, NOSTR_ROUTING_COMPONENT_ID, PROTOCOL_OWNED_APP_COMPONENT_IDS,
};

/// E0-5 check for one group, run by every E-0 test that creates one.
pub fn assert_no_nostr_routing(net: &mut Net, who: &str, gid: &GroupId) -> Vec<String> {
    let mut present = Vec::new();
    for id in PROTOCOL_OWNED_APP_COMPONENT_IDS {
        if net
            .p(who)
            .h()
            .engine
            .app_component(gid, *id)
            .expect("component")
            .is_some()
        {
            present.push(format!("{id:#06x}"));
        }
    }
    for forbidden in [
        NOSTR_ROUTING_COMPONENT_ID,
        GROUP_BLOSSOM_IMAGE_COMPONENT_ID,
        AGENT_TEXT_STREAM_QUIC_COMPONENT_ID,
        GROUP_AVATAR_URL_COMPONENT_ID,
    ] {
        assert!(
            !present.contains(&format!("{forbidden:#06x}")),
            "component {forbidden:#06x} present in {who}'s group"
        );
    }
    present
}

pub fn assert_no_urls(blobs: &[(String, Vec<u8>)]) {
    for (what, bytes) in blobs {
        for scheme in [b"ws://".as_slice(), b"wss://", b"http://", b"https://"] {
            assert!(!contains(bytes, scheme), "{what} contains a URL scheme");
        }
    }
}

pub fn bus_blobs(net: &Net) -> Vec<(String, Vec<u8>)> {
    net.log
        .iter()
        .map(|f| (format!("frame {:?}", f.msg.envelope), f.msg.payload.clone()))
        .collect()
}

//! The in-process simulated network of the tests (feature `sim`): virtual
//! time shared with the engines' convergence clock, seeded faults (loss,
//! duplication, delay and so reordering, partitions), per-datagram drop
//! filters, crash and restart of nodes, and the router limits E-10 measured
//! (a datagram from 62 608 B is dropped silently, above 62 686 B refused).
//! Every datagram handed to it is logged with its size (G0).
//!
//! **The transport and the router (ADR-025 "Simulated network").** Each
//! node's actions A1 … A7 are applied to a model of its I2CP sessions: one
//! session per local Destination with its role, its client list (with
//! versions; the published list is what a lookup decrypts with, after
//! [`SimNet::publish_delay_ms`]), its F-4 allowlist on lanes in both
//! directions, its key ring; a remote is resolved by its b33 (its signing
//! key), decrypted only with a key on its published client list, checked
//! against the `RemoteRef` (hash and LeaseSet key: E6, nothing sent);
//! senders are router-proven (E1); E2 before sending when the allowlist of
//! the sending lane lacks the remote's static; refusals E8. The answers go
//! back to the node as events E2 … E9 at once (or after the delays set). A
//! node that crashes loses its sessions, as `inimd` loses its I2CP sessions
//! when it dies; restarted, it opens them again from its database. The
//! actions A8 and A9 go to the model of the floodfills
//! ([`crate::sim_netdb`]).
//!
//! **Phase 3 pairs.** [`SimNet::new`] authorizes every node to every other
//! by a hash alias (`SimNode::dest`, [`Node::add_peer`]): such datagrams
//! travel between the nodes' lane 1 as in Phase 3, with the same faults
//! and the same order of random draws, and do not pass the checks above.
//! Nodes of [`SimNet::unpaired`] know nobody: their contacts come from
//! enrollment and every datagram between them passes every check.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use inim_core::Key32;
use inim_i2cp::keys::x25519_public;
use inim_mls::cgka_engine::{ConvergenceClock, ManualConvergenceClock};
use inim_mls::host::Host;
use inim_transport_api::{
    Action, ActionKind, ClientKey, DestHash, DestKeys, Event, Kind, LocalId, MAX_CLIENT_KEYS,
    MAX_DATAGRAM, NetdbAction, Refusal, RemoteRef, Role, StreamRefusal, StreamState, Version,
};
use inim_wire::contact::is_usable_x25519;
use inim_wire::{GARLIC_SILENT_DROP_FROM, I2CP_MAX_PAYLOAD};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::db::Db;
use crate::sim_netdb::SimNetdb;
use crate::{
    DatagramKind, Dest, EventRow, LANE_KEYS, MakeRow, Node, NodeError, NodeEvent, NodeOptions,
    Npub, Result, Told,
};

/// One-way delay of every datagram unless a test sets other faults (an
/// order of magnitude of a tunnel hop chain; E-3 measured RTTs of 0.5–2 s).
pub const DEFAULT_ONE_WAY_MS: u64 = 250;

/// The most keys of a remote A5 takes (the router's limit, agreed for
/// ADR-025): more are refused with E8 `TooManyKeys`.
pub const MAX_REMOTE_KEYS: usize = 16;

/// How the tests keep events: the name, the group, and as JSON what
/// [`check_events`] looks for.
pub fn event_row() -> MakeRow {
    Arc::new(|ev| {
        let all = format!("{ev:?}");
        let kind = all
            .split([' ', '{', '('])
            .next()
            .unwrap_or_default()
            .to_owned();
        let (conversation, about) = match ev {
            NodeEvent::Message {
                group,
                app_event_id,
                ..
            }
            | NodeEvent::MessageInvalidated {
                group,
                app_event_id,
                ..
            }
            | NodeEvent::MessageRestored {
                group,
                app_event_id,
                ..
            }
            | NodeEvent::NotDelivered {
                group,
                app_event_id,
                ..
            }
            | NodeEvent::MessageQueued {
                group,
                app_event_id,
            } => (Some(group.clone()), vec![app_event_id.clone()]),
            NodeEvent::MessageWithdrawn {
                group,
                app_event_id,
                gone,
            } => (
                Some(group.clone()),
                vec![app_event_id.clone(), gone.to_string()],
            ),
            NodeEvent::Delivery {
                group,
                app_event_id,
                npub,
                state,
                reason,
            } => (
                Some(group.clone()),
                vec![
                    app_event_id.clone(),
                    hex::encode(npub),
                    format!("{state:?}"),
                    reason.clone().unwrap_or_default(),
                ],
            ),
            NodeEvent::EnrollRequest { npub, .. } => (None, vec![hex::encode(npub)]),
            _ => (None, vec![all]),
        };
        Some(EventRow {
            kind,
            conversation,
            body: serde_json::to_string(&about).unwrap_or_default(),
        })
    })
}

/// A kept event: its name, its group, what it says.
pub type KeptEvent = (String, Option<Vec<u8>>, Vec<String>);

/// The kept events of a node, in order.
pub fn kept_events(node: &Node) -> Vec<KeptEvent> {
    let c = node.db().storage().conn();
    let mut st = c
        .prepare("SELECT type, conversation, body FROM events ORDER BY seq")
        .expect("events");
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<Vec<u8>>>(1)?,
                r.get::<_, String>(2)?,
            ))
        })
        .expect("events");
    rows.map(|r| {
        let (kind, group, body) = r.expect("event");
        (kind, group, serde_json::from_str(&body).expect("body"))
    })
    .collect()
}

fn kept_numbers(node: &Node) -> Vec<i64> {
    let c = node.db().storage().conn();
    let mut st = c.prepare("SELECT seq FROM events").expect("events");
    let rows = st.query_map([], |r| r.get(0)).expect("events");
    rows.map(|r| r.expect("seq")).collect()
}

/// Whether the kept events say of every message what the node has stored:
/// each that came has one `Message`, each is where the last event about it
/// puts it, and what became of my own at each recipient is what was said
/// last. The problems found.
pub fn check_events(node: &Node) -> Vec<String> {
    use crate::db::{Direction, Fate, MessageState};
    use crate::profile::INIM_APP_KIND;
    use inim_mls::cgka_traits::storage::GroupStorage;
    let mut came: BTreeMap<(Vec<u8>, String), u32> = BTreeMap::new();
    let mut waits: BTreeMap<(Vec<u8>, String), u32> = BTreeMap::new();
    let mut off: BTreeMap<(Vec<u8>, String), bool> = BTreeMap::new();
    let mut fate: BTreeMap<(Vec<u8>, String, String), String> = BTreeMap::new();
    let mut bad = Vec::new();
    for (kind, group, about) in kept_events(node) {
        let key = || (group.clone().unwrap_or_default(), about[0].clone());
        match kind.as_str() {
            "Message" => *came.entry(key()).or_default() += 1,
            "MessageQueued" => *waits.entry(key()).or_default() += 1,
            "MessageWithdrawn" if about[1] == "true" => {
                // it waited, and is forgotten
                if waits.remove(&key()) != Some(1) {
                    bad.push(format!("{} is gone, and never waited", &about[0][..8]));
                }
            }
            "MessageInvalidated" => {
                off.insert(key(), true);
            }
            "MessageRestored" => {
                off.insert(key(), false);
            }
            "Delivery" => {
                let (g, app) = key();
                fate.insert((g, app, about[1].clone()), about[2].clone());
            }
            _ => {}
        }
    }
    let groups = node.host().storage.list_groups().expect("groups");
    for g in groups {
        for m in node.db().messages(g.as_slice()).expect("messages") {
            if m.kind == INIM_APP_KIND {
                continue;
            }
            let key = (g.as_slice().to_vec(), m.app_event_id.clone());
            let id = &m.app_event_id[..8];
            if m.direction == Direction::In {
                let n = came.remove(&key).unwrap_or(0);
                if n != 1 {
                    bad.push(format!("{id} came, and {n} events say so"));
                }
            }
            let said = off.get(&key).copied().unwrap_or(false);
            let is = m.state == MessageState::Invalidated;
            if said != is {
                bad.push(format!("{id} is {:?}, the last event says {said}", m.state));
            }
            if m.direction == Direction::Out {
                let n = waits.remove(&key).unwrap_or(0);
                if n != 1 {
                    bad.push(format!("{id} was written, and {n} events say so"));
                }
                for d in node.db().deliveries(&key.0, &key.1).expect("deliveries") {
                    let k = (key.0.clone(), key.1.clone(), hex::encode(d.npub));
                    let said = fate.get(&k).map(String::as_str);
                    let ok = match d.fate {
                        Fate::Delivered if d.read_at.is_some() => {
                            matches!(said, Some("Read" | "Delivered"))
                        }
                        Fate::Delivered => said == Some("Delivered"),
                        Fate::Failed => said == Some("Failed"),
                        Fate::Received => said == Some("Received"),
                        Fate::Waiting | Fate::Again => said != Some("Delivered"),
                    };
                    if !ok {
                        bad.push(format!(
                            "{id} is {:?}, the last event says {said:?}",
                            d.fate
                        ));
                    }
                }
            }
        }
    }
    for (_, id) in came.keys() {
        bad.push(format!(
            "an event says that {} came: it is not there",
            &id[..8]
        ));
    }
    for (_, id) in waits.keys() {
        bad.push(format!(
            "an event says that {} was written: it is not there",
            &id[..8]
        ));
    }
    bad
}

/// The Destination hash a contact card names (its lane's `RemoteRef`).
pub fn card_hash(card: &inim_wire::contact::ContactCard) -> DestHash {
    crate::node::card_remote_pub(card).hash()
}

/// What the engine keeps of `group` in the file `engine_db` is not what it was,
/// or is not there (`gone`). Nobody has the file open.
pub fn spoil_group(engine_db: &std::path::Path, root: &Key32, group: &[u8], gone: bool) {
    use inim_core::keystore::{DB_LABEL_ENGINE, derive_db_key};
    let c = rusqlite::Connection::open(engine_db).expect("open");
    let key: String = (derive_db_key(root, DB_LABEL_ENGINE).expose().iter())
        .map(|b| format!("{b:02x}"))
        .collect();
    c.execute_batch(&format!(
        "PRAGMA key = \"x'{key}'\"; PRAGMA cipher_compatibility = 4;"
    ))
    .expect("key");
    // (its keys are JSON: the id is a list of numbers in them)
    let id: Vec<String> = group.iter().map(u8::to_string).collect();
    let what = if gone {
        "DELETE FROM openmls_values"
    } else {
        "UPDATE openmls_values SET value = X'00'"
    };
    let sql = format!(
        "{what} WHERE instr(CAST(group_key AS TEXT), ?1) > 0
            OR instr(CAST(storage_key AS TEXT), ?1) > 0"
    );
    let n = c.execute(&sql, [id.join(",")]).expect("spoil");
    assert!(n > 0, "nothing of the group was found");
}

/// Deterministic key material for test identities.
pub fn key_of(label: &str) -> Key32 {
    let d = Sha256::digest(label.as_bytes());
    let mut b = [0u8; 32];
    b.copy_from_slice(&d);
    Key32::from_bytes(b)
}

/// splitmix64: the fault schedule's generator.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9e37_79b9_7f4a_7c15)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next_u64() % n }
    }
}

/// Per-datagram faults.
#[derive(Debug, Clone, Default)]
pub struct Faults {
    pub loss: f64,
    pub dup: f64,
    /// Every datagram takes `base_delay_ms` plus up to `jitter_ms`.
    pub base_delay_ms: u64,
    pub jitter_ms: u64,
}

/// Nodes in `side` cannot reach the others (both ways) in `[from, until)`.
#[derive(Debug, Clone)]
pub struct Partition {
    pub from_ms: u64,
    pub until_ms: u64,
    pub side: BTreeSet<usize>,
}

/// A monotonic clock that advances `step` at every reading
/// ([`SimNet::slow_engine`]).
#[derive(Debug)]
pub struct SteppingClock {
    readings: std::sync::atomic::AtomicU64,
    step_ms: u64,
}

impl SteppingClock {
    pub fn new(step_ms: u64) -> Self {
        SteppingClock {
            readings: std::sync::atomic::AtomicU64::new(0),
            step_ms,
        }
    }
}

impl inim_mls::cgka_traits::maintenance::MonotonicClock for SteppingClock {
    fn elapsed(&self) -> std::time::Duration {
        let n = self
            .readings
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::time::Duration::from_millis(n.saturating_mul(self.step_ms))
    }
}

/// One datagram handed to the network.
#[derive(Debug, Clone)]
pub struct Sent {
    pub at: u64,
    pub from: usize,
    pub to: Option<usize>,
    pub kind: DatagramKind,
    pub bytes: Vec<u8>,
    /// The sender's local Destination.
    pub local_from: LocalId,
    /// The receiver's local Destination (`None`: unresolved).
    pub local_to: Option<LocalId>,
}

/// One I2CP session of a node in the simulated router (ADR-025).
#[derive(Debug, Clone)]
pub struct SimSession {
    pub role: Role,
    keys: DestKeys,
    pub hash: DestHash,
    /// Ed25519 key: the b33 a remote is looked up by.
    pub signing: [u8; 32],
    /// The LeaseSet encryption key (type 4): the static key of its ECIES
    /// sessions, what a peer's allowlist and `RemoteRef` must hold.
    pub ls_public: [u8; 32],
    /// E5 sent: the session took its first LeaseSet.
    pub up: bool,
    pub clients_version: Version,
    pub clients: Vec<ClientKey>,
    /// What a lookup decrypts with (after `publish_delay_ms`).
    pub published_version: Version,
    pub published: Vec<ClientKey>,
    pub allowlist_version: Version,
    pub allowlist: Vec<[u8; 32]>,
    /// remote hash → its `RemoteRef` and the public half of the key.
    pub keyring: BTreeMap<DestHash, (RemoteRef, [u8; 32])>,
    /// The static keys of the remotes this session has a live ECIES session
    /// with (one sent to, or one heard from): what A4 (F-4
    /// `allowlist.remove`) and A6 (`keyring.remove`) close and count.
    pub ecies: BTreeSet<[u8; 32]>,
    /// Which session of the router this is (a restarted node's or router's
    /// sessions get new ones): the remote end of an ECIES session kept in
    /// `ecies_epoch` (patch D3, [`SimNet::stale_sessions`]).
    pub epoch: u64,
    /// For each static key in `ecies`: the epoch of the remote session it
    /// was made with.
    ecies_epoch: BTreeMap<[u8; 32], u64>,
    /// The static keys this session heard from since its start or since
    /// A4 or A6 closed its session with them: a datagram to any other is a
    /// New Session (patch D3, [`SimNet::ns_limit`]).
    heard: BTreeSet<[u8; 32]>,
    /// When this session last took a New Session.
    last_ns_at: Option<u64>,
    /// remote hash → my seed for it and its public key (A10, E-13).
    pub streams: BTreeMap<DestHash, (Zeroizing<[u8; 32]>, [u8; 32])>,
}

/// i2pd takes a New Session at a Destination only when more than this
/// passed since the last one it took (`INCOMING_SESSIONS_MINIMAL_INTERVAL`).
pub const NS_INTERVAL_MS: u64 = 200;

/// One action handed to the simulated transport, without secrets (order
/// checks of ADR-025 decision 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionRecord {
    pub at: u64,
    pub node: usize,
    pub id: LocalId,
    pub kind: ActionKind,
    pub version: Option<Version>,
    /// A5, A6, A7: the remote's hash.
    pub remote: Option<DestHash>,
    /// A3: the number of keys; A4: of statics; A7: bytes.
    pub size: usize,
    /// A1: the role.
    pub role: Option<Role>,
    /// A5: the public half of the credential.
    pub cred: Option<[u8; 32]>,
}

/// A refusal of the simulated transport (E8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusalRecord {
    pub at: u64,
    pub node: usize,
    pub id: LocalId,
    pub action: ActionKind,
    pub reason: Refusal,
}

/// A send whose credential is not on the remote's published client list:
/// the lookup's LeaseSet does not decrypt (counted in `not_authorized`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffListLookup {
    pub at: u64,
    pub node: usize,
    pub id: LocalId,
    /// The remote's node and session.
    pub to_node: usize,
    pub to_id: LocalId,
}

/// A client list published (E3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Publication {
    pub at: u64,
    pub node: usize,
    pub id: LocalId,
    pub version: Version,
    /// The published client keys (public).
    pub keys: Vec<ClientKey>,
}

#[derive(Debug)]
pub struct SimNode {
    pub name: String,
    pub opts: NodeOptions,
    /// The Phase 3 alias of the node (its peers' `add_peer` hash).
    pub dest: Dest,
    pub npub: Npub,
    pub node: Option<Node>,
    pub events: Vec<NodeEvent>,
    /// The number of the last event it told.
    last_seq: i64,
    /// Those of all it told.
    told: BTreeSet<i64>,
    /// Whether every event it tells has its row (a test may have it keep
    /// fewer).
    pub keeps_all: bool,
    pub crashes: u32,
    /// The node's I2CP sessions (ADR-025): gone while it is down.
    pub sessions: BTreeMap<LocalId, SimSession>,
    /// Its lane 1 (where Phase 3 datagrams arrive).
    pub lane1: Option<LocalId>,
}

/// A datagram on its way.
#[derive(Debug, Clone)]
struct InFlight {
    from: usize,
    to: usize,
    local: LocalId,
    src: DestHash,
    kind: Kind,
    bytes: Vec<u8>,
    /// Between Phase 3 aliases: delivered whatever the receiver's sessions.
    legacy: bool,
    /// Through the contract: the sender's static key (the receiver's side
    /// of the ECIES session).
    src_static: Option<[u8; 32]>,
    /// The sender's session epoch.
    src_epoch: u64,
    /// A New Session: the sender had heard nothing from the receiver.
    ns: bool,
}

/// A router timer.
#[derive(Debug, Clone)]
enum Timer {
    /// The session's first lease: E5 up.
    Up { node: usize, id: LocalId },
    /// The floodfills have a client list: lookups see it
    /// ([`SimNet::stored_delay_ms`]).
    Stored {
        node: usize,
        id: LocalId,
        version: Version,
        keys: Vec<ClientKey>,
    },
    /// A client list read back: lookups see it, E3.
    Publish {
        node: usize,
        id: LocalId,
        version: Version,
        keys: Vec<ClientKey>,
    },
    /// An A8 or A9 reaches the floodfills and is answered (patch D10);
    /// `run`: the node's crashes when it was asked. A record on its way
    /// lands though its node is gone.
    Netdb {
        node: usize,
        run: u32,
        action: NetdbAction,
    },
}

type DropFilter = Box<dyn FnMut(&Sent) -> bool>;
type AnswerFilter = Box<dyn FnMut(usize, &Event) -> bool>;
type RefuseFilter = Box<dyn FnMut(usize, &Action) -> bool>;

pub struct SimNet {
    pub dir: PathBuf,
    _tmp: Option<tempfile::TempDir>,
    pub clock: ManualConvergenceClock,
    pub start_ms: u64,
    pub now: u64,
    pub nodes: Vec<SimNode>,
    queue: BTreeMap<(u64, u64), InFlight>,
    timers: BTreeMap<(u64, u64), Timer>,
    seq: u64,
    pub rng: Rng,
    pub faults: Faults,
    pub partitions: Vec<Partition>,
    pub log: Vec<Sent>,
    pub keep_log: bool,
    pub max_unit: usize,
    pub silent_drops: u64,
    pub refused: u64,
    pub lost: u64,
    /// Returns `true` to drop a datagram (tests that drop one fragment).
    pub drop_filter: Option<DropFilter>,
    /// See [`Self::without_sync`].
    no_sync: bool,
    /// See [`Self::go_on_after_errors`].
    goes_on: bool,
    /// Returns `true` to withhold one of the router's immediate answers
    /// from node `i` (a lost control answer: tests of the typed revocation
    /// result).
    pub answer_filter: Option<AnswerFilter>,
    /// `(owner, contact)` of Phase 3 pairs: the owner's router no longer
    /// holds the contact's key in its F-4 allowlist (E-5, fork patch 0021).
    /// The owner's sends to the contact get E2 (the owner's node is told,
    /// [`Node::on_send_refused`]); the contact's datagrams to the owner are
    /// dropped silently.
    pub revoked: BTreeSet<(usize, usize)>,
    /// Datagrams refused with E2 (Phase 3 pairs and the contract).
    pub status5: u64,
    /// The delay between A3 and the publication of its list (E3); 0: at
    /// once. The stand measured 6–7 s.
    pub publish_delay_ms: u64,
    /// When the floodfills have the list, if that is before the router has
    /// read it back (E3): a publication takes a second or two, its check five
    /// more, and at a start half a minute (Phase 5 patch P5.3).
    pub stored_delay_ms: Option<u64>,
    /// The delay between A1 and the session's first lease (E5).
    pub up_delay_ms: u64,
    /// Every action handed to the transport, without secrets.
    pub actions: Vec<ActionRecord>,
    /// Every E8.
    pub refusals: Vec<RefusalRecord>,
    /// E6 events.
    pub mismatches: u64,
    /// Sends whose remote was not found (no session with that b33).
    pub unresolved: u64,
    /// Sends whose credential is not on the remote's published client list
    /// (the LeaseSet cannot be decrypted: nothing sent, nothing reported).
    pub not_authorized: u64,
    /// Datagrams the receiving lane's F-4 allowlist dropped.
    pub f4_dropped: u64,
    /// Sends from a session that is not up yet.
    pub down_dropped: u64,
    /// `(node, id, A4 or A6, sessions_closed)` of every E4 and E9.
    pub closed: Vec<(usize, LocalId, ActionKind, u64)>,
    /// The most keys an A3 may hold (default 78, the bound of `inim-els`):
    /// a test lowers it to make a lane "full" with a few keys.
    pub max_clients: usize,
    /// Returns `true` to refuse one of node `i`'s actions A1 … A6 with E8
    /// `Control` (a router failure), nothing applied (tests of an
    /// interrupted credential rotation).
    pub refuse_filter: Option<RefuseFilter>,
    /// Every send counted in `not_authorized`.
    pub off_list: Vec<OffListLookup>,
    /// Every E3.
    pub publications: Vec<Publication>,
    /// Patch D3: a router keeps sending on the ECIES session it holds with a
    /// remote's static key after the remote's session restarted (a new
    /// epoch), so nothing of it is read there, whatever the remote sends,
    /// until A4 or A6 closes that session — i2pd replaces such a session
    /// only when it is older than 120 s (`ECIESX25519_RESTART_TIMEOUT`):
    /// the worse case. Off by default.
    pub stale_sessions: bool,
    /// Datagrams sent on such a stale session (dropped).
    pub stale_dropped: u64,
    /// Patch D3: a session takes a New Session (a datagram from a sender
    /// that had heard nothing from it) only when more than
    /// [`NS_INTERVAL_MS`] passed since the last one it took; any other is
    /// dropped, as i2pd does. Off by default.
    pub ns_limit: bool,
    /// New Sessions dropped by that limit.
    pub ns_dropped: u64,
    /// The floodfills of the request boxes (patch D10).
    pub netdb: SimNetdb,
    /// By node: actions on the network database under way, and the most there
    /// were (Phase 5 patch 2).
    pub netdb_load: BTreeMap<usize, (usize, usize)>,
    /// Every datagram handed to a node on a resolved session: (time, from,
    /// to) (patch D3: when a node first heard from another).
    pub delivered: Vec<(u64, usize, usize)>,
    epochs: u64,
}

impl std::fmt::Debug for SimNet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SimNet")
            .field("now", &self.now)
            .field("nodes", &self.nodes.len())
            .finish_non_exhaustive()
    }
}

fn wall_now_ms() -> u64 {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    ms - ms % 1000
}

fn datagram_kind(k: Kind) -> DatagramKind {
    match k {
        Kind::D2 => DatagramKind::D2,
        Kind::D3 => DatagramKind::D3,
    }
}

fn record(at: u64, node: usize, a: &Action) -> ActionRecord {
    let (version, remote, size, role) = match a {
        Action::OpenDestination { role, .. } => (None, None, 0, Some(*role)),
        Action::CloseDestination { .. } => (None, None, 0, None),
        Action::SetClients { version, keys, .. } => (Some(*version), None, keys.len(), None),
        Action::SetAllowlist {
            version, statics, ..
        } => (Some(*version), None, statics.len(), None),
        Action::SetCredential { remote, .. } => (None, Some(remote.hash()), 0, None),
        Action::ClearCredential { remote_hash, .. } => (None, Some(*remote_hash), 0, None),
        Action::Send { to, bytes, .. } => (None, Some(*to), bytes.len(), None),
        Action::SetStreamPeer { remote, .. } => (None, Some(remote.hash()), 0, None),
        Action::ClearStreamPeer { remote_hash, .. } => (None, Some(*remote_hash), 0, None),
    };
    let cred = match a {
        Action::SetCredential { key, .. } => Some(x25519_public(key)),
        _ => None,
    };
    ActionRecord {
        at,
        node,
        id: a.id(),
        kind: a.kind(),
        version,
        remote,
        size,
        role,
        cred,
    }
}

impl SimNet {
    /// A network of fresh nodes under a temporary directory, every node a
    /// Phase 3 peer of every other.
    pub fn new(names: &[&str], seed: u64) -> Result<SimNet> {
        Self::fresh(names, seed, true)
    }

    /// A network of fresh nodes that know nobody (contacts by enrollment).
    pub fn unpaired(names: &[&str], seed: u64) -> Result<SimNet> {
        Self::fresh(names, seed, false)
    }

    /// [`SimNet::unpaired`] starting tomorrow (UTC) at `ms` after midnight:
    /// the request box lives by the UTC day (patch D10). Tomorrow, for the
    /// engine makes KeyPackages by the machine's clock: valid from now for
    /// 30 days, so a test has about 28 days.
    pub fn unpaired_at(names: &[&str], seed: u64, ms: u64) -> Result<SimNet> {
        let now = wall_now_ms();
        Self::fresh_at(names, seed, false, now - now % 86_400_000 + 86_400_000 + ms)
    }

    fn fresh(names: &[&str], seed: u64, paired: bool) -> Result<SimNet> {
        Self::fresh_at(names, seed, paired, wall_now_ms())
    }

    fn fresh_at(names: &[&str], seed: u64, paired: bool, start_ms: u64) -> Result<SimNet> {
        let tmp = tempfile::tempdir().map_err(|e| NodeError::Db(e.to_string()))?;
        let dir = tmp.path().to_owned();
        let mut net = SimNet::in_dir_with(&dir, names, seed, start_ms, paired)?;
        net._tmp = Some(tmp);
        Ok(net)
    }

    /// A network whose node files live in `dir` (kept), starting at wall
    /// time `start_ms`. Reopening the same `dir` reopens the same nodes.
    pub fn in_dir(dir: &Path, names: &[&str], seed: u64, start_ms: u64) -> Result<SimNet> {
        Self::in_dir_with(dir, names, seed, start_ms, true)
    }

    fn in_dir_with(
        dir: &Path,
        names: &[&str],
        seed: u64,
        start_ms: u64,
        paired: bool,
    ) -> Result<SimNet> {
        let clock = ManualConvergenceClock::new(1_000, start_ms);
        let mut net = SimNet {
            dir: dir.to_owned(),
            _tmp: None,
            clock,
            start_ms,
            now: start_ms,
            nodes: Vec::new(),
            queue: BTreeMap::new(),
            timers: BTreeMap::new(),
            seq: 0,
            rng: Rng::new(seed),
            faults: Faults {
                base_delay_ms: DEFAULT_ONE_WAY_MS,
                ..Faults::default()
            },
            partitions: Vec::new(),
            log: Vec::new(),
            keep_log: true,
            max_unit: 0,
            silent_drops: 0,
            refused: 0,
            lost: 0,
            drop_filter: None,
            no_sync: false,
            goes_on: false,
            answer_filter: None,
            revoked: BTreeSet::new(),
            status5: 0,
            publish_delay_ms: 0,
            stored_delay_ms: None,
            up_delay_ms: 0,
            actions: Vec::new(),
            refusals: Vec::new(),
            mismatches: 0,
            unresolved: 0,
            not_authorized: 0,
            f4_dropped: 0,
            down_dropped: 0,
            closed: Vec::new(),
            max_clients: MAX_CLIENT_KEYS,
            refuse_filter: None,
            off_list: Vec::new(),
            publications: Vec::new(),
            stale_sessions: false,
            stale_dropped: 0,
            ns_limit: false,
            ns_dropped: 0,
            netdb: SimNetdb::default(),
            netdb_load: BTreeMap::new(),
            delivered: Vec::new(),
            epochs: 0,
        };
        for name in names {
            net.add_node(name)?;
        }
        if paired {
            let all: Vec<(Npub, Dest)> = net.nodes.iter().map(|n| (n.npub, n.dest)).collect();
            for i in 0..net.nodes.len() {
                for (npub, dest) in &all {
                    if *npub != net.nodes[i].npub {
                        let now = net.now;
                        net.node(i).add_peer(*npub, *dest, now)?;
                    }
                }
            }
        }
        Ok(net)
    }

    fn add_node(&mut self, name: &str) -> Result<usize> {
        let nostr = key_of(&format!("nostr/{name}"));
        let signer =
            inim_mls::NostrProofSigner::new(&nostr).map_err(|_| NodeError::Refused("key"))?;
        let npub: Npub = signer
            .member_id()
            .as_slice()
            .try_into()
            .map_err(|_| NodeError::Refused("key"))?;
        let dest: Dest = Sha256::digest(format!("dest/{name}").as_bytes()).into();
        let clock: Arc<dyn ConvergenceClock> = Arc::new(self.clock.clone());
        let opts = NodeOptions {
            inim_db: self.dir.join(format!("{name}.inim.db")),
            engine_db: self.dir.join(format!("{name}.engine.db")),
            root: key_of(&format!("root/{name}")),
            nostr_secret: nostr,
            clock: Some(clock),
            // no budget of the engine runs out because the machine is busy;
            // where one is to: `slow_engine`
            monotonic: Some(Arc::new(SteppingClock::new(0))),
            lane_keys: LANE_KEYS,
            lane_idle_s: crate::LANE_IDLE_S,
            look_at_files: false,
            streams: false,
            event_row: Some(event_row()),
        };
        self.nodes.push(SimNode {
            name: name.to_owned(),
            opts,
            dest,
            npub,
            node: None,
            events: Vec::new(),
            last_seq: 0,
            told: BTreeSet::new(),
            keeps_all: true,
            crashes: 0,
            sessions: BTreeMap::new(),
            lane1: None,
        });
        let i = self.nodes.len() - 1;
        let o = &self.nodes[i].opts;
        if !o.inim_db.exists() && !o.engine_db.exists() {
            self.empty_databases(i)?;
        }
        self.start(i)?;
        Ok(i)
    }

    /// The two databases of a new node, with their schemas and nothing else:
    /// made once per name in a test process, then copied. The engine's
    /// migrations over SQLCipher were most of the time of rows that make
    /// many networks (patch D10).
    ///
    /// In a thread of their own, that has its random bytes by its name: what is in
    /// them, and what the test goes on with, is then the same whichever test of
    /// the process comes first (docs/plans/ci-seeds.md).
    fn empty_databases(&self, i: usize) -> Result<()> {
        let n = &self.nodes[i];
        let (name, o, now) = (&n.name, &n.opts, self.now);
        let named = std::thread::Builder::new().name(format!("once {name}"));
        std::thread::scope(|s| {
            let made = named.spawn_scoped(s, || Self::made_once(name, o, now));
            made.map_err(|e| NodeError::Db(e.to_string()))?
                .join()
                .unwrap_or(Err(NodeError::Refused("sim")))
        })
    }

    fn made_once(name: &str, o: &NodeOptions, now: u64) -> Result<()> {
        type Files = [Vec<u8>; 2];
        static MADE: Mutex<BTreeMap<String, Files>> = Mutex::new(BTreeMap::new());
        let paths = [&o.inim_db, &o.engine_db];
        let io = |e: std::io::Error| NodeError::Db(e.to_string());
        let mut made = MADE.lock().map_err(|_| NodeError::Refused("sim"))?;
        if let Some(files) = made.get(name) {
            for (p, b) in paths.iter().zip(files) {
                std::fs::write(p, b).map_err(io)?;
            }
            return Ok(());
        }
        drop(Db::open(&o.inim_db, &o.root, now / 1000)?);
        drop(Host::open_with(
            &o.engine_db,
            &o.root,
            &o.nostr_secret,
            o.clock.clone(),
            o.monotonic.clone(),
        )?);
        for p in paths {
            // closed: nothing is left beside the file itself
            let mut wal = p.clone().into_os_string();
            wal.push("-wal");
            if std::fs::metadata(&wal).is_ok_and(|m| m.len() > 0) {
                return Ok(());
            }
        }
        let read = |p| std::fs::read(p).map_err(io);
        made.insert(name.to_owned(), [read(paths[0])?, read(paths[1])?]);
        Ok(())
    }

    pub fn idx(&self, name: &str) -> usize {
        self.nodes
            .iter()
            .position(|n| n.name == name)
            .unwrap_or_else(|| panic!("no node {name}"))
    }

    pub fn npub(&self, name: &str) -> Npub {
        self.nodes[self.idx(name)].npub
    }

    /// The running node `i`.
    pub fn node(&mut self, i: usize) -> &mut Node {
        self.nodes[i]
            .node
            .as_mut()
            .unwrap_or_else(|| panic!("node {i} is down"))
    }

    pub fn n(&mut self, name: &str) -> &mut Node {
        let i = self.idx(name);
        self.node(i)
    }

    pub fn is_up(&self, i: usize) -> bool {
        self.nodes[i].node.is_some()
    }

    /// The sessions of node `name` in the simulated router.
    pub fn sessions(&self, name: &str) -> &BTreeMap<LocalId, SimSession> {
        &self.nodes[self.idx(name)].sessions
    }

    /// The session of node `name` for its local Destination of `role`.
    pub fn session_of(&self, name: &str, role: Role) -> Option<(LocalId, &SimSession)> {
        self.sessions(name)
            .iter()
            .find(|(_, s)| s.role == role)
            .map(|(id, s)| (*id, s))
    }

    /// Restarts node `name` with one lane holding at most `keys` keys
    /// (ADR-023 with a test-only lane size).
    pub fn set_lane_keys(&mut self, name: &str, keys: usize) -> Result<()> {
        let i = self.idx(name);
        self.nodes[i].opts.lane_keys = keys;
        self.restart(i)
    }

    /// The seconds an extra lane of `name` stays open with no peer (a
    /// restart of that node, as `set_lane_keys`).
    pub fn set_lane_idle(&mut self, name: &str, secs: u64) -> Result<()> {
        let i = self.idx(name);
        self.nodes[i].opts.lane_idle_s = secs;
        self.restart(i)
    }

    /// Opens node `i` from its files (H4 resume happens inside).
    pub fn start(&mut self, i: usize) -> Result<()> {
        if !self.nodes[i].opts.inim_db.exists() {
            // a new device
            self.nodes[i].last_seq = 0;
            self.nodes[i].told.clear();
        }
        let mut node = Node::open(&self.nodes[i].opts, self.now)?;
        if self.no_sync {
            node.no_sync_for_test();
        }
        self.nodes[i].node = Some(node);
        self.collect(i);
        Ok(())
    }

    /// From now on nobody asks another member for what it lacks: what an
    /// author does alone.
    pub fn without_sync(&mut self) {
        self.no_sync = true;
        for n in &mut self.nodes {
            if let Some(n) = n.node.as_mut() {
                n.no_sync_for_test();
            }
        }
    }

    /// Drops node `i` and every handle it holds, finishing nothing; its
    /// I2CP sessions end with it.
    pub fn crash(&mut self, i: usize) {
        if let Some(mut n) = self.nodes[i].node.take() {
            let told = n.take_numbered_events();
            self.told(i, told);
        }
        self.nodes[i].crashes += 1;
        self.nodes[i].sessions.clear();
        self.timers.retain(|_, t| match t {
            Timer::Up { node, .. } | Timer::Stored { node, .. } | Timer::Publish { node, .. } => {
                *node != i
            }
            Timer::Netdb { node, action, .. } => {
                *node != i || matches!(action, NetdbAction::Publish { .. })
            }
        });
    }

    pub fn restart(&mut self, i: usize) -> Result<()> {
        self.crash(i);
        self.start(i)
    }

    /// Node `name`'s router restarts while the node runs on (patch D3): each
    /// of its sessions goes down (E5 down), loses its ECIES sessions and
    /// gets a new epoch, and comes up again `up_delay_ms` (at least 1 s)
    /// later with its desired state, which the transport restores (E5 up,
    /// then E3 of its list after `publish_delay_ms`).
    pub fn bounce(&mut self, name: &str) -> Result<()> {
        let i = self.idx(name);
        let ids: Vec<LocalId> = self.nodes[i].sessions.keys().copied().collect();
        let back = self.now + self.up_delay_ms.max(1_000);
        for id in ids {
            self.epochs += 1;
            let epoch = self.epochs;
            if let Some(s) = self.nodes[i].sessions.get_mut(&id) {
                s.up = false;
                s.ecies.clear();
                s.ecies_epoch.clear();
                s.heard.clear();
                s.last_ns_at = None;
                s.epoch = epoch;
            }
            self.schedule(back, Timer::Up { node: i, id });
            if self.nodes[i].node.is_some() {
                let now = self.now;
                let r = self
                    .node(i)
                    .on_transport_event(Event::DestinationState { id, up: false }, now);
                self.after_call(i, r)?;
            }
        }
        Ok(())
    }

    /// Restarts node `name` with an engine whose monotonic clock advances
    /// `step_ms` at every reading: each of MDK's work budgets (500 ms per
    /// background slice, 250 ms per foreground peel) runs out after a few
    /// readings, as on a slow or loaded machine (row V13).
    pub fn slow_engine(&mut self, name: &str, step_ms: u64) -> Result<()> {
        let i = self.idx(name);
        self.nodes[i].opts.monotonic = Some(Arc::new(SteppingClock::new(step_ms)));
        self.restart(i)
    }

    fn dest_index(&self, d: &Dest) -> Option<usize> {
        self.nodes.iter().position(|n| &n.dest == d)
    }

    fn partitioned(&self, a: usize, b: usize) -> bool {
        self.partitions.iter().any(|p| {
            self.now >= p.from_ms
                && self.now < p.until_ms
                && (p.side.contains(&a) != p.side.contains(&b))
        })
    }

    /// The session with this b33 (signing key), of a running node.
    fn resolve(&self, signing: &[u8; 32]) -> Option<(usize, LocalId)> {
        self.nodes.iter().enumerate().find_map(|(j, n)| {
            n.sessions
                .iter()
                .find(|(_, s)| &s.signing == signing)
                .map(|(id, _)| (j, *id))
        })
    }

    fn refuse(&mut self, i: usize, id: LocalId, action: ActionKind, reason: Refusal) -> Event {
        self.refuse_v(i, id, action, None, reason)
    }

    /// E8 naming the remote of a refused A5, A6 or A7 (ADR-025, owner
    /// decision 2026-12-20), as the transport does.
    fn refuse_r(
        &mut self,
        i: usize,
        id: LocalId,
        action: ActionKind,
        remote: Dest,
        reason: Refusal,
    ) -> Event {
        let mut e = self.refuse_v(i, id, action, None, reason);
        if let Event::Refused { remote: r, .. } = &mut e {
            *r = Some(remote);
        }
        e
    }

    /// E8 with the version of the refused A3 or A4.
    fn refuse_v(
        &mut self,
        i: usize,
        id: LocalId,
        action: ActionKind,
        version: Option<Version>,
        reason: Refusal,
    ) -> Event {
        self.refusals.push(RefusalRecord {
            at: self.now,
            node: i,
            id,
            action,
            reason: reason.clone(),
        });
        Event::Refused {
            id,
            action,
            version,
            reason,
            remote: None,
        }
    }

    fn schedule(&mut self, at: u64, t: Timer) {
        self.seq += 1;
        self.timers.insert((at, self.seq), t);
    }

    /// Publishes a client list of `id` of node `i` now (lookups see it) and
    /// returns E3.
    fn publish(
        &mut self,
        i: usize,
        id: LocalId,
        version: Version,
        keys: Vec<ClientKey>,
    ) -> Option<Event> {
        let s = self.nodes[i].sessions.get(&id)?;
        if version < s.published_version {
            return None;
        }
        self.store(i, id, version, keys.clone());
        self.publications.push(Publication {
            at: self.now,
            node: i,
            id,
            version,
            keys,
        });
        Some(Event::LeaseSetVerified { id, version })
    }

    /// The floodfills have the list, unless they have a newer one.
    fn store(&mut self, i: usize, id: LocalId, version: Version, keys: Vec<ClientKey>) {
        if let Some(s) = self.nodes[i].sessions.get_mut(&id)
            && version >= s.published_version
        {
            s.published = keys;
            s.published_version = version;
        }
    }

    /// A client list goes out: when the floodfills have it, and when it is
    /// read back.
    fn publishes(&mut self, node: usize, id: LocalId, version: Version, keys: Vec<ClientKey>) {
        if let Some(d) = self.stored_delay_ms {
            let keys = keys.clone();
            self.schedule(
                self.now + d,
                Timer::Stored {
                    node,
                    id,
                    version,
                    keys,
                },
            );
        }
        self.schedule(
            self.now + self.publish_delay_ms,
            Timer::Publish {
                node,
                id,
                version,
                keys,
            },
        );
    }

    /// A state action (A1 … A6) applied to node `i`'s sessions; the
    /// router's answers are pushed to `answers`.
    fn apply(&mut self, i: usize, a: Action, answers: &mut Vec<Event>) {
        let now = self.now;
        if let Some(f) = self.refuse_filter.as_mut()
            && f(i, &a)
        {
            let version = match &a {
                Action::SetClients { version, .. } | Action::SetAllowlist { version, .. } => {
                    Some(*version)
                }
                _ => None,
            };
            let mut e = self.refuse_v(
                i,
                a.id(),
                a.kind(),
                version,
                Refusal::Control("injected".into()),
            );
            if let Event::Refused { remote, .. } = &mut e {
                *remote = a.remote();
            }
            answers.push(e);
            return;
        }
        match a {
            Action::OpenDestination { id, role, keys } => {
                if !role.supported() {
                    let e = self.refuse(i, id, ActionKind::A1, Refusal::RoleNotSupported);
                    answers.push(e);
                    return;
                }
                let Some(ls) = keys.x25519_ls_key().copied() else {
                    let e = self.refuse(i, id, ActionKind::A1, Refusal::NoX25519Key);
                    answers.push(e);
                    return;
                };
                if let Some(s) = self.nodes[i].sessions.get(&id) {
                    if !s.keys.same_as(&keys) {
                        let e = self.refuse(i, id, ActionKind::A1, Refusal::OtherKeys);
                        answers.push(e);
                    }
                    return;
                }
                let dest = keys.local_keys().destination().clone();
                let up = self.up_delay_ms == 0;
                let session = SimSession {
                    role,
                    hash: dest.ident_hash(),
                    signing: dest.signing_key(),
                    ls_public: x25519_public(&ls),
                    up,
                    clients_version: 0,
                    clients: Vec::new(),
                    published_version: 0,
                    published: Vec::new(),
                    allowlist_version: 0,
                    allowlist: Vec::new(),
                    keyring: BTreeMap::new(),
                    ecies: BTreeSet::new(),
                    epoch: self.epochs + 1,
                    ecies_epoch: BTreeMap::new(),
                    heard: BTreeSet::new(),
                    last_ns_at: None,
                    streams: BTreeMap::new(),
                    keys,
                };
                self.epochs += 1;
                self.nodes[i].sessions.insert(id, session);
                if role == (Role::Lane { n: 1 }) {
                    self.nodes[i].lane1 = Some(id);
                }
                if up {
                    answers.push(Event::DestinationState { id, up: true });
                } else {
                    let at = now + self.up_delay_ms;
                    self.schedule(at, Timer::Up { node: i, id });
                }
            }
            Action::CloseDestination { id } => {
                if self.nodes[i].sessions.remove(&id).is_some() {
                    answers.push(Event::DestinationState { id, up: false });
                }
            }
            Action::SetClients { id, version, keys } => {
                let Some(s) = self.nodes[i].sessions.get(&id) else {
                    let e = self.refuse_v(i, id, ActionKind::A3, Some(version), Refusal::UnknownId);
                    answers.push(e);
                    return;
                };
                if keys.len() > self.max_clients {
                    let e =
                        self.refuse_v(i, id, ActionKind::A3, Some(version), Refusal::TooManyKeys);
                    answers.push(e);
                    return;
                }
                let distinct: BTreeSet<&ClientKey> = keys.iter().collect();
                let bad = distinct.len() != keys.len()
                    || keys
                        .iter()
                        .any(|k| !is_usable_x25519(k) || *k == s.ls_public);
                if bad {
                    let e = self.refuse_v(i, id, ActionKind::A3, Some(version), Refusal::BadKey);
                    answers.push(e);
                    return;
                }
                if version <= s.clients_version {
                    return;
                }
                let up = s.up;
                if let Some(s) = self.nodes[i].sessions.get_mut(&id) {
                    s.clients = keys.clone();
                    s.clients_version = version;
                }
                if self.publish_delay_ms == 0 && up {
                    if let Some(e) = self.publish(i, id, version, keys) {
                        answers.push(e);
                    }
                } else if up {
                    self.publishes(i, id, version, keys);
                }
                // Not up yet: published with the first lease (ADR-025
                // amendment item 3).
            }
            Action::SetAllowlist {
                id,
                version,
                statics,
            } => {
                let Some(s) = self.nodes[i].sessions.get_mut(&id) else {
                    let e = self.refuse_v(i, id, ActionKind::A4, Some(version), Refusal::UnknownId);
                    answers.push(e);
                    return;
                };
                if !s.role.allowlist() {
                    let e =
                        self.refuse_v(i, id, ActionKind::A4, Some(version), Refusal::NoAllowlist);
                    answers.push(e);
                    return;
                }
                if version <= s.allowlist_version {
                    return;
                }
                // F-4: no session with a key off the allowlist (patch 0021).
                let before = s.ecies.len();
                s.ecies.retain(|k| statics.contains(k));
                s.ecies_epoch.retain(|k, _| statics.contains(k));
                s.heard.retain(|k| statics.contains(k));
                let closed = (before - s.ecies.len()) as u64;
                s.allowlist = statics;
                s.allowlist_version = version;
                self.closed.push((i, id, ActionKind::A4, closed));
                answers.push(Event::AllowlistApplied {
                    id,
                    version,
                    sessions_closed: closed,
                });
            }
            Action::SetCredential { id, remote, key } => {
                if !self.nodes[i].sessions.contains_key(&id) {
                    let e = self.refuse_r(i, id, ActionKind::A5, remote.hash(), Refusal::UnknownId);
                    answers.push(e);
                    return;
                }
                // The A5 rule agreed for ADR-025: at least one type-4 key,
                // at most 16 keys.
                if remote.x25519_statics().is_empty() {
                    let e =
                        self.refuse_r(i, id, ActionKind::A5, remote.hash(), Refusal::NoX25519Key);
                    answers.push(e);
                    return;
                }
                if remote.statics.len() > MAX_REMOTE_KEYS {
                    let e =
                        self.refuse_r(i, id, ActionKind::A5, remote.hash(), Refusal::TooManyKeys);
                    answers.push(e);
                    return;
                }
                let public = x25519_public(&key);
                if let Some(s) = self.nodes[i].sessions.get_mut(&id) {
                    s.keyring.insert(remote.hash(), (remote, public));
                }
            }
            Action::ClearCredential { id, remote_hash } => {
                let Some(s) = self.nodes[i].sessions.get_mut(&id) else {
                    let e = self.refuse_r(i, id, ActionKind::A6, remote_hash, Refusal::UnknownId);
                    answers.push(e);
                    return;
                };
                let removed = s.keyring.remove(&remote_hash);
                let existed = removed.is_some();
                // `keyring.remove` closes the sessions keyed by the remote's
                // statics: before − after of `ecies_sessions`.
                let before = s.ecies.len();
                if let Some((remote, _)) = removed {
                    let statics = remote.x25519_statics();
                    s.ecies.retain(|k| !statics.contains(k));
                    s.ecies_epoch.retain(|k, _| !statics.contains(k));
                    s.heard.retain(|k| !statics.contains(k));
                }
                let closed = (before - s.ecies.len()) as u64;
                self.closed.push((i, id, ActionKind::A6, closed));
                answers.push(Event::CredentialCleared {
                    id,
                    remote_hash,
                    existed,
                    sessions_closed: closed,
                });
            }
            Action::SetStreamPeer {
                id,
                remote,
                own_seed,
                peer_key,
            } => {
                let Some(s) = self.nodes[i].sessions.get_mut(&id) else {
                    return;
                };
                let keys = (own_seed, peer_key);
                if s.streams.get(&remote.hash()) != Some(&keys) {
                    s.streams.insert(remote.hash(), keys);
                    answers.push(Event::StreamPeer {
                        id,
                        remote_hash: remote.hash(),
                        state: StreamState::Ready,
                    });
                }
            }
            Action::ClearStreamPeer { id, remote_hash } => {
                if let Some(s) = self.nodes[i].sessions.get_mut(&id) {
                    s.streams.remove(&remote_hash);
                }
            }
            Action::Send { .. } => {}
        }
    }

    /// The faults every datagram meets on its way (the same draws, in the
    /// same order, as in Phase 3).
    fn transmit(&mut self, sent: Sent, flight: InFlight) {
        let (i, to) = (flight.from, flight.to);
        if let Some(f) = self.drop_filter.as_mut()
            && f(&sent)
        {
            self.lost += 1;
            return;
        }
        if self.partitioned(i, to) || self.rng.unit() < self.faults.loss {
            self.lost += 1;
            return;
        }
        let copies = if self.rng.unit() < self.faults.dup {
            2
        } else {
            1
        };
        for _ in 0..copies {
            let delay = self.faults.base_delay_ms + self.rng.below(self.faults.jitter_ms + 1);
            self.seq += 1;
            self.queue
                .insert((self.now + delay, self.seq), flight.clone());
        }
    }

    /// A7 between Phase 3 aliases (unchanged from Phase 3).
    fn send_legacy(
        &mut self,
        i: usize,
        id: LocalId,
        to: Dest,
        kind: Kind,
        bytes: Vec<u8>,
        answers: &mut Vec<Event>,
    ) {
        let to_idx = self.dest_index(&to);
        self.max_unit = self.max_unit.max(bytes.len());
        let sent = Sent {
            at: self.now,
            from: i,
            to: to_idx,
            kind: datagram_kind(kind),
            bytes,
            local_from: id,
            local_to: to_idx.and_then(|j| self.nodes[j].lane1),
        };
        if self.keep_log {
            self.log.push(sent.clone());
        }
        if sent.bytes.len() > I2CP_MAX_PAYLOAD {
            self.refused += 1;
            return;
        }
        if sent.bytes.len() >= GARLIC_SILENT_DROP_FROM {
            self.silent_drops += 1;
            return;
        }
        let Some(j) = to_idx else {
            self.lost += 1;
            return;
        };
        if self.revoked.contains(&(i, j)) {
            self.status5 += 1;
            answers.push(Event::SendRefused { id, to });
            return;
        }
        if self.revoked.contains(&(j, i)) {
            self.lost += 1;
            return;
        }
        let flight = InFlight {
            from: i,
            to: j,
            local: self.nodes[j].lane1.unwrap_or(1),
            src: self.nodes[i].dest,
            kind,
            bytes: sent.bytes.clone(),
            legacy: true,
            src_static: None,
            src_epoch: 0,
            ns: false,
        };
        self.transmit(sent, flight);
    }

    /// A7 through the contract (ADR-025): E8, E2, resolution, client
    /// authorisation, E6, the receiver's F-4, then the network.
    fn send_contract(
        &mut self,
        i: usize,
        id: LocalId,
        to: Dest,
        kind: Kind,
        bytes: Vec<u8>,
        answers: &mut Vec<Event>,
    ) {
        let Some(s) = self.nodes[i].sessions.get(&id) else {
            let e = self.refuse_r(i, id, ActionKind::A7, to, Refusal::UnknownId);
            answers.push(e);
            return;
        };
        if bytes.len() > MAX_DATAGRAM {
            let e = self.refuse_r(i, id, ActionKind::A7, to, Refusal::TooLarge);
            answers.push(e);
            return;
        }
        let Some((remote, cred)) = s.keyring.get(&to).cloned() else {
            let e = self.refuse_r(i, id, ActionKind::A7, to, Refusal::UnknownRemote);
            answers.push(e);
            return;
        };
        // Amendment item 2: E2 before sending when the allowlist of a lane
        // does not hold every type-4 static of the remote.
        if s.role.allowlist()
            && !remote
                .x25519_statics()
                .iter()
                .all(|k| s.allowlist.contains(k))
        {
            self.status5 += 1;
            answers.push(Event::SendRefused { id, to });
            return;
        }
        if !s.up {
            self.down_dropped += 1;
            return;
        }
        let (src, src_static) = (s.hash, s.ls_public);
        let Some((j, l)) = self.resolve(&remote.signing) else {
            self.unresolved += 1;
            return;
        };
        let t = &self.nodes[j].sessions[&l];
        if !t.up {
            self.unresolved += 1;
            return;
        }
        if !t.published.contains(&cred) {
            // The LeaseSet does not decrypt with this key.
            self.not_authorized += 1;
            self.off_list.push(OffListLookup {
                at: self.now,
                node: i,
                id,
                to_node: j,
                to_id: l,
            });
            return;
        }
        if t.hash != remote.hash() || !remote.x25519_statics().contains(&t.ls_public) {
            self.mismatches += 1;
            answers.push(Event::PeerKeyMismatch {
                id,
                remote_hash: to,
            });
            return;
        }
        if t.role.allowlist() && !t.allowlist.contains(&src_static) {
            self.f4_dropped += 1;
            return;
        }
        let (peer_static, peer_epoch) = (t.ls_public, t.epoch);
        let src_epoch = self.nodes[i].sessions.get(&id).map_or(0, |s| s.epoch);
        let ns = !self.nodes[i]
            .sessions
            .get(&id)
            .is_some_and(|s| s.heard.contains(&peer_static));
        if self.stale_sessions
            && self.nodes[i]
                .sessions
                .get(&id)
                .and_then(|s| s.ecies_epoch.get(&peer_static))
                .is_some_and(|e| *e != peer_epoch)
        {
            // sent on a session the remote's new router cannot read
            self.stale_dropped += 1;
            return;
        }
        if let Some(s) = self.nodes[i].sessions.get_mut(&id) {
            s.ecies.insert(peer_static);
            s.ecies_epoch.entry(peer_static).or_insert(peer_epoch);
        }
        self.max_unit = self.max_unit.max(bytes.len());
        let sent = Sent {
            at: self.now,
            from: i,
            to: Some(j),
            kind: datagram_kind(kind),
            bytes,
            local_from: id,
            local_to: Some(l),
        };
        if self.keep_log {
            self.log.push(sent.clone());
        }
        let flight = InFlight {
            from: i,
            to: j,
            local: l,
            src,
            kind,
            bytes: sent.bytes.clone(),
            legacy: false,
            src_static: Some(src_static),
            src_epoch,
            ns,
        };
        self.transmit(sent, flight);
    }

    /// Takes node `i`'s actions and events into the network; the router's
    /// answers go back to the node at once.
    pub fn collect(&mut self, i: usize) {
        let Some(node) = self.nodes[i].node.as_mut() else {
            return;
        };
        let actions = node.take_actions();
        let evs = node.take_numbered_events();
        let netdb = node.take_netdb_actions();
        self.told(i, evs);
        for action in netdb {
            let load = self.netdb_load.entry(i).or_default();
            load.0 += 1;
            load.1 = load.1.max(load.0);
            let at = self.now + self.netdb.delay_ms + self.rng.below(self.netdb.jitter_ms + 1);
            let run = self.nodes[i].crashes;
            self.schedule(
                at,
                Timer::Netdb {
                    node: i,
                    run,
                    action,
                },
            );
        }
        let mut answers: Vec<Event> = Vec::new();
        for a in actions {
            self.actions.push(record(self.now, i, &a));
            match a {
                Action::Send {
                    id,
                    to,
                    kind,
                    bytes,
                } => {
                    if self.dest_index(&to).is_some() {
                        self.send_legacy(i, id, to, kind, bytes, &mut answers);
                    } else {
                        self.send_contract(i, id, to, kind, bytes, &mut answers);
                    }
                }
                other => self.apply(i, other, &mut answers),
            }
        }
        // The router answers at once; the node may act on it (and emits
        // nothing more to a refused peer).
        let mut seen_e2: BTreeSet<(LocalId, Dest)> = BTreeSet::new();
        for ev in answers {
            if self.nodes[i].node.is_none() {
                break;
            }
            if let Event::SendRefused { id, to } = &ev
                && !seen_e2.insert((*id, *to))
            {
                continue;
            }
            if let Some(f) = self.answer_filter.as_mut()
                && f(i, &ev)
            {
                continue;
            }
            let now = self.now;
            let r = self.node(i).on_transport_event(ev, now);
            let _ = self.after_call(i, r);
        }
    }

    /// Hands `action` to node `name`'s transport as if the node had emitted
    /// it (tests of the contract itself; the node's own desired state is
    /// emitted again by its next start, ADR-025 decision 3).
    pub fn submit(&mut self, name: &str, action: Action) {
        let i = self.idx(name);
        let mut answers = Vec::new();
        self.actions.push(record(self.now, i, &action));
        match action {
            Action::Send {
                id,
                to,
                kind,
                bytes,
            } => {
                if self.dest_index(&to).is_some() {
                    self.send_legacy(i, id, to, kind, bytes, &mut answers);
                } else {
                    self.send_contract(i, id, to, kind, bytes, &mut answers);
                }
            }
            other => self.apply(i, other, &mut answers),
        }
        for ev in answers {
            if self.nodes[i].node.is_none() {
                break;
            }
            let now = self.now;
            let r = self.node(i).on_transport_event(ev, now);
            let _ = self.after_call(i, r);
        }
    }

    /// `from` opens a stream to `to`, as the stream plane will (E13.3): there is
    /// a connection if each holds the key the other one uses, else both are
    /// told that it is the key; one that has nothing for the other does not
    /// answer. `None`: `from` was given no keys for `to`.
    pub fn try_stream(&mut self, from: &str, to: &str) -> Option<StreamState> {
        let (a, b) = (self.idx(from), self.idx(to));
        let side = |net: &SimNet, i: usize, j: usize| {
            net.nodes[i].sessions.iter().find_map(|(id, s)| {
                let (h, k) = (s.streams.iter())
                    .find(|(h, _)| net.nodes[j].sessions.values().any(|o| o.hash == **h))?;
                Some((*id, *h, k.clone()))
            })
        };
        let (id, hash, (seed, of_b)) = side(self, a, b)?;
        let other = side(self, b, a);
        let (one, two) = match &other {
            None => (StreamState::Refused(StreamRefusal::NoAnswer), None),
            Some((_, _, (their_seed, of_a))) => {
                let fits = crate::db::public_of(&seed) == *of_a
                    && crate::db::public_of(their_seed) == of_b;
                let s = if fits {
                    StreamState::Connected
                } else {
                    StreamState::Refused(StreamRefusal::Key)
                };
                (s, Some(s))
            }
        };
        self.tell_stream(a, id, hash, one);
        if let (Some((id, hash, _)), Some(s)) = (other, two) {
            self.tell_stream(b, id, hash, s);
        }
        Some(one)
    }

    /// E12 for node `i`.
    pub fn tell_stream(
        &mut self,
        i: usize,
        id: LocalId,
        remote_hash: DestHash,
        state: StreamState,
    ) {
        if self.nodes[i].node.is_none() {
            return;
        }
        let now = self.now;
        let ev = Event::StreamPeer {
            id,
            remote_hash,
            state,
        };
        let r = self.node(i).on_transport_event(ev, now);
        let _ = self.after_call(i, r);
    }

    /// `owner`'s router stops accepting `contact` (allowlist entry removed,
    /// E-5). The owner's node is not told: it learns from E2.
    pub fn revoke(&mut self, owner: &str, contact: &str) {
        let (o, c) = (self.idx(owner), self.idx(contact));
        self.revoked.insert((o, c));
    }

    /// `owner` allows `contact` again: its router accepts the key and its
    /// node is told (a local event, [`Node::set_access`]).
    pub fn allow(&mut self, owner: &str, contact: &str) -> Result<()> {
        let (o, c) = (self.idx(owner), self.idx(contact));
        self.revoked.remove(&(o, c));
        let npub = self.nodes[c].npub;
        self.call(owner, |n, now| n.set_access(npub, true, now))
    }

    /// Delivers a datagram to node `to`'s lane 1 as if from `from` (a
    /// Destination that may not be a node: a stranger).
    pub fn inject(&mut self, from: Dest, to: usize, bytes: &[u8]) -> Result<()> {
        let local = self.nodes[to].lane1.unwrap_or(1);
        self.inject_at(to, local, from, bytes)
    }

    /// Delivers a datagram to node `to`'s local Destination `local` with
    /// the router-proven sender `from`, past every check (an attacker's
    /// router, a replay).
    pub fn inject_at(&mut self, to: usize, local: LocalId, from: Dest, bytes: &[u8]) -> Result<()> {
        let now = self.now;
        let r = self.node(to).on_datagram(local, from, bytes, now);
        self.after_call(to, r)
    }

    fn after_call(&mut self, i: usize, r: Result<()>) -> Result<()> {
        match r {
            Ok(()) => {
                self.collect(i);
                Ok(())
            }
            Err(NodeError::Crashed(p)) => {
                self.collect(i);
                self.crash(i);
                Err(NodeError::Crashed(p))
            }
            Err(e) => {
                self.has_failed(i, &e)?;
                if self.goes_on {
                    self.collect(i);
                    return Ok(());
                }
                Err(e)
            }
        }
    }

    /// A step or a call of node `i` ended with `e`, and whoever runs it does
    /// what `inimd` does: a node on a damaged database is stopped, and what it
    /// had to send goes nowhere.
    fn has_failed(&mut self, i: usize, e: &NodeError) -> Result<()> {
        let now = self.now;
        if let Some(n) = self.nodes[i].node.as_mut()
            && let Err(d) = n.step_failed(e, now)
        {
            self.crash(i);
            return Err(d);
        }
        Ok(())
    }

    /// From now on an error of a step is no end of the run: the node goes on,
    /// as it does in `inimd`.
    pub fn go_on_after_errors(&mut self) {
        self.goes_on = true;
    }

    /// Runs a user operation on node `name` and collects its output.
    pub fn call<R>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut Node, u64) -> Result<R>,
    ) -> Result<R> {
        let i = self.idx(name);
        let now = self.now;
        let r = f(self.node(i), now);
        match r {
            Ok(v) => {
                self.collect(i);
                Ok(v)
            }
            Err(NodeError::Crashed(p)) => {
                self.collect(i);
                self.crash(i);
                Err(NodeError::Crashed(p))
            }
            Err(e) => {
                self.has_failed(i, &e)?;
                self.collect(i);
                Err(e)
            }
        }
    }

    fn advance_to(&mut self, t: u64) {
        if t > self.now {
            self.clock.advance_ms(t - self.now);
            self.now = t;
        }
    }

    /// The next moment something happens: a datagram arrives, a router
    /// timer fires or a node wakes.
    pub fn next_event(&self) -> Option<u64> {
        let mut t = self.queue.keys().next().map(|(t, _)| *t);
        if let Some((r, _)) = self.timers.keys().next() {
            t = Some(t.map_or(*r, |x| x.min(*r)));
        }
        for n in &self.nodes {
            if let Some(w) = n.node.as_ref().and_then(|n| n.next_wake()) {
                t = Some(t.map_or(w, |x| x.min(w)));
            }
        }
        t.map(|t| t.max(self.now))
    }

    /// Router timers due now: their events go to the nodes.
    fn fire_timers(&mut self) -> Result<()> {
        while let Some((&(at, seq), _)) = self.timers.iter().next() {
            if at > self.now {
                break;
            }
            let Some(t) = self.timers.remove(&(at, seq)) else {
                break;
            };
            let (i, ev) = match t {
                Timer::Up { node, id } => {
                    let Some(s) = self.nodes[node].sessions.get_mut(&id) else {
                        continue;
                    };
                    s.up = true;
                    let (version, keys) = (s.clients_version, s.clients.clone());
                    if version > 0 {
                        self.publishes(node, id, version, keys);
                    }
                    (node, Event::DestinationState { id, up: true })
                }
                Timer::Stored {
                    node,
                    id,
                    version,
                    keys,
                } => {
                    self.store(node, id, version, keys);
                    continue;
                }
                Timer::Publish {
                    node,
                    id,
                    version,
                    keys,
                } => match self.publish(node, id, version, keys) {
                    Some(e) => (node, e),
                    None => continue,
                },
                Timer::Netdb { node, run, action } => {
                    let load = self.netdb_load.entry(node).or_default();
                    load.0 = load.0.saturating_sub(1);
                    for ev in self.netdb.carry_out(node, &action, self.now) {
                        if self.nodes[node].node.is_none() || self.nodes[node].crashes != run {
                            break;
                        }
                        let now = self.now;
                        let r = self.node(node).on_netdb_event(ev, now);
                        match self.after_call(node, r) {
                            Ok(()) | Err(NodeError::Crashed(_)) => {}
                            Err(e) => return Err(e),
                        }
                    }
                    continue;
                }
            };
            if self.nodes[i].node.is_none() {
                continue;
            }
            let now = self.now;
            let r = self.node(i).on_transport_event(ev, now);
            match self.after_call(i, r) {
                Ok(()) | Err(NodeError::Crashed(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Advances to the next event and processes everything due then.
    /// Returns `false` when nothing is pending. A crash point reached
    /// during the step crashes that node (it stays down) and the step goes
    /// on; any other node error is returned.
    pub fn step(&mut self) -> Result<bool> {
        let Some(t) = self.next_event() else {
            return Ok(false);
        };
        self.advance_to(t);
        self.fire_timers()?;
        while let Some((&(at, seq), _)) = self.queue.iter().next() {
            if at > self.now {
                break;
            }
            let Some(f) = self.queue.remove(&(at, seq)) else {
                break;
            };
            if self.nodes[f.to].node.is_none() {
                self.lost += 1; // the receiver is down: the datagram is gone
                continue;
            }
            if !f.legacy
                && !self.nodes[f.to]
                    .sessions
                    .get(&f.local)
                    .is_some_and(|s| s.up)
            {
                // its session closed, or is down (`bounce`), meanwhile
                self.lost += 1;
                continue;
            }
            if self.ns_limit && f.ns {
                let now = self.now;
                if let Some(s) = self.nodes[f.to].sessions.get_mut(&f.local) {
                    if s.last_ns_at.is_some_and(|t| now <= t + NS_INTERVAL_MS) {
                        // "Incoming sessions come too often"
                        self.ns_dropped += 1;
                        self.lost += 1;
                        continue;
                    }
                    s.last_ns_at = Some(now);
                }
            }
            if let (Some(k), Some(s)) = (f.src_static, self.nodes[f.to].sessions.get_mut(&f.local))
            {
                s.ecies.insert(k);
                s.heard.insert(k);
                // a stale session with the sender is kept (the worse case)
                s.ecies_epoch.entry(k).or_insert(f.src_epoch);
            }
            let now = self.now;
            let to = f.to;
            if self.keep_log {
                self.delivered.push((now, f.from, to));
            }
            let ev = Event::Datagram {
                id: f.local,
                from: f.src,
                kind: f.kind,
                bytes: f.bytes,
            };
            let r = self.node(to).on_transport_event(ev, now);
            match self.after_call(to, r) {
                Ok(()) | Err(NodeError::Crashed(_)) => {}
                Err(e) => return Err(e),
            }
        }
        for i in 0..self.nodes.len() {
            let due = self.nodes[i]
                .node
                .as_ref()
                .and_then(|n| n.next_wake())
                .is_some_and(|w| w <= self.now);
            if due {
                let now = self.now;
                let r = self.node(i).on_tick(now);
                match self.after_call(i, r) {
                    Ok(()) | Err(NodeError::Crashed(_)) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(true)
    }

    /// Runs until `now ≥ until` (time jumps over quiet stretches).
    pub fn run_until(&mut self, until: u64) -> Result<()> {
        while let Some(t) = self.next_event() {
            if t > until {
                break;
            }
            self.step()?;
        }
        self.advance_to(until);
        Ok(())
    }

    pub fn run_for(&mut self, ms: u64) -> Result<()> {
        let until = self.now + ms;
        self.run_until(until)
    }

    /// Every running node idle, nothing in flight, no router timer.
    pub fn quiet(&self) -> bool {
        self.queue.is_empty()
            && self.timers.is_empty()
            && self
                .nodes
                .iter()
                .all(|n| n.node.as_ref().is_none_or(|n| n.is_idle()))
    }

    /// Runs until [`Self::quiet`] or `max_ms` of virtual time passed.
    /// Returns whether it became quiet.
    pub fn settle(&mut self, max_ms: u64) -> Result<bool> {
        let until = self.now + max_ms;
        loop {
            if self.quiet() {
                return Ok(true);
            }
            match self.next_event() {
                Some(t) if t <= until => {
                    self.step()?;
                }
                _ => return Ok(self.quiet()),
            }
        }
    }

    /// What node `i` told: every event has its row, and the rows are in the
    /// order they are told in.
    fn told(&mut self, i: usize, told: Vec<Told>) {
        let n = &mut self.nodes[i];
        for t in told {
            if let Some(seq) = t.seq {
                assert!(seq > n.last_seq, "{}: {seq} after {}", n.name, n.last_seq);
                n.last_seq = seq;
                n.told.insert(seq);
            } else {
                assert!(!n.keeps_all, "{}: not kept: {:?}", n.name, t.event);
            }
            n.events.push(t.event);
        }
    }

    /// The databases of node `name`, which is down, are those of an older copy:
    /// what it tells begins again where that was made.
    pub fn is_an_old_copy(&mut self, name: &str) {
        let i = self.idx(name);
        self.nodes[i].last_seq = 0;
    }

    /// Compares the kept events of every node that is up with the state of
    /// its messages ([`check_events`]) and with what it told (the simulator
    /// takes what a node has to tell before it lets it die).
    pub fn check_events(&self) -> Vec<String> {
        let up = self
            .nodes
            .iter()
            .filter_map(|n| Some((n, n.node.as_ref()?)));
        up.flat_map(|(n, node)| {
            let mut bad = check_events(node);
            let kept = kept_numbers(node);
            let untold = kept.iter().filter(|s| !n.told.contains(s)).count();
            if untold > 0 {
                bad.push(format!("{untold} events kept and not told"));
            }
            bad.into_iter().map(|b| format!("{}: {b}", n.name))
        })
        .collect()
    }

    /// Events of node `name` collected so far (taken).
    pub fn events(&mut self, name: &str) -> Vec<NodeEvent> {
        let i = self.idx(name);
        if let Some(n) = self.nodes[i].node.as_mut() {
            let told = n.take_numbered_events();
            self.told(i, told);
        }
        std::mem::take(&mut self.nodes[i].events)
    }
}

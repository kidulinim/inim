//! `inim-transport`: the transport side of ADR-025 (Phase 4 WP3). It takes
//! the node's actions A1 … A9 and gives back the events E1 … E11, over the
//! fork's I2CP and control channel (Unix sockets).
//!
//! Each local Destination (`LocalId`) is one task with its own I2CP
//! connection and its own control-channel connection; its logic is the
//! sans-IO [`core::Core`]. After a router restart every task connects again
//! by itself and applies the last desired state (decision 3): the node sees
//! only `DestinationState` (E5). A coordinator routes the actions by `id`
//! and answers what needs no Destination (A1 checks, an unknown `id`).
//!
//! The request box's records (A8, A9) are no Destination's: module
//! [`netdb`].
//!
//! The transport keeps the keys in memory only and logs no secret, address
//! or contact (spec §4, ADR-025 decision 5); [`Transport::stats`] are counts.

pub mod core;
pub mod netdb;
pub mod options;
pub mod shell;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use inim_transport_api::{Action, DestKeys, Event, LocalId, NetdbAction, NetdbEvent, Refusal};
use tokio::sync::mpsc;

/// Where the router is, and what the deployment adds to every session.
#[derive(Debug, Clone)]
pub struct Config {
    /// The router's I2CP Unix socket (F-8).
    pub i2cp: PathBuf,
    /// The router's control-channel Unix socket (F-8).
    pub control: PathBuf,
    /// Options added to every session (tunnel lengths, explicit peers): never
    /// one of INIM's own (`inim.*` is ignored here, see
    /// [`options::session_options`]).
    pub session_options: BTreeMap<String, String>,
}

/// Counters of the whole transport (fixed names, counts only).
pub(crate) type Stats = Arc<Mutex<BTreeMap<&'static str, u64>>>;

pub(crate) fn bump(stats: &Stats, name: &'static str, n: u64) {
    if n > 0
        && let Ok(mut g) = stats.lock()
    {
        *g.entry(name).or_insert(0) += n;
    }
}

/// The counters of a transport, to be read from any thread, also after it
/// ended.
#[derive(Clone)]
pub struct StatsReader(Stats);

impl std::fmt::Debug for StatsReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("StatsReader").field(&self.read()).finish()
    }
}

impl StatsReader {
    /// As they are now ([`Transport::stats`]).
    pub fn read(&self) -> BTreeMap<&'static str, u64> {
        self.0.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

/// The node's handle: actions in, events out.
pub struct Transport {
    actions: mpsc::UnboundedSender<Vec<Action>>,
    events: mpsc::UnboundedReceiver<Event>,
    netdb_actions: mpsc::UnboundedSender<Vec<NetdbAction>>,
    netdb_events: mpsc::UnboundedReceiver<NetdbEvent>,
    stats: Stats,
}

/// Something for the node, of either kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    /// E1 … E9: `Node::on_transport_event`.
    Event(Event),
    /// E10, E11: `Node::on_netdb_event`.
    Netdb(NetdbEvent),
}

impl std::fmt::Debug for Transport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transport").finish_non_exhaustive()
    }
}

impl Transport {
    /// Starts the coordinator on the current tokio runtime. Connections are
    /// made per Destination, on its A1, and per A8 and A9.
    pub fn spawn(cfg: Config) -> Transport {
        let (atx, arx) = mpsc::unbounded_channel();
        let (etx, erx) = mpsc::unbounded_channel();
        let (natx, narx) = mpsc::unbounded_channel();
        let (netx, nerx) = mpsc::unbounded_channel();
        let stats: Stats = Arc::new(Mutex::new(BTreeMap::new()));
        let cfg = Arc::new(cfg);
        tokio::spawn(netdb::serve(cfg.clone(), narx, netx, stats.clone()));
        tokio::spawn(coordinate(cfg, arx, etx, stats.clone()));
        Transport {
            actions: atx,
            events: erx,
            netdb_actions: natx,
            netdb_events: nerx,
            stats,
        }
    }

    /// Hands the node's actions over, in order.
    pub fn apply(&self, actions: Vec<Action>) {
        if !actions.is_empty() {
            let _ = self.actions.send(actions);
        }
    }

    /// Hands the node's actions on the network database over
    /// (`Node::take_netdb_actions`), in order.
    pub fn apply_netdb(&self, actions: Vec<NetdbAction>) {
        if !actions.is_empty() {
            let _ = self.netdb_actions.send(actions);
        }
    }

    /// The next event of either kind. Cancel-safe. `None` once the transport
    /// stopped.
    pub async fn next_output(&mut self) -> Option<Output> {
        tokio::select! {
            biased;
            e = self.events.recv() => e.map(Output::Event),
            Some(e) = self.netdb_events.recv() => Some(Output::Netdb(e)),
        }
    }

    /// One of either kind if one is waiting.
    pub fn try_output(&mut self) -> Option<Output> {
        self.try_event()
            .map(Output::Event)
            .or_else(|| self.try_netdb_event().map(Output::Netdb))
    }

    /// The next event of a Destination (E1 … E9). Cancel-safe. `None` once
    /// the transport stopped.
    pub async fn next_event(&mut self) -> Option<Event> {
        self.events.recv().await
    }

    /// The next answer to A8 or A9. Cancel-safe.
    pub async fn next_netdb_event(&mut self) -> Option<NetdbEvent> {
        self.netdb_events.recv().await
    }

    /// An answer to A8 or A9 if one is waiting.
    pub fn try_netdb_event(&mut self) -> Option<NetdbEvent> {
        self.netdb_events.try_recv().ok()
    }

    /// An event if one is waiting.
    pub fn try_event(&mut self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    /// Counters of all Destinations together and of the operations on the
    /// network database (`netdb_*`): fixed names, counts only.
    pub fn stats(&self) -> BTreeMap<&'static str, u64> {
        self.stats_reader().read()
    }

    pub fn stats_reader(&self) -> StatsReader {
        StatsReader(self.stats.clone())
    }
}

struct Entry {
    keys: DestKeys,
    tx: mpsc::UnboundedSender<Action>,
}

/// What the coordinator answers itself (A1 checks, an unknown `id`), or
/// `None` when the action goes to its Destination.
pub fn precheck(open: Option<&DestKeys>, a: &Action) -> Option<Event> {
    let refused = |reason| {
        Some(Event::Refused {
            id: a.id(),
            action: a.kind(),
            version: a.version(),
            reason,
            remote: a.remote(),
        })
    };
    match a {
        Action::OpenDestination { role, keys, .. } => match open {
            Some(k) if k.same_as(keys) => None,
            Some(_) => refused(Refusal::OtherKeys),
            None if !role.supported() => refused(Refusal::RoleNotSupported),
            None if keys.x25519_ls_key().is_none() => refused(Refusal::NoX25519Key),
            None => None,
        },
        Action::CloseDestination { .. } => None,
        _ if open.is_none() => refused(Refusal::UnknownId),
        _ => None,
    }
}

async fn coordinate(
    cfg: Arc<Config>,
    mut actions: mpsc::UnboundedReceiver<Vec<Action>>,
    events: mpsc::UnboundedSender<Event>,
    stats: Stats,
) {
    let mut open: BTreeMap<LocalId, Entry> = BTreeMap::new();
    while let Some(batch) = actions.recv().await {
        for a in batch {
            let id = a.id();
            // a Destination whose task ended (A2) is no longer open
            if open.get(&id).is_some_and(|e| e.tx.is_closed()) {
                open.remove(&id);
            }
            if let Some(e) = precheck(open.get(&id).map(|e| &e.keys), &a) {
                let _ = events.send(e);
                continue;
            }
            match a {
                Action::OpenDestination { id, role, keys } => {
                    if open.contains_key(&id) {
                        continue; // same keys: no-op
                    }
                    let (tx, rx) = mpsc::unbounded_channel();
                    let core = core::Core::new(id, role, keys.clone(), cfg.session_options.clone());
                    tokio::spawn(shell::run(
                        core,
                        cfg.clone(),
                        rx,
                        events.clone(),
                        stats.clone(),
                    ));
                    open.insert(id, Entry { keys, tx });
                }
                Action::CloseDestination { id } => {
                    if let Some(e) = open.remove(&id) {
                        let _ = e.tx.send(Action::CloseDestination { id });
                    }
                }
                other => {
                    if let Some(e) = open.get(&id) {
                        let _ = e.tx.send(other);
                    }
                }
            }
        }
    }
    // the node dropped the transport: every task closes its Destination
    // when its channel closes
    drop(open);
}

#[cfg(test)]
mod tests {
    use super::*;
    use inim_transport_api::{ActionKind, ENC_TYPE_X25519, Kind, RemoteRef, Role, SecretEncKey};
    use zeroize::Zeroizing;

    fn keys(b: u8) -> DestKeys {
        DestKeys {
            seed: Zeroizing::new([b; 32]),
            crypto: Zeroizing::new([b.wrapping_add(1); 32]),
            padding: [b.wrapping_add(2); 32],
            ls_keys: vec![SecretEncKey {
                enc_type: ENC_TYPE_X25519,
                key: Zeroizing::new([b.wrapping_add(3); 32]),
            }],
        }
    }

    fn reason(e: Option<Event>) -> Option<Refusal> {
        match e {
            Some(Event::Refused { reason, .. }) => Some(reason),
            _ => None,
        }
    }

    #[test]
    fn coordinator_prechecks() {
        let a1 = |k: DestKeys, role| Action::OpenDestination {
            id: 3,
            role,
            keys: k,
        };
        let lane = Role::Lane { n: 1 };
        assert_eq!(precheck(None, &a1(keys(1), lane)), None);
        assert_eq!(
            precheck(Some(&keys(1)), &a1(keys(1), lane)),
            None,
            "same keys: no-op"
        );
        assert_eq!(
            reason(precheck(Some(&keys(1)), &a1(keys(2), lane))),
            Some(Refusal::OtherKeys)
        );
        assert_eq!(
            reason(precheck(None, &a1(keys(1), Role::Lane { n: 9 }))),
            Some(Refusal::RoleNotSupported)
        );
        let mut none = keys(1);
        none.ls_keys.clear();
        assert_eq!(
            reason(precheck(None, &a1(none, lane))),
            Some(Refusal::NoX25519Key)
        );
        assert_eq!(
            precheck(None, &Action::CloseDestination { id: 3 }),
            None,
            "A2 unknown: no-op"
        );
        let a3 = Action::SetClients {
            id: 3,
            version: 4,
            keys: vec![],
        };
        match precheck(None, &a3) {
            Some(Event::Refused {
                action,
                version,
                reason,
                remote,
                ..
            }) => {
                assert_eq!(
                    (action, version, reason, remote),
                    (ActionKind::A3, Some(4), Refusal::UnknownId, None)
                )
            }
            other => panic!("{other:?}"),
        }
        // TU14: an unknown id's A5, A6 and A7 name their remote
        let r = RemoteRef::of(&keys(9));
        let to = r.hash();
        for (a, kind) in [
            (
                Action::SetCredential {
                    id: 3,
                    remote: r.clone(),
                    key: Zeroizing::new([5; 32]),
                },
                ActionKind::A5,
            ),
            (
                Action::ClearCredential {
                    id: 3,
                    remote_hash: to,
                },
                ActionKind::A6,
            ),
            (
                Action::Send {
                    id: 3,
                    to,
                    kind: Kind::D2,
                    bytes: vec![1],
                },
                ActionKind::A7,
            ),
        ] {
            match precheck(None, &a) {
                Some(Event::Refused {
                    action,
                    reason,
                    remote,
                    ..
                }) => assert_eq!(
                    (action, reason, remote),
                    (kind, Refusal::UnknownId, Some(to))
                ),
                other => panic!("{other:?}"),
            }
        }
    }
}

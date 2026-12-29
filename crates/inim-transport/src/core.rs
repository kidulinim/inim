//! One local Destination as a sans-IO state machine (ADR-025): what the
//! node asked for, what the router holds, what to send next. The task in
//! [`crate::shell`] feeds it [`Input`]s and carries out its [`Output`]s;
//! nothing here does I/O or reads a clock.
//!
//! - **Desired state** (decisions 2, 3): the client list (A3), the
//!   allowlist (A4) and the credentials (A5, A6) are kept as the node last
//!   stated them and applied to the router; after the connection to the
//!   router is lost they are applied again by themselves when it is back:
//!   the allowlist in the session options, the credentials before any
//!   send, the client list in the first LeaseSet.
//! - **Order** (decision 4): actions run in arrival order; a state action
//!   that needs the router's answer (A2, A4, A5, A6) holds the actions after
//!   it until answered, A3 is answered when its LeaseSet is handed over,
//!   A7 waits for nothing but what is before it.
//! - **Sends** (A7): checked in the order E8 → E2 → session down (dropped)
//!   → b33 lookup → E6 by hash → send; the router checks the LeaseSet key
//!   (patch 0022) and reports a refusal by `outbound_refused` → E6. Every
//!   send looks the remote up by its b33 first (§7.10, E-7 finding 3): the
//!   router answers from its cache at once, or asks the floodfills by the
//!   blinded store hash, never by the identity hash.
//! - **LeaseSet** (ADR-018): built by `inim-els` on every
//!   RequestVariableLeaseSet, on a new client list and after 00:00 UTC;
//!   `published` strictly increasing; its acceptance read back from the
//!   router (a refused LeaseSet is only a log line there): refused, it is
//!   handed over once more with a newer `published`, refused again it is
//!   E8 and the Destination is down until a newer A3.
//!
//! No secret, address or contact list goes to a log (spec §4, ADR-025
//! decision 5): the statistics are counts.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use inim_els::OsRandom;
use inim_i2cp::datagram::{self, PROTOCOL_DATAGRAM2, PROTOCOL_DATAGRAM3, Received};
use inim_i2cp::keys::x25519_public;
use inim_i2cp::msg::{FromRouter, Lease, Lookup, ToRouter, session_config, session_status};
use inim_i2cp::{Destination, LocalKeys};
use inim_transport_api::{
    Action, ActionKind, ClientKey, DestHash, DestKeys, DownReason, ENC_TYPE_X25519, Event, Kind,
    LocalId, MAX_CLIENT_KEYS, MAX_DATAGRAM, Refusal, RemoteRef, Role, Version,
};
use zeroize::Zeroizing;

use crate::options::session_options;

/// Reconnection backoff: first wait, and the longest.
pub const RECONNECT_MIN_MS: u64 = 1_000;
pub const RECONNECT_MAX_MS: u64 = 10_000;
/// The router says on the control channel that it has no such Destination,
/// though our session with it stands: the session is opened anew, once in this
/// time.
pub const UNKNOWN_DEST_MS: u64 = 60_000;
const UNKNOWN_DEST: &str = "unknown_dest";
/// After a LeaseSet is handed over, when the router is asked whether it
/// took it.
pub const LS_CHECK_MS: u64 = 1_500;
/// After a failed lookup, sends to that remote are dropped without a new
/// lookup for this long (the frame layer retries).
pub const LOOKUP_HOLDOFF_MS: u64 = 5_000;
/// HostLookup timeout handed to the router.
pub const LOOKUP_TIMEOUT_MS: u32 = 30_000;
/// The republish after 00:00 UTC waits this long into the new day.
pub const MIDNIGHT_DELAY_MS: u64 = 2_000;
/// Most static keys in one credential (`keyring.set` field `static`).
pub const MAX_CREDENTIAL_STATICS: usize = 16;
/// How long the router may take to answer CreateSession.
pub const CREATE_TIMEOUT_MS: u64 = 15_000;

/// X25519 public keys of small order with the top bit clear: a DH with any
/// of them gives a known result (libsodium's blocklist).
const SMALL_ORDER: [[u8; 32]; 7] = [
    [0; 32],
    {
        let mut k = [0u8; 32];
        k[0] = 1;
        k
    },
    [
        0xe0, 0xeb, 0x7a, 0x7c, 0x3b, 0x41, 0xb8, 0xae, 0x16, 0x56, 0xe3, 0xfa, 0xf1, 0x9f, 0xc4,
        0x6a, 0xda, 0x09, 0x8d, 0xeb, 0x9c, 0x32, 0xb1, 0xfd, 0x86, 0x62, 0x05, 0x16, 0x5f, 0x49,
        0xb8, 0x00,
    ],
    [
        0x5f, 0x9c, 0x95, 0xbc, 0xa3, 0x50, 0x8c, 0x24, 0xb1, 0xd0, 0xb1, 0x55, 0x9c, 0x83, 0xef,
        0x5b, 0x04, 0x44, 0x5c, 0xc4, 0x58, 0x1c, 0x8e, 0x86, 0xd8, 0x22, 0x4e, 0xdd, 0xd0, 0x9f,
        0x11, 0x57,
    ],
    {
        let mut k = [0xffu8; 32];
        k[0] = 0xec;
        k[31] = 0x7f;
        k
    },
    {
        let mut k = [0xffu8; 32];
        k[0] = 0xed;
        k[31] = 0x7f;
        k
    },
    {
        let mut k = [0xffu8; 32];
        k[0] = 0xee;
        k[31] = 0x7f;
        k
    },
];

/// A client key `inim-els` and i2pd take: top bit clear, not of small order.
pub fn usable_x25519(k: &[u8; 32]) -> bool {
    k[31] & 0x80 == 0 && !SMALL_ORDER.contains(k)
}

/// What the task feeds the core.
#[derive(Debug)]
pub enum Input {
    Action(Action),
    /// Both connections are open (I2CP after SetDate, control after hello).
    Connected {
        router_date_ms: u64,
    },
    ConnectFailed,
    /// Either connection failed or closed.
    Lost,
    Router(FromRouter),
    Ctl {
        tok: u64,
        answer: CtlAnswer,
    },
    CtlEvent(CtlEvent),
    Tick,
}

/// A control-channel operation for this Destination.
#[derive(Clone)]
pub enum CtlOp {
    Subscribe,
    KeyringSet {
        blinded: [u8; 32],
        key: Zeroizing<[u8; 32]>,
        statics: Vec<[u8; 32]>,
    },
    KeyringRemove {
        blinded: [u8; 32],
    },
    AllowlistAdd(Vec<[u8; 32]>),
    AllowlistRemove(Vec<[u8; 32]>),
}

impl std::fmt::Debug for CtlOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CtlOp::Subscribe => "subscribe",
            CtlOp::KeyringSet { .. } => "keyring.set",
            CtlOp::KeyringRemove { .. } => "keyring.remove",
            CtlOp::AllowlistAdd(_) => "allowlist.add",
            CtlOp::AllowlistRemove(_) => "allowlist.remove",
        })
    }
}

/// The router's answer to a [`CtlOp`]. A lost connection is
/// [`Input::Lost`], not an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CtlAnswer {
    /// `subscribe`: the snapshot's `published` of the LeaseSet the router
    /// holds (`None`: none yet).
    Subscribed {
        ls_published: Option<u32>,
    },
    Done,
    KeyringRemoved {
        removed: bool,
        before: u64,
        after: u64,
    },
    AllowlistRemoved {
        revoked: u64,
    },
    /// `ok: false` with this code.
    Refused(String),
}

/// An F-5 event of this Destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CtlEvent {
    Verified {
        published: u32,
    },
    SessionDown {
        static_key: [u8; 32],
        reason: String,
    },
    OutboundRefused {
        remote: [u8; 32],
        static_key: [u8; 32],
        reason: String,
    },
    /// Counted only (`ready`, `session_up`, `drops`, …).
    Other(String),
}

/// What the task must do.
#[derive(Debug)]
pub enum Output {
    /// Open both connections, then [`Input::Connected`] or
    /// [`Input::ConnectFailed`].
    Connect,
    /// Close both connections (nothing more comes from them).
    Disconnect,
    I2cp(ToRouter),
    Ctl {
        tok: u64,
        op: CtlOp,
    },
    Event(Event),
    /// The Destination is closed (A2): end the task.
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Conn {
    /// Not connected; connect at `retry_at` (ms).
    Down {
        retry_at: u64,
    },
    Connecting,
    /// CreateSession sent at `at` (ms).
    CreatingSince {
        at: u64,
    },
    /// Session created: subscribing, then the credentials are set again.
    Restoring {
        session: u16,
    },
    Up {
        session: u16,
    },
    /// A2: DestroySession sent.
    Closed,
}

struct Cred {
    remote: RemoteRef,
    key: Zeroizing<[u8; 32]>,
}

/// The state action waiting for the router (decision 4). It goes back to
/// the head of the queue when the connection is lost, and runs again.
enum Busy {
    Restore {
        pending: VecDeque<DestHash>,
        tok: u64,
    },
    Allowlist {
        action: Action,
        remove: Vec<[u8; 32]>,
        tok: u64,
        stage_add: bool,
    },
    SetCred {
        action: Action,
        tok: u64,
    },
    ClearCred {
        action: Action,
        tok: u64,
    },
}

impl Busy {
    fn tok(&self) -> u64 {
        match self {
            Busy::Restore { tok, .. }
            | Busy::Allowlist { tok, .. }
            | Busy::SetCred { tok, .. }
            | Busy::ClearCred { tok, .. } => *tok,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct LsCheck {
    published: u32,
    version: Version,
    /// 0: the first hand-over of this list, 1: the one more of ADR-025 E8.
    attempt: u8,
    at: u64,
    tok: Option<u64>,
}

/// One local Destination.
pub struct Core {
    id: LocalId,
    role: Role,
    keys: DestKeys,
    local: LocalKeys,
    hash: DestHash,
    ls_private: Zeroizing<[u8; 32]>,
    extra: BTreeMap<String, String>,
    conn: Conn,
    backoff: u64,
    /// When the router last did not know our session ([`UNKNOWN_DEST_MS`]).
    unknown_at: Option<u64>,
    /// The session was created once (A1 answered).
    ever_up: bool,
    up_reported: bool,
    // desired state
    clients: Option<(Version, Vec<ClientKey>)>,
    allow: Option<(Version, BTreeSet<[u8; 32]>)>,
    router_allow: BTreeSet<[u8; 32]>,
    creds: BTreeMap<DestHash, Cred>,
    // LeaseSet
    leases: Vec<Lease>,
    last_published: Option<u32>,
    publish_at: Option<u64>,
    first_published: Vec<(u32, Version)>,
    e3_sent: Option<Version>,
    ls_check: Option<LsCheck>,
    /// The attempt number the next hand-over gets (1 after one refusal).
    ls_attempt: u8,
    /// A LeaseSet of this connection was taken by the router.
    ls_ok: bool,
    ls_blocked: Option<Version>,
    midnight_at: Option<u64>,
    // order
    queue: VecDeque<Action>,
    busy: Option<Busy>,
    /// A2 is in the queue: what is before it and waits for the router is of no
    /// use any more, and the router may never come back.
    ending: bool,
    // sends
    lookups: BTreeMap<u32, DestHash>,
    parked: BTreeMap<DestHash, Vec<(Kind, Vec<u8>)>>,
    lookup_failed_at: BTreeMap<DestHash, u64>,
    e6_sent: BTreeSet<DestHash>,
    next_nonce: u32,
    next_req: u32,
    next_tok: u64,
    stats: BTreeMap<&'static str, u64>,
}

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // no key, no address, no remote (spec §4 "Logging")
        f.debug_struct("Core")
            .field("id", &self.id)
            .field("role", &self.role)
            .field("conn", &self.conn)
            .field("credentials", &self.creds.len())
            .field("queued", &self.queue.len())
            .finish_non_exhaustive()
    }
}

impl Core {
    /// A1 accepted by the transport: `keys` hold exactly one type-4
    /// LeaseSet key and the role is supported (checked by the caller).
    pub fn new(id: LocalId, role: Role, keys: DestKeys, extra: BTreeMap<String, String>) -> Core {
        let local = keys.local_keys();
        let hash = local.destination().ident_hash();
        let ls_private = Zeroizing::new(*keys.x25519_ls_key().unwrap_or(&[0; 32]));
        Core {
            id,
            role,
            keys,
            local,
            hash,
            ls_private,
            extra,
            conn: Conn::Down { retry_at: 0 },
            backoff: RECONNECT_MIN_MS,
            unknown_at: None,
            ever_up: false,
            up_reported: false,
            clients: None,
            allow: None,
            router_allow: BTreeSet::new(),
            creds: BTreeMap::new(),
            leases: Vec::new(),
            last_published: None,
            publish_at: None,
            first_published: Vec::new(),
            e3_sent: None,
            ls_check: None,
            ls_attempt: 0,
            ls_ok: false,
            ls_blocked: None,
            midnight_at: None,
            queue: VecDeque::new(),
            busy: None,
            ending: false,
            lookups: BTreeMap::new(),
            parked: BTreeMap::new(),
            lookup_failed_at: BTreeMap::new(),
            e6_sent: BTreeSet::new(),
            next_nonce: 1,
            next_req: 1,
            next_tok: 1,
            stats: BTreeMap::new(),
        }
    }

    pub fn id(&self) -> LocalId {
        self.id
    }

    pub fn keys(&self) -> &DestKeys {
        &self.keys
    }

    pub fn role(&self) -> Role {
        self.role
    }

    /// The Destination's hash (for routing control events).
    pub fn hash(&self) -> &DestHash {
        &self.hash
    }

    /// Counters since the last call (names are fixed strings; no address).
    pub fn take_stats(&mut self) -> BTreeMap<&'static str, u64> {
        std::mem::take(&mut self.stats)
    }

    fn bump(&mut self, k: &'static str) {
        self.add(k, 1);
    }

    fn add(&mut self, k: &'static str, n: u64) {
        *self.stats.entry(k).or_default() += n;
    }

    fn tok(&mut self) -> u64 {
        let t = self.next_tok;
        self.next_tok += 1;
        t
    }

    fn session(&self) -> Option<u16> {
        match self.conn {
            Conn::Restoring { session } | Conn::Up { session } => Some(session),
            _ => None,
        }
    }

    /// The earliest time (ms) the core wants a [`Input::Tick`].
    pub fn next_deadline(&self) -> Option<u64> {
        let mut d: Option<u64> = None;
        let mut at = |t: u64| d = Some(d.map_or(t, |x| x.min(t)));
        match self.conn {
            Conn::Down { retry_at } => at(retry_at),
            Conn::CreatingSince { at: t } => at(t + CREATE_TIMEOUT_MS),
            _ => {}
        }
        if let Some(t) = self.publish_at {
            at(t);
        }
        if let Some(c) = self.ls_check
            && c.tok.is_none()
        {
            at(c.at);
        }
        if let Some(t) = self.midnight_at {
            at(t);
        }
        d
    }

    /// One input at `now` (ms since the epoch).
    pub fn handle(&mut self, now: u64, input: Input) -> Vec<Output> {
        let mut out = Vec::new();
        match input {
            // E13.3 carries them
            Input::Action(Action::SetStreamPeer { .. } | Action::ClearStreamPeer { .. }) => {
                self.bump("stream_peer_ignored");
            }
            Input::Action(a) => {
                self.ending |= a.kind() == ActionKind::A2;
                self.queue.push_back(a);
            }
            Input::Connected { router_date_ms } => self.on_connected(now, router_date_ms, &mut out),
            Input::ConnectFailed => self.on_lost(now, &mut out),
            Input::Lost => self.on_lost(now, &mut out),
            Input::Router(m) => self.on_router(now, m, &mut out),
            Input::Ctl { tok, answer } => self.on_ctl(now, tok, answer, &mut out),
            Input::CtlEvent(e) => self.on_ctl_event(e, &mut out),
            Input::Tick => self.on_tick(now, &mut out),
        }
        self.run_queue(now, &mut out);
        out
    }

    // ---------------------------------------------------------- connection

    fn on_tick(&mut self, now: u64, out: &mut Vec<Output>) {
        if let Conn::Down { retry_at } = self.conn
            && now >= retry_at
        {
            self.conn = Conn::Connecting;
            out.push(Output::Connect);
        }
        if let Conn::CreatingSince { at } = self.conn
            && now >= at + CREATE_TIMEOUT_MS
        {
            self.bump("create_timeout");
            self.on_lost(now, out);
        }
        if let Some(t) = self.publish_at
            && now >= t
        {
            self.publish_at = None;
            self.publish(now, out);
        }
        if let Some(c) = self.ls_check
            && c.tok.is_none()
            && now >= c.at
            && self.session().is_some()
        {
            let tok = self.tok();
            self.ls_check = Some(LsCheck {
                tok: Some(tok),
                ..c
            });
            out.push(Output::Ctl {
                tok,
                op: CtlOp::Subscribe,
            });
        }
        if let Some(t) = self.midnight_at
            && now >= t
        {
            self.midnight_at = None;
            self.bump("ls_midnight");
            self.publish(now, out);
        }
    }

    fn on_connected(&mut self, now: u64, router_date_ms: u64, out: &mut Vec<Output>) {
        if self.conn != Conn::Connecting {
            return;
        }
        let allow: Vec<[u8; 32]> = self
            .allow
            .as_ref()
            .map(|(_, s)| s.iter().copied().collect())
            .unwrap_or_default();
        let opts = session_options(&self.role, &self.extra, &allow);
        match session_config(&self.local, &opts, router_date_ms) {
            Ok(cfg) => {
                self.conn = Conn::CreatingSince { at: now };
                self.router_allow = allow.into_iter().collect();
                out.push(Output::I2cp(ToRouter::CreateSession(cfg)));
            }
            Err(_) => {
                // only an option over the mapping limit; nothing to retry
                self.bump("session_config_error");
                self.conn = Conn::Down { retry_at: u64::MAX };
            }
        }
    }

    fn on_lost(&mut self, now: u64, out: &mut Vec<Output>) {
        if self.conn == Conn::Closed {
            return;
        }
        if matches!(
            self.conn,
            Conn::CreatingSince { .. } | Conn::Restoring { .. } | Conn::Up { .. }
        ) {
            out.push(Output::Disconnect);
        }
        self.bump("connection_lost");
        if self.up_reported {
            self.up_reported = false;
            out.push(Output::Event(Event::DestinationState {
                id: self.id,
                up: false,
            }));
        }
        // a state action in flight runs again after the reconnection
        if let Some(b) = self.busy.take() {
            match b {
                Busy::Allowlist { action, .. }
                | Busy::SetCred { action, .. }
                | Busy::ClearCred { action, .. } => self.queue.push_front(action),
                Busy::Restore { .. } => {}
            }
        }
        let dropped: usize = self.parked.values().map(Vec::len).sum();
        self.add("send_dropped_lost", dropped as u64);
        self.parked.clear();
        self.lookups.clear();
        self.leases.clear();
        self.publish_at = None;
        self.ls_check = None;
        self.ls_attempt = 0;
        self.ls_ok = false;
        self.midnight_at = None;
        self.first_published.clear();
        self.e3_sent = None;
        self.conn = Conn::Down {
            retry_at: now + self.backoff,
        };
        self.backoff = (self.backoff * 2).min(RECONNECT_MAX_MS);
    }

    // --------------------------------------------------------------- router

    fn on_router(&mut self, now: u64, m: FromRouter, out: &mut Vec<Output>) {
        match m {
            FromRouter::SessionStatus { session, status } => match (self.conn, status) {
                (Conn::CreatingSince { .. }, session_status::CREATED) => {
                    self.conn = Conn::Restoring { session };
                    let tok = self.tok();
                    self.busy = Some(Busy::Restore {
                        pending: self.creds.keys().copied().collect(),
                        tok,
                    });
                    out.push(Output::Ctl {
                        tok,
                        op: CtlOp::Subscribe,
                    });
                }
                (Conn::CreatingSince { .. }, _) => {
                    // e.g. "duplicate address" while the router still ends
                    // the session of a closed connection: try again
                    self.bump("create_refused");
                    self.on_lost(now, out);
                }
                (Conn::Restoring { .. } | Conn::Up { .. }, session_status::DESTROYED) => {
                    self.on_lost(now, out);
                }
                _ => {}
            },
            FromRouter::RequestVariableLeaseSet { leases, .. } => {
                self.leases = leases;
                self.publish(now, out);
            }
            FromRouter::MessagePayload { payload, .. } => self.on_payload(&payload, out),
            FromRouter::MessageStatus { status, .. } => {
                use inim_i2cp::msg::message_status as ms;
                self.bump(match status {
                    ms::ACCEPTED => "status_accepted",
                    ms::GUARANTEED_SUCCESS => "status_success",
                    ms::GUARANTEED_FAILURE => "status_failure",
                    ms::NO_LEASESET => "status_no_leaseset",
                    ms::NO_LOCAL_TUNNELS => "status_no_tunnels",
                    _ => "status_other",
                });
            }
            FromRouter::HostReply {
                request_id,
                result,
                dest,
                ..
            } => self.on_host_reply(now, request_id, result, dest, out),
            _ => {}
        }
    }

    fn on_payload(&mut self, payload: &[u8], out: &mut Vec<Output>) {
        let Ok(u) = datagram::gzip_unwrap(payload) else {
            self.bump("datagram_dropped");
            return;
        };
        if u.protocol != PROTOCOL_DATAGRAM2 && u.protocol != PROTOCOL_DATAGRAM3 {
            self.bump("datagram_dropped");
            return;
        }
        match datagram::parse(u.protocol, &u.data, &self.hash) {
            Ok(Received::Datagram2 { from, payload }) => {
                self.bump("datagram_in");
                out.push(Output::Event(Event::Datagram {
                    id: self.id,
                    from: from.ident_hash(),
                    kind: Kind::D2,
                    bytes: payload,
                }));
            }
            Ok(Received::Datagram3 { from_hash, payload }) => {
                self.bump("datagram_in");
                out.push(Output::Event(Event::Datagram {
                    id: self.id,
                    from: from_hash,
                    kind: Kind::D3,
                    bytes: payload,
                }));
            }
            Err(_) => self.bump("datagram_dropped"),
        }
    }

    // ------------------------------------------------------------- LeaseSet

    /// Hands a LeaseSet with the current client list to the router, if it
    /// can be built now.
    fn publish(&mut self, now: u64, out: &mut Vec<Output>) {
        let Some(session) = self.session() else {
            return;
        };
        let version = self.clients.as_ref().map_or(0, |(v, _)| *v);
        if let Some(b) = self.ls_blocked
            && version <= b
        {
            return;
        }
        let valid: Vec<Lease> = self
            .leases
            .iter()
            .filter(|l| l.end_ms > now)
            .copied()
            .collect();
        if valid.is_empty() {
            // F-12 refuses a LeaseSet without a lease: wait for the router
            return;
        }
        let now_s = (now / 1000) as u32;
        let earliest = inim_els::earliest_published(self.last_published);
        if now_s < earliest {
            // ADR-018 C-3: strictly newer; the router may ask twice a second
            self.publish_at = Some(u64::from(earliest) * 1000);
            return;
        }
        let clients: Vec<ClientKey> = self
            .clients
            .as_ref()
            .map(|(_, k)| k.clone())
            .unwrap_or_default();
        let input = inim_els::Input {
            keys: &self.local,
            ls_private: &self.ls_private,
            leases: &valid,
            clients: &clients,
            published: now_s,
            last_published: self.last_published,
        };
        match inim_els::build(&input, &mut OsRandom) {
            Ok(built) => {
                self.last_published = Some(built.published);
                if !self.first_published.iter().any(|(_, v)| *v == version) {
                    self.first_published.push((built.published, version));
                }
                let body = built.create_leaseset2_body(&self.ls_private);
                out.push(Output::I2cp(ToRouter::CreateLeaseSet2 {
                    session,
                    body: body.to_vec(),
                }));
                self.bump("ls_published");
                let attempt = std::mem::take(&mut self.ls_attempt);
                self.ls_check = Some(LsCheck {
                    published: built.published,
                    version,
                    attempt,
                    at: now + LS_CHECK_MS,
                    tok: None,
                });
                let next = inim_els::blind::next_midnight(built.published) * 1000;
                self.midnight_at = Some(next + MIDNIGHT_DELAY_MS);
            }
            Err(e) => {
                self.bump("ls_build_error");
                if matches!(
                    e,
                    inim_els::Error::BadKey(_)
                        | inim_els::Error::DuplicateClient
                        | inim_els::Error::TooManyClients { .. }
                ) && let Some((v, _)) = self.clients.take()
                {
                    // inim-els is the last line (A3): this list is refused
                    // and is never published; the Destination is down until
                    // a newer A3
                    self.ls_blocked = Some(v);
                    self.refuse(ActionKind::A3, Some(v), Refusal::BadKey, out);
                    self.report_down(out);
                }
            }
        }
    }

    fn report_down(&mut self, out: &mut Vec<Output>) {
        if self.up_reported {
            self.up_reported = false;
            out.push(Output::Event(Event::DestinationState {
                id: self.id,
                up: false,
            }));
        }
    }

    fn on_ls_check(&mut self, now: u64, published: Option<u32>, out: &mut Vec<Output>) {
        let Some(c) = self.ls_check.take() else {
            return;
        };
        if published.is_some_and(|p| p >= c.published) {
            self.bump("ls_accepted");
            self.ls_ok = true;
            self.report_up(out);
            return;
        }
        self.bump("ls_refused");
        let current = self.clients.as_ref().map_or(0, |(v, _)| *v);
        if c.version != current {
            // a newer list was handed over meanwhile; its own check decides
            return;
        }
        if c.attempt == 0 {
            // ADR-025 E8: once more with a newer `published` (C-3), now or
            // with the router's next request
            self.ls_attempt = 1;
            self.publish(now, out);
            return;
        }
        self.ls_blocked = Some(c.version);
        self.refuse(
            ActionKind::A3,
            Some(c.version),
            Refusal::LeaseSetRefused,
            out,
        );
        self.report_down(out);
    }

    /// E5 up: the session is up and a LeaseSet of this connection was taken.
    fn report_up(&mut self, out: &mut Vec<Output>) {
        if self.ls_ok && !self.up_reported && matches!(self.conn, Conn::Up { .. }) {
            self.up_reported = true;
            self.backoff = RECONNECT_MIN_MS;
            out.push(Output::Event(Event::DestinationState {
                id: self.id,
                up: true,
            }));
        }
    }

    /// The highest client-list version whose first LeaseSet has
    /// `published` ≤ `p` (C-6).
    fn version_of(&self, p: u32) -> Option<Version> {
        self.first_published
            .iter()
            .filter(|(fp, _)| *fp <= p)
            .map(|(_, v)| *v)
            .max()
    }

    // -------------------------------------------------------------- control

    fn on_ctl(&mut self, now: u64, tok: u64, answer: CtlAnswer, out: &mut Vec<Output>) {
        if let Some(c) = self.ls_check
            && c.tok == Some(tok)
        {
            let p = match answer {
                CtlAnswer::Subscribed { ls_published } => ls_published,
                _ => None,
            };
            self.ls_check = Some(LsCheck { tok: None, ..c });
            self.on_ls_check(now, p, out);
            return;
        }
        // As good as lost. Opened again, the action runs again, a revocation
        // among them; if that does not help either, it is refused.
        if matches!(&answer, CtlAnswer::Refused(c) if c == UNKNOWN_DEST)
            && self.busy.as_ref().is_some_and(|b| b.tok() == tok)
            && self.unknown_at.is_none_or(|t| now >= t + UNKNOWN_DEST_MS)
        {
            self.unknown_at = Some(now);
            self.bump("session_unknown");
            self.on_lost(now, out);
            return;
        }
        let Some(busy) = self.busy.take() else {
            return;
        };
        match busy {
            Busy::Restore {
                mut pending,
                tok: t,
            } if t == tok => {
                if let CtlAnswer::Refused(code) = &answer {
                    // subscribe or keyring.set refused: the session is not
                    // usable as asked; count it and go on (the sends to that
                    // remote fail at the router)
                    let _ = code;
                    self.bump("restore_refused");
                }
                if let CtlAnswer::Subscribed { ls_published } = answer
                    && ls_published.is_some()
                {
                    self.bump("restore_with_leaseset");
                }
                self.next_restore(&mut pending, out);
            }
            Busy::Allowlist {
                action,
                remove,
                tok: t,
                stage_add,
            } if t == tok => {
                let (version, statics) = match &action {
                    Action::SetAllowlist {
                        version, statics, ..
                    } => (*version, statics.clone()),
                    _ => unreachable!("allowlist busy holds A4"),
                };
                match answer {
                    CtlAnswer::Refused(code) => {
                        self.refuse(ActionKind::A4, Some(version), Refusal::Control(code), out)
                    }
                    CtlAnswer::Done if stage_add => {
                        for k in &statics {
                            self.router_allow.insert(*k);
                        }
                        if remove.is_empty() {
                            self.allow_applied(version, &statics, 0, out);
                        } else {
                            let tok = self.tok();
                            out.push(Output::Ctl {
                                tok,
                                op: CtlOp::AllowlistRemove(remove.clone()),
                            });
                            self.busy = Some(Busy::Allowlist {
                                action,
                                remove,
                                tok,
                                stage_add: false,
                            });
                        }
                    }
                    CtlAnswer::AllowlistRemoved { revoked } => {
                        for k in &remove {
                            self.router_allow.remove(k);
                        }
                        self.allow_applied(version, &statics, revoked, out);
                    }
                    _ => self.bump("ctl_unexpected"),
                }
            }
            Busy::SetCred { action, tok: t } if t == tok => {
                if let Action::SetCredential { remote, key, .. } = action {
                    match answer {
                        CtlAnswer::Done => {
                            let h = remote.hash();
                            self.e6_sent.remove(&h);
                            self.lookup_failed_at.remove(&h);
                            self.creds.insert(h, Cred { remote, key });
                        }
                        CtlAnswer::Refused(code) => self.refuse_for(
                            ActionKind::A5,
                            None,
                            Refusal::Control(code),
                            Some(remote.hash()),
                            out,
                        ),
                        _ => self.bump("ctl_unexpected"),
                    }
                }
            }
            Busy::ClearCred { action, tok: t } if t == tok => {
                if let Action::ClearCredential { remote_hash, .. } = action {
                    match answer {
                        CtlAnswer::KeyringRemoved {
                            removed,
                            before,
                            after,
                        } => {
                            self.forget(&remote_hash);
                            out.push(Output::Event(Event::CredentialCleared {
                                id: self.id,
                                remote_hash,
                                existed: removed,
                                sessions_closed: before.saturating_sub(after),
                            }));
                        }
                        CtlAnswer::Refused(code) => self.refuse_for(
                            ActionKind::A6,
                            None,
                            Refusal::Control(code),
                            Some(remote_hash),
                            out,
                        ),
                        _ => self.bump("ctl_unexpected"),
                    }
                }
            }
            other => {
                // an answer to something else (cannot happen: one at a time)
                self.busy = Some(other);
                self.bump("ctl_unexpected");
            }
        }
    }

    fn allow_applied(
        &mut self,
        version: Version,
        statics: &[[u8; 32]],
        revoked: u64,
        out: &mut Vec<Output>,
    ) {
        self.allow = Some((version, statics.iter().copied().collect()));
        out.push(Output::Event(Event::AllowlistApplied {
            id: self.id,
            version,
            sessions_closed: revoked,
        }));
    }

    /// After a (re)connection: `subscribe` answered, then `keyring.set` for
    /// every credential, then the Destination is up for the queue.
    fn next_restore(&mut self, pending: &mut VecDeque<DestHash>, out: &mut Vec<Output>) {
        while let Some(h) = pending.pop_front() {
            let op = self.creds.get(&h).map(|c| CtlOp::KeyringSet {
                blinded: c.remote.keyring_id(),
                key: c.key.clone(),
                statics: c.remote.statics.iter().map(|s| s.key).collect(),
            });
            if let Some(op) = op {
                let tok = self.tok();
                out.push(Output::Ctl { tok, op });
                self.busy = Some(Busy::Restore {
                    pending: std::mem::take(pending),
                    tok,
                });
                return;
            }
        }
        if let Conn::Restoring { session } = self.conn {
            self.conn = Conn::Up { session };
            self.ever_up = true;
            self.report_up(out);
        }
    }

    fn on_ctl_event(&mut self, e: CtlEvent, out: &mut Vec<Output>) {
        match e {
            CtlEvent::Verified { published } => {
                self.bump("ls_verified");
                if let Some(v) = self.version_of(published)
                    && self.e3_sent.is_none_or(|s| v > s)
                {
                    self.e3_sent = Some(v);
                    out.push(Output::Event(Event::LeaseSetVerified {
                        id: self.id,
                        version: v,
                    }));
                }
            }
            CtlEvent::SessionDown { static_key, reason } => {
                out.push(Output::Event(Event::SessionDown {
                    id: self.id,
                    static_key,
                    reason: DownReason::from_f5(&reason),
                }));
            }
            CtlEvent::OutboundRefused {
                remote,
                static_key,
                reason,
            } => {
                self.bump("outbound_refused");
                let Some(c) = self.creds.get(&remote) else {
                    return;
                };
                if !c.remote.x25519_statics().contains(&static_key) {
                    self.mismatch(remote, out);
                } else if reason == "allowlist" {
                    // the check before the send let it through (an allowlist
                    // the router changed since): the same answer
                    self.bump("e2_router");
                    out.push(Output::Event(Event::SendRefused {
                        id: self.id,
                        to: remote,
                    }));
                }
            }
            CtlEvent::Other(_) => self.bump("ctl_event_other"),
        }
    }

    fn mismatch(&mut self, remote: DestHash, out: &mut Vec<Output>) {
        if self.e6_sent.insert(remote) {
            self.bump("e6");
            out.push(Output::Event(Event::PeerKeyMismatch {
                id: self.id,
                remote_hash: remote,
            }));
        }
    }

    fn refuse(
        &mut self,
        action: ActionKind,
        version: Option<Version>,
        reason: Refusal,
        out: &mut Vec<Output>,
    ) {
        self.refuse_for(action, version, reason, None, out);
    }

    /// E8 naming the remote of a refused A5, A6 or A7.
    fn refuse_for(
        &mut self,
        action: ActionKind,
        version: Option<Version>,
        reason: Refusal,
        remote: Option<DestHash>,
        out: &mut Vec<Output>,
    ) {
        self.bump("e8");
        out.push(Output::Event(Event::Refused {
            id: self.id,
            action,
            version,
            reason,
            remote,
        }));
    }

    fn forget(&mut self, h: &DestHash) {
        self.creds.remove(h);
        self.e6_sent.remove(h);
        self.lookup_failed_at.remove(h);
        if let Some(p) = self.parked.remove(h) {
            self.add("send_dropped_cleared", p.len() as u64);
        }
        self.lookups.retain(|_, r| r != h);
    }

    // ----------------------------------------------------------------- order

    fn run_queue(&mut self, now: u64, out: &mut Vec<Output>) {
        while self.busy.is_none() {
            let Some(head) = self.queue.front() else {
                return;
            };
            let up = matches!(self.conn, Conn::Up { .. });
            match head.kind() {
                ActionKind::A3 => {
                    let a = self.queue.pop_front().expect("head");
                    self.set_clients(now, a, out);
                }
                ActionKind::A7 => {
                    let transient = matches!(
                        self.conn,
                        Conn::Connecting | Conn::CreatingSince { .. } | Conn::Restoring { .. }
                    );
                    if (!self.ever_up || transient) && self.conn != Conn::Closed {
                        if self.ending {
                            self.queue.pop_front();
                            continue;
                        }
                        // waits for A1, or for the few milliseconds of a
                        // (re)connection; while the router is away (Down)
                        // it is dropped below (the frame layer retries)
                        return;
                    }
                    let a = self.queue.pop_front().expect("head");
                    self.send(now, a, out);
                }
                ActionKind::A1 => {
                    // same keys (checked by the caller): nothing to do
                    self.queue.pop_front();
                }
                ActionKind::A2 => {
                    self.queue.pop_front();
                    self.close(out);
                    return;
                }
                ActionKind::A4 | ActionKind::A5 | ActionKind::A6 => {
                    if self.conn == Conn::Closed || (self.ending && !up) {
                        self.queue.pop_front();
                        continue;
                    }
                    if !up {
                        return; // applied when the router is back
                    }
                    let a = self.queue.pop_front().expect("head");
                    self.state_action(a, out);
                }
                ActionKind::A10 | ActionKind::A11 => {
                    self.queue.pop_front();
                }
            }
        }
    }

    fn close(&mut self, out: &mut Vec<Output>) {
        if let Some(session) = self.session() {
            out.push(Output::I2cp(ToRouter::DestroySession { session }));
        }
        self.report_down(out);
        self.conn = Conn::Closed;
        self.queue.clear();
        self.parked.clear();
        self.creds.clear();
        out.push(Output::Closed);
    }

    fn set_clients(&mut self, now: u64, a: Action, out: &mut Vec<Output>) {
        let Action::SetClients { version, keys, .. } = a else {
            return;
        };
        if self.clients.as_ref().is_some_and(|(v, _)| version <= *v)
            || self.ls_blocked.is_some_and(|b| version <= b)
        {
            self.bump("a3_ignored");
            return;
        }
        if keys.len() > MAX_CLIENT_KEYS {
            self.refuse(ActionKind::A3, Some(version), Refusal::TooManyKeys, out);
            return;
        }
        let own = x25519_public(&self.ls_private);
        let mut seen = BTreeSet::new();
        if keys
            .iter()
            .any(|k| !usable_x25519(k) || *k == own || !seen.insert(*k))
        {
            self.refuse(ActionKind::A3, Some(version), Refusal::BadKey, out);
            return;
        }
        self.clients = Some((version, keys));
        self.ls_blocked = None;
        self.ls_attempt = 0;
        // handed over now if a lease is live, else with the router's next
        // request (amendment item 3); answered either way
        self.publish(now, out);
    }

    fn state_action(&mut self, a: Action, out: &mut Vec<Output>) {
        match &a {
            Action::SetAllowlist {
                version, statics, ..
            } => {
                let version = *version;
                if !self.role.allowlist() {
                    self.refuse(ActionKind::A4, Some(version), Refusal::NoAllowlist, out);
                    return;
                }
                if self.allow.as_ref().is_some_and(|(v, _)| version <= *v) {
                    self.bump("a4_ignored");
                    return;
                }
                let want: BTreeSet<[u8; 32]> = statics.iter().copied().collect();
                let add: Vec<[u8; 32]> = want.difference(&self.router_allow).copied().collect();
                let remove: Vec<[u8; 32]> = self.router_allow.difference(&want).copied().collect();
                let statics = statics.clone();
                if add.is_empty() && remove.is_empty() {
                    self.allow_applied(version, &statics, 0, out);
                    return;
                }
                let tok = self.tok();
                let (op, stage_add) = if add.is_empty() {
                    (CtlOp::AllowlistRemove(remove.clone()), false)
                } else {
                    (CtlOp::AllowlistAdd(add), true)
                };
                out.push(Output::Ctl { tok, op });
                self.busy = Some(Busy::Allowlist {
                    action: a,
                    remove,
                    tok,
                    stage_add,
                });
            }
            Action::SetCredential { remote, key, .. } => {
                if !remote.statics.iter().any(|s| s.enc_type == ENC_TYPE_X25519) {
                    self.refuse_for(
                        ActionKind::A5,
                        None,
                        Refusal::NoX25519Key,
                        Some(remote.hash()),
                        out,
                    );
                    return;
                }
                if remote.statics.len() > MAX_CREDENTIAL_STATICS {
                    self.refuse_for(
                        ActionKind::A5,
                        None,
                        Refusal::TooManyKeys,
                        Some(remote.hash()),
                        out,
                    );
                    return;
                }
                let tok = self.tok();
                let op = CtlOp::KeyringSet {
                    blinded: remote.keyring_id(),
                    key: key.clone(),
                    statics: remote.statics.iter().map(|s| s.key).collect(),
                };
                out.push(Output::Ctl { tok, op });
                self.busy = Some(Busy::SetCred { action: a, tok });
            }
            Action::ClearCredential { remote_hash, .. } => {
                let Some(blinded) = self.creds.get(remote_hash).map(|c| c.remote.keyring_id())
                else {
                    // unknown to this transport (e.g. A6 again after a
                    // restart of the core): nothing at the router either
                    out.push(Output::Event(Event::CredentialCleared {
                        id: self.id,
                        remote_hash: *remote_hash,
                        existed: false,
                        sessions_closed: 0,
                    }));
                    return;
                };
                let tok = self.tok();
                let op = CtlOp::KeyringRemove { blinded };
                out.push(Output::Ctl { tok, op });
                self.busy = Some(Busy::ClearCred { action: a, tok });
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------------- sends

    /// The order of amendment item 2: E8 → E2 → down → lookup → E6 → send.
    fn send(&mut self, now: u64, a: Action, out: &mut Vec<Output>) {
        let Action::Send {
            to, kind, bytes, ..
        } = a
        else {
            return;
        };
        if self.conn == Conn::Closed {
            self.refuse_for(ActionKind::A7, None, Refusal::UnknownId, Some(to), out);
            return;
        }
        if bytes.len() > MAX_DATAGRAM {
            self.refuse_for(ActionKind::A7, None, Refusal::TooLarge, Some(to), out);
            return;
        }
        if !self.creds.contains_key(&to) {
            self.refuse_for(ActionKind::A7, None, Refusal::UnknownRemote, Some(to), out);
            return;
        }
        if self.off_allowlist(&to) {
            self.bump("e2");
            out.push(Output::Event(Event::SendRefused { id: self.id, to }));
            return;
        }
        let Some(session) = self
            .session()
            .filter(|_| matches!(self.conn, Conn::Up { .. }))
        else {
            self.bump("send_dropped_down");
            return;
        };
        if let Some(p) = self.parked.get_mut(&to) {
            p.push((kind, bytes));
            return;
        }
        if self
            .lookup_failed_at
            .get(&to)
            .is_some_and(|t| now < t + LOOKUP_HOLDOFF_MS)
        {
            self.bump("send_dropped_unresolved");
            return;
        }
        let b33 = self.creds[&to].remote.b33();
        let req = self.next_req;
        self.next_req = self.next_req.wrapping_add(1).max(1);
        self.lookups.insert(req, to);
        self.parked.insert(to, vec![(kind, bytes)]);
        self.bump("lookups");
        out.push(Output::I2cp(ToRouter::HostLookup {
            session,
            request_id: req,
            timeout_ms: LOOKUP_TIMEOUT_MS,
            query: Lookup::Name(b33),
        }));
    }

    /// E2: on a lane, the allowlist does not hold every type-4 static of
    /// the remote (amendment item 2).
    fn off_allowlist(&self, to: &DestHash) -> bool {
        if !self.role.allowlist() {
            return false;
        }
        let Some(c) = self.creds.get(to) else {
            return false;
        };
        let allow = self.allow.as_ref().map(|(_, s)| s);
        !c.remote
            .x25519_statics()
            .iter()
            .all(|k| allow.is_some_and(|a| a.contains(k)))
    }

    fn on_host_reply(
        &mut self,
        now: u64,
        req: u32,
        result: u8,
        dest: Option<Destination>,
        out: &mut Vec<Output>,
    ) {
        let Some(to) = self.lookups.remove(&req) else {
            return;
        };
        let sends = self.parked.remove(&to).unwrap_or_default();
        let dest = match dest {
            Some(d) if result == 0 => d,
            _ => {
                self.lookup_failed_at.insert(to, now);
                self.bump("lookup_failed");
                self.add("send_dropped_unresolved", sends.len() as u64);
                return;
            }
        };
        self.lookup_failed_at.remove(&to);
        if dest.ident_hash() != to {
            self.mismatch(to, out);
            return;
        }
        let Some(session) = self.session() else {
            return;
        };
        for (kind, bytes) in sends {
            // the allowlist may have changed while the lookup ran (an A6 has
            // already dropped what waited for its remote, `forget`)
            if self.off_allowlist(&to) {
                self.bump("e2");
                out.push(Output::Event(Event::SendRefused { id: self.id, to }));
                continue;
            }
            let payload = match kind {
                Kind::D2 => datagram::gzip_wrap(
                    PROTOCOL_DATAGRAM2,
                    0,
                    0,
                    &datagram::datagram2(&self.local, &to, &bytes),
                ),
                Kind::D3 => datagram::gzip_wrap(
                    PROTOCOL_DATAGRAM3,
                    0,
                    0,
                    &datagram::datagram3(&self.hash, &bytes),
                ),
            };
            let nonce = self.next_nonce;
            self.next_nonce = self.next_nonce.wrapping_add(1).max(1);
            self.bump("sent");
            out.push(Output::I2cp(ToRouter::SendMessage {
                session,
                to: dest.clone(),
                payload,
                nonce,
            }));
        }
    }
}

#[cfg(test)]
mod tests;

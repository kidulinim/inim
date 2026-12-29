//! `inim-transport-api`: the boundary between the INIM node and its I2P
//! transport, as data ([ADR-025]). The node (`inim-node`, sans-IO) emits
//! [`Action`]s that state the desired state of each local Destination; the
//! transport (`inim-transport`, async, owner of the I2CP and control
//! connections) applies them and answers with [`Event`]s.
//!
//! This crate holds only the types and the few rules both sides must read
//! the same way (session options by [`Role`], the order of decision 4 in
//! [`ActionKind`], the bounds). No I/O, no async, no engine.
//!
//! Secrets ([`DestKeys`], the key of [`Action::SetCredential`]) are zeroized
//! on drop and never printed: `Debug` shows addresses and sizes only.
//!
//! [ADR-025]: ../../docs/adr/ADR-025-core-transport-interface.md

use inim_i2cp::keys::{Destination, LocalKeys, x25519_public};
use zeroize::Zeroizing;

mod netdb;

pub use netdb::{
    FloodfillKind, MAX_FETCH_SEEDS, NETDB_PAYLOAD, NetdbAction, NetdbCopy, NetdbEvent,
};

/// A local Destination of the profile: assigned and persisted by the node,
/// never reused within a profile.
pub type LocalId = u32;

/// The version of a client list or an allowlist: grows strictly per
/// [`LocalId`], persisted by the node; one counter for each of the two.
pub type Version = u64;

/// An X25519 public key on a client list (ADR-018): a usable key (top bit
/// clear, not of small order; ADR-005 "Common rules").
pub type ClientKey = [u8; 32];

/// The identity hash of a Destination (SHA-256 of its 391 bytes).
pub type DestHash = [u8; 32];

/// Encryption type ECIES-X25519 (I2P crypto type 4).
pub const ENC_TYPE_X25519: u16 = 4;

/// Most keys on one client list, for every role: the bound of `inim-els`
/// (T = 82: the self entry, up to 3 leases, up to 78 clients; ADR-023).
pub const MAX_CLIENT_KEYS: usize = 78;

/// Most bytes of one datagram the node hands over (E-10's frame size: seven
/// tunnel messages).
pub const MAX_DATAGRAM: usize = 6_571;

/// What a local Destination is for; it decides the session options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// Lane `n` (1 … 8) of the profile (ADR-023): the contacts.
    Lane { n: u8 },
    /// The enrollment Destination of one-time invitations (ADR-005).
    Enrollment,
    /// A public contact link (ADR-005).
    Link { link_id: [u8; 16] },
}

impl Role {
    /// Whether the F-4 allowlist is on (`inim.allowlist=true`): lanes only.
    /// Enrollment and link Destinations take requests from anyone; the node
    /// accepts only `ENROLL_REQ` there.
    pub fn allowlist(&self) -> bool {
        matches!(self, Role::Lane { .. })
    }

    /// Whether the session uses the light tunnel settings (1–2 tunnels each
    /// way): enrollment and link Destinations.
    pub fn light_tunnels(&self) -> bool {
        matches!(self, Role::Enrollment | Role::Link { .. })
    }

    /// Whether the transport can open a Destination of this role now.
    pub fn supported(&self) -> bool {
        match self {
            Role::Lane { n } => (1..=8).contains(n),
            Role::Enrollment | Role::Link { .. } => true,
        }
    }
}

/// A public encryption key of a LeaseSet (`ecies_static_pub[]` of a card).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EncKey {
    pub enc_type: u16,
    pub key: [u8; 32],
}

/// A private encryption key of a local LeaseSet. Secret.
#[derive(Clone)]
pub struct SecretEncKey {
    pub enc_type: u16,
    pub key: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for SecretEncKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SecretEncKey(type {})", self.enc_type)
    }
}

/// Every key of one local Destination. Secret.
///
/// The Destination is `LocalKeys::from_parts(seed, crypto, padding)`; the
/// LeaseSet encryption keys are separate (spec §9.3), their public halves
/// are the card's `ecies_static_pub[]`. Today exactly one, of type 4.
#[derive(Clone)]
pub struct DestKeys {
    /// Ed25519 seed (sig type 7).
    pub seed: Zeroizing<[u8; 32]>,
    /// The identity's X25519 private key (crypto type 4).
    pub crypto: Zeroizing<[u8; 32]>,
    /// The padding block (public, part of the Destination).
    pub padding: [u8; 32],
    /// The LeaseSet encryption keys.
    pub ls_keys: Vec<SecretEncKey>,
}

impl DestKeys {
    /// The Destination and its signing key.
    pub fn local_keys(&self) -> LocalKeys {
        LocalKeys::from_parts(&self.seed, &self.crypto, &self.padding)
    }

    /// The private key of type 4 the LeaseSet is built with, if exactly one.
    pub fn x25519_ls_key(&self) -> Option<&[u8; 32]> {
        let mut it = self
            .ls_keys
            .iter()
            .filter(|k| k.enc_type == ENC_TYPE_X25519);
        match (it.next(), it.next()) {
            (Some(k), None) => Some(&k.key),
            _ => None,
        }
    }

    /// The public halves of the LeaseSet keys (what a card carries).
    pub fn ls_public(&self) -> Vec<EncKey> {
        self.ls_keys
            .iter()
            .filter(|k| k.enc_type == ENC_TYPE_X25519)
            .map(|k| EncKey {
                enc_type: k.enc_type,
                key: x25519_public(&k.key),
            })
            .collect()
    }

    /// Whether `other` holds the same keys (A1: the same `id` with other
    /// keys is refused, never replaced).
    pub fn same_as(&self, other: &DestKeys) -> bool {
        *self.seed == *other.seed
            && *self.crypto == *other.crypto
            && self.padding == other.padding
            && self.ls_keys.len() == other.ls_keys.len()
            && self
                .ls_keys
                .iter()
                .zip(&other.ls_keys)
                .all(|(a, b)| a.enc_type == b.enc_type && *a.key == *b.key)
    }
}

impl std::fmt::Debug for DestKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "DestKeys({}, {} LeaseSet key(s))",
            self.local_keys().destination().b32(),
            self.ls_keys.len()
        )
    }
}

/// A remote Destination as a card or an invitation gives it: the compact
/// form of ADR-005 and the expected LeaseSet encryption keys. `Debug`
/// prints no address: a remote is a contact's lane, and logged remotes add
/// up to a contact list (spec §4 "Logging", ADR-025 decision 5).
#[derive(Clone, PartialEq, Eq)]
pub struct RemoteRef {
    /// Ed25519 public key.
    pub signing: [u8; 32],
    /// The identity's X25519 public key.
    pub crypto: [u8; 32],
    /// The padding block.
    pub padding: [u8; 32],
    /// `ecies_static_pub[]`: the LeaseSet encryption keys it must use.
    pub statics: Vec<EncKey>,
}

impl std::fmt::Debug for RemoteRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RemoteRef({} static key(s))", self.statics.len())
    }
}

impl RemoteRef {
    /// The 391-byte Destination (INIM shape).
    pub fn destination(&self) -> Destination {
        Destination::from_parts(&self.signing, &self.crypto, &self.padding)
    }

    /// Its identity hash: the `remote_hash` of A6, A7 and the events.
    pub fn hash(&self) -> DestHash {
        self.destination().ident_hash()
    }

    /// Its b33 address with client authorisation (what the transport looks
    /// up, §7.10).
    pub fn b33(&self) -> String {
        self.destination().b33(true)
    }

    /// The F-1 key-ring id (`blinded` of `keyring.set`).
    pub fn keyring_id(&self) -> [u8; 32] {
        self.destination().keyring_id()
    }

    /// The type-4 keys of `statics` (the `static` of `keyring.set` and the
    /// keys the F-4 allowlist must hold for this remote).
    pub fn x25519_statics(&self) -> Vec<[u8; 32]> {
        self.statics
            .iter()
            .filter(|k| k.enc_type == ENC_TYPE_X25519)
            .map(|k| k.key)
            .collect()
    }

    /// The `RemoteRef` of a local Destination (tests, and the node's own
    /// view of its cards).
    pub fn of(keys: &DestKeys) -> RemoteRef {
        let lk = keys.local_keys();
        let d = lk.destination();
        RemoteRef {
            signing: d.signing_key(),
            crypto: d.crypto_key(),
            padding: keys.padding,
            statics: keys.ls_public(),
        }
    }
}

/// Which datagram the node's frame layer chose (§7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Datagram2: signed by the sender over the target's hash.
    D2,
    /// Datagram3: the sender's hash only, proven by the router.
    D3,
}

/// Node → transport (ADR-025 A1 … A7, A10, A11; A8 and A9:
/// [`NetdbAction`]).
#[derive(Clone)]
pub enum Action {
    /// A1: create the session of `id` with the options of `role`. The same
    /// `id` with the same keys: no-op; with other keys: refused.
    OpenDestination {
        id: LocalId,
        role: Role,
        keys: DestKeys,
    },
    /// A2: destroy the session, zeroize its keys. Unknown or closed: no-op.
    CloseDestination { id: LocalId },
    /// A3: the complete client list of `id` (≤ [`MAX_CLIENT_KEYS`]).
    SetClients {
        id: LocalId,
        version: Version,
        keys: Vec<ClientKey>,
    },
    /// A4: the complete F-4 allowlist of a lane.
    SetAllowlist {
        id: LocalId,
        version: Version,
        statics: Vec<[u8; 32]>,
    },
    /// A5: the key-ring entry of `id` for `remote` (one per pair; a new one
    /// replaces the old). `key` is secret.
    SetCredential {
        id: LocalId,
        remote: RemoteRef,
        key: Zeroizing<[u8; 32]>,
    },
    /// A6: remove the key-ring entry of `id` for `remote_hash`.
    ClearCredential { id: LocalId, remote_hash: DestHash },
    /// A7: one datagram from `id` to a remote it holds a credential for.
    Send {
        id: LocalId,
        to: DestHash,
        kind: Kind,
        bytes: Vec<u8>,
    },
    /// A10: `remote` may use streams on this lane (spec §7.11). `own_seed`
    /// (secret) and `peer_key` are the Ed25519 keys of the two for each other,
    /// held in memory only. The same values: no-op; others: the connections
    /// with the old ones are closed.
    SetStreamPeer {
        id: LocalId,
        remote: RemoteRef,
        own_seed: Zeroizing<[u8; 32]>,
        peer_key: [u8; 32],
    },
    /// A11: forget the keys of A10 for `remote_hash` and close its connections
    /// without a packet. Unknown: no-op.
    ClearStreamPeer { id: LocalId, remote_hash: DestHash },
}

impl Action {
    pub fn id(&self) -> LocalId {
        match self {
            Action::OpenDestination { id, .. }
            | Action::CloseDestination { id }
            | Action::SetClients { id, .. }
            | Action::SetAllowlist { id, .. }
            | Action::SetCredential { id, .. }
            | Action::ClearCredential { id, .. }
            | Action::Send { id, .. }
            | Action::SetStreamPeer { id, .. }
            | Action::ClearStreamPeer { id, .. } => *id,
        }
    }

    pub fn kind(&self) -> ActionKind {
        match self {
            Action::OpenDestination { .. } => ActionKind::A1,
            Action::CloseDestination { .. } => ActionKind::A2,
            Action::SetClients { .. } => ActionKind::A3,
            Action::SetAllowlist { .. } => ActionKind::A4,
            Action::SetCredential { .. } => ActionKind::A5,
            Action::ClearCredential { .. } => ActionKind::A6,
            Action::Send { .. } => ActionKind::A7,
            Action::SetStreamPeer { .. } => ActionKind::A10,
            Action::ClearStreamPeer { .. } => ActionKind::A11,
        }
    }

    /// The version of A3 and A4.
    pub fn version(&self) -> Option<Version> {
        match self {
            Action::SetClients { version, .. } | Action::SetAllowlist { version, .. } => {
                Some(*version)
            }
            _ => None,
        }
    }

    /// The remote an action concerns: A5 and A10 the remote's hash, A6 and A11
    /// their `remote_hash`, A7 the target; `None` for the others. E8 carries
    /// it.
    pub fn remote(&self) -> Option<DestHash> {
        match self {
            Action::SetCredential { remote, .. } | Action::SetStreamPeer { remote, .. } => {
                Some(remote.hash())
            }
            Action::ClearCredential { remote_hash, .. }
            | Action::ClearStreamPeer { remote_hash, .. } => Some(*remote_hash),
            Action::Send { to, .. } => Some(*to),
            _ => None,
        }
    }
}

impl std::fmt::Debug for Action {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Action::OpenDestination { id, role, keys } => {
                write!(f, "A1 Open {{ id: {id}, role: {role:?}, keys: {keys:?} }}")
            }
            Action::CloseDestination { id } => write!(f, "A2 Close {{ id: {id} }}"),
            Action::SetClients { id, version, keys } => write!(
                f,
                "A3 SetClients {{ id: {id}, version: {version}, {} key(s) }}",
                keys.len()
            ),
            Action::SetAllowlist {
                id,
                version,
                statics,
            } => {
                write!(
                    f,
                    "A4 SetAllowlist {{ id: {id}, version: {version}, {} key(s) }}",
                    statics.len()
                )
            }
            Action::SetCredential { id, .. } => write!(f, "A5 SetCredential {{ id: {id} }}"),
            Action::ClearCredential { id, .. } => write!(f, "A6 ClearCredential {{ id: {id} }}"),
            Action::Send {
                id, kind, bytes, ..
            } => write!(f, "A7 Send {{ id: {id}, {kind:?}, {} bytes }}", bytes.len()),
            Action::SetStreamPeer { id, .. } => write!(f, "A10 SetStreamPeer {{ id: {id} }}"),
            Action::ClearStreamPeer { id, .. } => write!(f, "A11 ClearStreamPeer {{ id: {id} }}"),
        }
    }
}

/// A1 … A7, A10 and A11, for [`Event::Refused`] and for the order of ADR-025
/// decision 4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionKind {
    A1,
    A2,
    A3,
    A4,
    A5,
    A6,
    A7,
    A10,
    A11,
}

impl ActionKind {
    /// A1 … A6 change the state of the Destination; per `id` each goes to
    /// the router only after the previous one was answered (A3 counts as
    /// answered once its LeaseSet is handed to the router, or kept for the
    /// router's first request when the session has no lease yet). A10 and A11
    /// concern the transport alone.
    pub fn is_state(self) -> bool {
        !matches!(self, ActionKind::A7 | ActionKind::A10 | ActionKind::A11)
    }

    /// The state actions a send (A7) of the same `id` waits for: those with
    /// a fast answer (the I2CP session status, the control channel). A3
    /// never delays a send (its confirmation is E3, seconds later).
    pub fn delays_sends(self) -> bool {
        matches!(
            self,
            ActionKind::A1 | ActionKind::A2 | ActionKind::A4 | ActionKind::A5 | ActionKind::A6
        )
    }
}

/// Why an action was refused (E8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// A1: the `id` is open with other keys.
    OtherKeys,
    /// A1: the keys have no single LeaseSet key of type 4. A5: the
    /// `RemoteRef` has no static key of type 4.
    NoX25519Key,
    /// A1: a role the transport cannot open yet ([`Role::supported`]).
    RoleNotSupported,
    /// A3: more than [`MAX_CLIENT_KEYS`] keys. A5: more than 16 static
    /// keys (the limit of `keyring.set`).
    TooManyKeys,
    /// A3: a key `inim-els` refuses (top bit set, small order, a duplicate,
    /// or the Destination's own LeaseSet key).
    BadKey,
    /// A3: the router refused the LeaseSet (F-12), twice.
    LeaseSetRefused,
    /// A4: the role has no F-4 allowlist.
    NoAllowlist,
    /// A7: more than [`MAX_DATAGRAM`] bytes.
    TooLarge,
    /// The `id` is not open.
    UnknownId,
    /// A6, A7: no credential of this `id` for that remote.
    UnknownRemote,
    /// The control channel answered `ok: false` with this code.
    Control(String),
}

/// Why an ECIES session ended (F-5 `session_down`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownReason {
    Expired,
    Terminated,
    /// F-1 key removal or F-4 allowlist removal.
    Revoked,
    /// A restarted peer's new session replaced it.
    Replaced,
    /// A reason this version does not know.
    Other(String),
}

impl DownReason {
    pub fn from_f5(s: &str) -> DownReason {
        match s {
            "expired" => DownReason::Expired,
            "terminated" => DownReason::Terminated,
            "revoked" => DownReason::Revoked,
            "replaced" => DownReason::Replaced,
            o => DownReason::Other(o.to_owned()),
        }
    }
}

/// How streams stand with a contact (E12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamState {
    /// The keys of A10 are there, and nothing is open.
    Ready,
    Connected,
    /// The last connection ended because nothing was open in it.
    Idle,
    Refused(StreamRefusal),
}

/// Why there is no connection with a contact. The node acts on
/// [`StreamRefusal::Key`] alone (spec §7.11 "Keys"); the rest is to be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum StreamRefusal {
    /// One of the two holds another key than the other uses.
    Key = 1,
    /// Another version of the stream plane.
    Version = 2,
    NoAnswer = 3,
    /// No place for one more connection.
    Full = 4,
    Fault = 5,
}

/// Transport → node (ADR-025 E1 … E9, E12; E10 and E11: [`NetdbEvent`]).
#[derive(Clone, PartialEq, Eq)]
pub enum Event {
    /// E1: a datagram whose sender the router proved (F-9); a Datagram2's
    /// signature also checked over this Destination's hash.
    Datagram {
        id: LocalId,
        from: DestHash,
        kind: Kind,
        bytes: Vec<u8>,
    },
    /// E2: MessageStatus 5 for a remote the allowlist of `id` does not hold.
    SendRefused { id: LocalId, to: DestHash },
    /// E3: the highest client-list version confirmed so far (C-6).
    LeaseSetVerified { id: LocalId, version: Version },
    /// E4: the router answered A4; `sessions_closed` = `revoked`.
    AllowlistApplied {
        id: LocalId,
        version: Version,
        sessions_closed: u64,
    },
    /// E5: the session is ready (its first LeaseSet taken) or down.
    DestinationState { id: LocalId, up: bool },
    /// E6: the remote's resolved Destination or LeaseSet keys do not match
    /// its `RemoteRef` (§7.6).
    PeerKeyMismatch { id: LocalId, remote_hash: DestHash },
    /// E7: F-5 `session_down`.
    SessionDown {
        id: LocalId,
        static_key: [u8; 32],
        reason: DownReason,
    },
    /// E8: an action was refused. `remote` names the remote the refused
    /// action concerned ([`Action::remote`]: A5, A6, A7), so that a refusal
    /// is matched to its contact however late it comes (owner decision
    /// 2026-12-20).
    Refused {
        id: LocalId,
        action: ActionKind,
        version: Option<Version>,
        reason: Refusal,
        remote: Option<DestHash>,
    },
    /// E9: the answer to A6.
    CredentialCleared {
        id: LocalId,
        remote_hash: DestHash,
        existed: bool,
        sessions_closed: u64,
    },
    /// E12.
    StreamPeer {
        id: LocalId,
        remote_hash: DestHash,
        state: StreamState,
    },
}

impl Event {
    pub fn id(&self) -> LocalId {
        match self {
            Event::Datagram { id, .. }
            | Event::SendRefused { id, .. }
            | Event::LeaseSetVerified { id, .. }
            | Event::AllowlistApplied { id, .. }
            | Event::DestinationState { id, .. }
            | Event::PeerKeyMismatch { id, .. }
            | Event::SessionDown { id, .. }
            | Event::Refused { id, .. }
            | Event::CredentialCleared { id, .. }
            | Event::StreamPeer { id, .. } => *id,
        }
    }
}

impl std::fmt::Debug for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Event::Datagram {
                id, kind, bytes, ..
            } => write!(
                f,
                "E1 Datagram {{ id: {id}, {kind:?}, {} bytes }}",
                bytes.len()
            ),
            Event::SendRefused { id, .. } => write!(f, "E2 SendRefused {{ id: {id} }}"),
            Event::LeaseSetVerified { id, version } => {
                write!(f, "E3 LeaseSetVerified {{ id: {id}, version: {version} }}")
            }
            Event::AllowlistApplied {
                id,
                version,
                sessions_closed,
            } => {
                write!(
                    f,
                    "E4 AllowlistApplied {{ id: {id}, version: {version}, sessions_closed: {sessions_closed} }}"
                )
            }
            Event::DestinationState { id, up } => {
                write!(f, "E5 DestinationState {{ id: {id}, up: {up} }}")
            }
            Event::PeerKeyMismatch { id, .. } => write!(f, "E6 PeerKeyMismatch {{ id: {id} }}"),
            Event::SessionDown { id, reason, .. } => {
                write!(f, "E7 SessionDown {{ id: {id}, {reason:?} }}")
            }
            Event::Refused {
                id,
                action,
                version,
                reason,
                ..
            } => {
                write!(
                    f,
                    "E8 Refused {{ id: {id}, {action:?}, version: {version:?}, {reason:?} }}"
                )
            }
            Event::CredentialCleared {
                id,
                existed,
                sessions_closed,
                ..
            } => {
                write!(
                    f,
                    "E9 CredentialCleared {{ id: {id}, existed: {existed}, sessions_closed: {sessions_closed} }}"
                )
            }
            Event::StreamPeer { id, state, .. } => {
                write!(f, "E12 StreamPeer {{ id: {id}, {state:?} }}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn remote_ref_is_the_local_destination() {
        for b in [1u8, 77, 200] {
            let k = keys(b);
            let r = RemoteRef::of(&k);
            let lk = k.local_keys();
            assert_eq!(r.destination().as_bytes(), lk.destination().as_bytes());
            assert_eq!(r.hash(), lk.destination().ident_hash());
            assert_eq!(r.b33(), lk.destination().b33(true));
            assert_eq!(r.keyring_id(), lk.destination().keyring_id());
            assert_eq!(
                r.x25519_statics(),
                vec![x25519_public(&[b.wrapping_add(3); 32])]
            );
            assert_eq!(k.x25519_ls_key(), Some(&[b.wrapping_add(3); 32]));
        }
    }

    #[test]
    fn keys_compare_and_need_one_x25519_key() {
        let a = keys(5);
        assert!(a.same_as(&keys(5)));
        assert!(!a.same_as(&keys(6)));
        let mut b = keys(5);
        b.ls_keys[0].key[0] ^= 1;
        assert!(!a.same_as(&b), "another LeaseSet key is other keys");
        let mut none = keys(5);
        none.ls_keys.clear();
        assert_eq!(none.x25519_ls_key(), None);
        let mut two = keys(5);
        two.ls_keys.push(SecretEncKey {
            enc_type: ENC_TYPE_X25519,
            key: Zeroizing::new([9; 32]),
        });
        assert_eq!(two.x25519_ls_key(), None);
        assert!(!a.same_as(&two), "one more LeaseSet key is other keys");
    }

    #[test]
    fn roles_and_order() {
        assert!(Role::Lane { n: 1 }.allowlist());
        assert!(!Role::Enrollment.allowlist() && !Role::Link { link_id: [0; 16] }.allowlist());
        assert!(Role::Enrollment.light_tunnels() && !Role::Lane { n: 2 }.light_tunnels());
        assert!(
            Role::Lane { n: 8 }.supported()
                && !Role::Lane { n: 9 }.supported()
                && !Role::Lane { n: 0 }.supported()
        );
        use ActionKind::*;
        assert_eq!(
            [A1, A2, A3, A4, A5, A6, A7].map(|k| k.is_state()),
            [true, true, true, true, true, true, false]
        );
        assert_eq!(
            [A1, A2, A3, A4, A5, A6, A7].map(|k| k.delays_sends()),
            [true, true, false, true, true, true, false]
        );
        assert_eq!(DownReason::from_f5("revoked"), DownReason::Revoked);
        assert_eq!(DownReason::from_f5("new"), DownReason::Other("new".into()));
    }

    /// The bounds are the ones `inim-els` and the frame layer enforce.
    #[test]
    fn bounds_match_their_crates() {
        assert_eq!(MAX_CLIENT_KEYS, inim_els::MAX_CLIENTS);
        assert_eq!(MAX_DATAGRAM, inim_wire::FRAME_SIZE);
    }

    #[test]
    fn debug_prints_no_secret() {
        let k = keys(0x5c);
        let a = Action::OpenDestination {
            id: 3,
            role: Role::Lane { n: 1 },
            keys: k.clone(),
        };
        let c = Action::SetCredential {
            id: 3,
            remote: RemoteRef::of(&keys(9)),
            key: Zeroizing::new([0x5c; 32]),
        };
        for s in [format!("{a:?}"), format!("{c:?}"), format!("{k:?}")] {
            assert!(!s.contains("5c5c") && !s.contains("92, 92"), "{s}");
        }
        // The own Destination's address is printed; a remote's never is,
        // neither as an address nor as its key bytes (hex, a derived
        // `[1, 2, …]` list or a `[01, 02, …]` hex list).
        assert!(format!("{k:?}").contains(".b32.i2p"));
        assert!(format!("{a:?}").contains(".b32.i2p"));
        let remote = RemoteRef::of(&keys(9));
        let b32 = remote.destination().b32();
        let hash = remote.hash();
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let list = |b: &[u8]| {
            b.iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let listx = |b: &[u8]| {
            b.iter()
                .map(|x| format!("{x:02x}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        for s in [format!("{c:?}"), format!("{remote:?}")] {
            assert!(!s.contains(&b32) && !s.contains(".b32.i2p"), "{s}");
            for part in [&remote.signing[..], &remote.crypto, &remote.padding, &hash] {
                assert!(!s.contains(&hex(&part[..8])), "{s}");
                assert!(!s.contains(&list(&part[..4])), "{s}");
                assert!(!s.contains(&listx(&part[..4])), "{s}");
            }
        }
        assert_eq!(a.kind(), ActionKind::A1);
        assert_eq!(a.id(), 3);
        let s = Action::SetClients {
            id: 4,
            version: 7,
            keys: vec![[1; 32]],
        };
        assert_eq!((s.kind(), s.version()), (ActionKind::A3, Some(7)));
    }
}

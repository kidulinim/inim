//! The network database for the request box (ADR-024, ADR-025 A8, A9, E10,
//! E11; patch D10).
//!
//! These belong to the profile, not to a local Destination: they carry no
//! [`LocalId`](crate::LocalId), wait for none of the actions A1 … A7, and
//! have a type of their own. The transport puts the payload under the
//! standard outer layer of a type-5 LeaseSet, signs it with the blinded key
//! of the day (`inim-els`) and hands it to floodfills of the asked kind
//! (`netdb.put`, `netdb.get`, fork requirement F-13).
//!
//! Slot seeds and payloads are opaque to it. A seed tells whoever has a
//! table of seeds which npub is meant, so neither is ever printed or logged.

/// Bytes of a payload: what the outer layer of a type-5 LeaseSet as long as
/// every INIM LeaseSet holds.
pub const NETDB_PAYLOAD: usize = 3_851;

/// Most seeds of one [`NetdbAction::Fetch`].
pub const MAX_FETCH_SEEDS: usize = 8;

/// Which floodfills an action goes to: the two routers keep a type-5
/// LeaseSet by different rules (ADR-024 "Facts").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FloodfillKind {
    /// i2pd: up to 18.2 h, days ahead of their time.
    I2pd,
    /// Java I2P: at most 16 minutes.
    Java,
}

/// Node → transport (ADR-025 A8, A9). Each takes its own pair of the
/// router's exploratory tunnels, picked anew: two of them must not be told
/// to come from one node.
#[derive(Clone, PartialEq, Eq)]
pub enum NetdbAction {
    /// A8: sends one record to the `floodfills` nearest of `kind` for the
    /// UTC day of `published`. Answered by E10.
    Publish {
        token: u64,
        seed: [u8; 32],
        /// Seconds; also the day of the blinded key.
        published: u32,
        /// Seconds after `published`.
        expires: u16,
        /// [`NETDB_PAYLOAD`] bytes.
        payload: Vec<u8>,
        kind: FloodfillKind,
        floodfills: u8,
    },
    /// A9: asks the `floodfills` nearest of `kind` for the records of each
    /// seed on the UTC day `day` (days since 1970-01-01), all of them,
    /// without stopping at the first answer. Answered by one E11 per seed.
    Fetch {
        token: u64,
        /// At most [`MAX_FETCH_SEEDS`].
        seeds: Vec<[u8; 32]>,
        day: u32,
        kind: FloodfillKind,
        floodfills: u8,
    },
}

impl NetdbAction {
    pub fn token(&self) -> u64 {
        match self {
            NetdbAction::Publish { token, .. } | NetdbAction::Fetch { token, .. } => *token,
        }
    }
}

impl std::fmt::Debug for NetdbAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NetdbAction::Publish {
                token,
                payload,
                kind,
                floodfills,
                ..
            } => write!(
                f,
                "A8 Publish {{ token: {token}, {} bytes, {floodfills} x {kind:?} }}",
                payload.len()
            ),
            NetdbAction::Fetch {
                token,
                seeds,
                kind,
                floodfills,
                ..
            } => write!(
                f,
                "A9 Fetch {{ token: {token}, {} slot(s), {floodfills} x {kind:?} }}",
                seeds.len()
            ),
        }
    }
}

/// One record as a floodfill keeps it, its outer layer taken off.
#[derive(Clone, PartialEq, Eq)]
pub struct NetdbCopy {
    /// As the record says, whatever it is: everyone who knows the npub can
    /// write one.
    pub published: u32,
    pub payload: Vec<u8>,
}

impl std::fmt::Debug for NetdbCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "NetdbCopy({} bytes)", self.payload.len())
    }
}

/// Transport → node (ADR-025 E10, E11). An action that cannot be carried out
/// (no router, no floodfill known) is answered with zeros; one that was
/// under way when the connection to the router was lost may never be.
#[derive(Clone, PartialEq, Eq)]
pub enum NetdbEvent {
    /// E10: the record was sent to `sent` floodfills — sent, not stored:
    /// a floodfill's confirmation says nothing about it (Java I2P confirms a
    /// record it refuses).
    Published { token: u64, sent: u8 },
    /// E11: what the floodfills hold for seed number `slot` of the fetch.
    Fetched {
        token: u64,
        /// The index in [`NetdbAction::Fetch`]'s `seeds`.
        slot: u8,
        day: u32,
        /// Every different copy; one whose outer layer does not open with
        /// the seed's keys is left out.
        copies: Vec<NetdbCopy>,
        /// Floodfills asked.
        asked: u8,
        /// Of them, those that answered that they hold none.
        answered_none: u8,
    },
}

impl NetdbEvent {
    pub fn token(&self) -> u64 {
        match self {
            NetdbEvent::Published { token, .. } | NetdbEvent::Fetched { token, .. } => *token,
        }
    }
}

impl std::fmt::Debug for NetdbEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NetdbEvent::Published { token, sent } => {
                write!(f, "E10 Published {{ token: {token}, sent: {sent} }}")
            }
            NetdbEvent::Fetched {
                token,
                slot,
                copies,
                asked,
                answered_none,
                ..
            } => write!(
                f,
                "E11 Fetched {{ token: {token}, slot: {slot}, {} copies, asked: {asked}, \
                 answered_none: {answered_none} }}",
                copies.len()
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn netdb_types() {
        assert_eq!(NETDB_PAYLOAD, inim_wire::request_box::RECORD_LEN);
        assert!(MAX_FETCH_SEEDS >= usize::from(inim_wire::request_box::BOX_SLOTS));
        // The outer layer around it (type byte not counted): blinded key
        // type and key, published, expires, flags, length, salt, signature.
        assert_eq!(
            2 + 32 + 4 + 2 + 2 + 2 + 32 + NETDB_PAYLOAD + 64,
            inim_els::LEASESET_LEN
        );
        let p = NetdbAction::Publish {
            token: 7,
            seed: [0x5c; 32],
            published: 1,
            expires: 2,
            payload: vec![0x5c; NETDB_PAYLOAD],
            kind: FloodfillKind::I2pd,
            floodfills: 4,
        };
        let g = NetdbAction::Fetch {
            token: 8,
            seeds: vec![[0x5c; 32]; 8],
            day: 3,
            kind: FloodfillKind::Java,
            floodfills: 2,
        };
        let e = NetdbEvent::Fetched {
            token: 8,
            slot: 1,
            day: 3,
            copies: vec![NetdbCopy {
                published: 1,
                payload: vec![0x5c; NETDB_PAYLOAD],
            }],
            asked: 2,
            answered_none: 1,
        };
        assert_eq!((p.token(), g.token(), e.token()), (7, 8, 8));
        for s in [format!("{p:?}"), format!("{g:?}"), format!("{e:?}")] {
            assert!(!s.contains("5c5c") && !s.contains("92, 92"), "{s}");
        }
    }
}

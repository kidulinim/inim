//! Frame bodies (spec §6.3, design `p3-binding.md` §2, §4, §5). Every body
//! is a CBOR map in the ADR-003 profile with exactly the keys listed; the
//! decoders refuse anything else.

use inim_cbor::{Key, Map, Value};

use crate::WireError;

pub(crate) fn map_of(buf: &[u8], allowed: &[&str]) -> Result<Map, WireError> {
    let v = inim_cbor::decode(buf)?;
    let Value::Map(m) = v else {
        return Err(WireError::Shape("body is not a map"));
    };
    for k in m.keys() {
        if !allowed.contains(&k.0.as_str()) {
            return Err(WireError::Shape("unknown body key"));
        }
    }
    Ok(m)
}

pub(crate) fn bytes_field<'a>(m: &'a Map, key: &str) -> Option<&'a [u8]> {
    m.get(&Key::from(key)).and_then(Value::as_bytes)
}

pub(crate) fn id16(m: &Map, key: &str) -> Result<[u8; 16], WireError> {
    bytes_field(m, key)
        .ok_or(WireError::Shape("id field missing"))?
        .try_into()
        .map_err(|_| WireError::Shape("id field is not 16 bytes"))
}

/// The empty body of `KP_FETCH` and `PING`.
pub fn empty_body() -> Vec<u8> {
    vec![0xa0]
}

/// Accepts only the empty map.
pub fn decode_empty(buf: &[u8]) -> Result<(), WireError> {
    let m = map_of(buf, &[])?;
    if m.is_empty() {
        Ok(())
    } else {
        Err(WireError::Shape("body must be empty"))
    }
}

/// What an `EVENT` carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventKind {
    /// A group message; `g` is the group delivery address (the MLS group id).
    Group { g: Vec<u8> },
    /// A Welcome to the receiving account.
    Welcome,
}

/// `EVENT` body: `{k, g?, m}` (ADR-021 item 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventBody {
    pub kind: EventKind,
    /// Group message: the MLS message wrapped under its epoch's key
    /// (ADR-021 item 1); Welcome: the MLS Welcome bytes.
    pub m: Vec<u8>,
}

impl EventBody {
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        let mut m = Map::new();
        match &self.kind {
            EventKind::Group { g } => {
                m.insert(Key::from("k"), Value::Uint(0));
                m.insert(Key::from("g"), Value::Bytes(g.clone()));
            }
            EventKind::Welcome => {
                m.insert(Key::from("k"), Value::Uint(1));
            }
        }
        m.insert(Key::from("m"), Value::Bytes(self.m.clone()));
        Ok(inim_cbor::encode(&Value::Map(m))?)
    }

    pub fn decode(buf: &[u8]) -> Result<EventBody, WireError> {
        let m = map_of(buf, &["k", "g", "m"])?;
        let k = m
            .get(&Key::from("k"))
            .and_then(Value::as_uint)
            .ok_or(WireError::Shape("k missing"))?;
        let mls = bytes_field(&m, "m")
            .ok_or(WireError::Shape("m missing"))?
            .to_vec();
        if mls.is_empty() {
            return Err(WireError::Shape("m is empty"));
        }
        let g = bytes_field(&m, "g");
        let kind = match (k, g) {
            (0, Some(g)) if !g.is_empty() => EventKind::Group { g: g.to_vec() },
            (0, _) => return Err(WireError::Shape("group EVENT without g")),
            (1, None) => EventKind::Welcome,
            (1, Some(_)) => return Err(WireError::Shape("Welcome EVENT with g")),
            _ => return Err(WireError::Shape("unknown EVENT kind")),
        };
        Ok(EventBody { kind, m: mls })
    }
}

/// ACK levels (§8.2; ADR-021 item 3, corrected in Phase 5 patch 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AckLevel {
    /// With `frags`: the receiver holds these fragments, or, with an empty
    /// list, nothing: the frame came, and it can do nothing with it yet
    /// (Phase 5 patch 2). Without: it holds
    /// the whole frame durably but has not opened it (yet), or it took a
    /// `PING` or a `HELLO`.
    Received = 0,
    /// The frame did what it carries: an application message is stored, a
    /// commit, a proposal or a Welcome is taken (H3).
    Delivered = 1,
    /// The receiver has the whole frame and will never read it (its keys are
    /// gone, or it left the branch it was made on): the sender encrypts the
    /// message again. For a commit, a proposal or a Welcome the same as
    /// `Delivered`: nothing more is owed.
    Unreadable = 2,
}

/// One acknowledged frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AckEntry {
    pub id: [u8; 16],
    pub level: AckLevel,
    /// Fragment indices held, for a RECEIVED of a fragmented frame; empty:
    /// nothing is held, the sender is to try again.
    pub frags: Option<Vec<u16>>,
}

/// `ACK` body: `{a: [entries], d?: [epoch, 8 bytes]}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AckBody {
    pub entries: Vec<AckEntry>,
    /// Diagnostic after ingest: the receiver's epoch and an 8-byte commitment
    /// to its epoch (§6.7 "ACK diagnostics").
    pub diag: Option<(u64, [u8; 8])>,
}

/// At most this many entries in one `ACK`.
pub const MAX_ACK_ENTRIES: usize = 64;

impl AckBody {
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        if self.entries.is_empty() || self.entries.len() > MAX_ACK_ENTRIES {
            return Err(WireError::Shape("ACK needs 1..=64 entries"));
        }
        let entries = self
            .entries
            .iter()
            .map(|e| {
                let mut m = Map::new();
                m.insert(Key::from("i"), Value::Bytes(e.id.to_vec()));
                m.insert(Key::from("l"), Value::Uint(e.level as u64));
                if let Some(f) = &e.frags {
                    m.insert(
                        Key::from("f"),
                        Value::Array(f.iter().map(|i| Value::Uint(u64::from(*i))).collect()),
                    );
                }
                Value::Map(m)
            })
            .collect();
        let mut m = Map::new();
        m.insert(Key::from("a"), Value::Array(entries));
        if let Some((epoch, c)) = self.diag {
            m.insert(
                Key::from("d"),
                Value::Array(vec![Value::Uint(epoch), Value::Bytes(c.to_vec())]),
            );
        }
        Ok(inim_cbor::encode(&Value::Map(m))?)
    }

    pub fn decode(buf: &[u8]) -> Result<AckBody, WireError> {
        let m = map_of(buf, &["a", "d"])?;
        let a = m
            .get(&Key::from("a"))
            .and_then(Value::as_array)
            .ok_or(WireError::Shape("a missing"))?;
        if a.is_empty() || a.len() > MAX_ACK_ENTRIES {
            return Err(WireError::Shape("ACK needs 1..=64 entries"));
        }
        let mut entries = Vec::with_capacity(a.len());
        for e in a {
            let Value::Map(em) = e else {
                return Err(WireError::Shape("ACK entry is not a map"));
            };
            for k in em.keys() {
                if !matches!(k.0.as_str(), "i" | "l" | "f") {
                    return Err(WireError::Shape("unknown ACK entry key"));
                }
            }
            let id = id16(em, "i")?;
            let level = match em.get(&Key::from("l")).and_then(Value::as_uint) {
                Some(0) => AckLevel::Received,
                Some(1) => AckLevel::Delivered,
                Some(2) => AckLevel::Unreadable,
                _ => return Err(WireError::Shape("ACK level")),
            };
            let frags = match em.get(&Key::from("f")) {
                None => None,
                Some(f) => {
                    let f = f.as_array().ok_or(WireError::Shape("f is not an array"))?;
                    if f.len() > crate::MAX_FRAGMENTS {
                        return Err(WireError::Shape("f takes 64 indices at most"));
                    }
                    let mut out = Vec::with_capacity(f.len());
                    for i in f {
                        match i.as_uint() {
                            Some(i) if i < crate::MAX_FRAGMENTS as u64 => out.push(i as u16),
                            _ => return Err(WireError::Shape("fragment index")),
                        }
                    }
                    if out.windows(2).any(|w| w[0] >= w[1]) {
                        return Err(WireError::Shape("f must be strictly ascending"));
                    }
                    Some(out)
                }
            };
            if frags.is_some() && level != AckLevel::Received {
                return Err(WireError::Shape("only RECEIVED carries a fragment list"));
            }
            entries.push(AckEntry { id, level, frags });
        }
        let diag = match m.get(&Key::from("d")) {
            None => None,
            Some(d) => {
                let d = d.as_array().ok_or(WireError::Shape("d"))?;
                let [e, c] = d else {
                    return Err(WireError::Shape("d is not [epoch, commitment]"));
                };
                let e = e.as_uint().ok_or(WireError::Shape("d epoch"))?;
                let c: [u8; 8] = c
                    .as_bytes()
                    .ok_or(WireError::Shape("d commitment"))?
                    .try_into()
                    .map_err(|_| WireError::Shape("d commitment is not 8 bytes"))?;
                Some((e, c))
            }
        };
        Ok(AckBody { entries, diag })
    }
}

/// What a `KP_RESP` answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KpResult {
    /// The KeyPackage bytes (TLS-serialized MLS KeyPackage).
    KeyPackage(Vec<u8>),
    /// An error code (`kp_unavailable`, `not_authorized`, …), ≤ 32 ASCII bytes.
    Error(String),
}

/// `KP_RESP` body: `{q: request id, k: bytes}` or `{q, e: code}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KpResp {
    pub q: [u8; 16],
    pub result: KpResult,
}

/// Largest KeyPackage carried (a KeyPackage is about 450 bytes).
pub const MAX_KEY_PACKAGE: usize = 4096;

impl KpResp {
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        let mut m = Map::new();
        m.insert(Key::from("q"), Value::Bytes(self.q.to_vec()));
        match &self.result {
            KpResult::KeyPackage(k) => {
                if k.is_empty() || k.len() > MAX_KEY_PACKAGE {
                    return Err(WireError::Shape("KeyPackage size"));
                }
                m.insert(Key::from("k"), Value::Bytes(k.clone()));
            }
            KpResult::Error(e) => {
                check_code(e)?;
                m.insert(Key::from("e"), Value::Text(e.clone()));
            }
        }
        Ok(inim_cbor::encode(&Value::Map(m))?)
    }

    pub fn decode(buf: &[u8]) -> Result<KpResp, WireError> {
        let m = map_of(buf, &["q", "k", "e"])?;
        let q = id16(&m, "q")?;
        let result = match (
            bytes_field(&m, "k"),
            m.get(&Key::from("e")).and_then(Value::as_text),
        ) {
            (Some(k), None) if !k.is_empty() && k.len() <= MAX_KEY_PACKAGE => {
                KpResult::KeyPackage(k.to_vec())
            }
            (None, Some(e)) => {
                check_code(e)?;
                KpResult::Error(e.to_owned())
            }
            _ => return Err(WireError::Shape("KP_RESP needs exactly one of k, e")),
        };
        Ok(KpResp { q, result })
    }
}

fn check_code(e: &str) -> Result<(), WireError> {
    if e.is_empty()
        || e.len() > 32
        || !e
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit())
    {
        return Err(WireError::Shape("error code"));
    }
    Ok(())
}

/// `HELLO` body: `{vs: [versions], fs: [features], mf: max frame size}`.
///
/// The one frame that stays as it is for ever (Phase 5 patch P5.5): always of
/// wire version 1, whatever versions its sender speaks, so that two nodes that
/// have none in common can still tell each other so (RFC 8999 keeps QUIC's
/// version negotiation in the same way). A later node may say more in it: keys
/// it adds are skipped. A feature the other side has to know, or the two do not
/// understand each other, has a name that ends in [`NEEDED`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloBody {
    pub versions: Vec<u64>,
    pub features: Vec<String>,
    pub max_frame: u64,
}

/// The end of the name of a feature that has to be known (`"name!"`).
pub const NEEDED: char = '!';

impl HelloBody {
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        let mut m = Map::new();
        m.insert(
            Key::from("vs"),
            Value::Array(self.versions.iter().map(|v| Value::Uint(*v)).collect()),
        );
        m.insert(
            Key::from("fs"),
            Value::Array(
                self.features
                    .iter()
                    .map(|f| Value::Text(f.clone()))
                    .collect(),
            ),
        );
        m.insert(Key::from("mf"), Value::Uint(self.max_frame));
        Ok(inim_cbor::encode(&Value::Map(m))?)
    }

    pub fn decode(buf: &[u8]) -> Result<HelloBody, WireError> {
        let v = inim_cbor::decode(buf)?;
        let m = v.as_map().ok_or(WireError::Shape("body is not a map"))?;
        let versions = m
            .get(&Key::from("vs"))
            .and_then(Value::as_array)
            .ok_or(WireError::Shape("vs"))?
            .iter()
            .map(|v| v.as_uint().ok_or(WireError::Shape("version")))
            .collect::<Result<Vec<_>, _>>()?;
        if versions.is_empty() {
            return Err(WireError::Shape("no version"));
        }
        let features = m
            .get(&Key::from("fs"))
            .and_then(Value::as_array)
            .ok_or(WireError::Shape("fs"))?
            .iter()
            .map(|f| {
                f.as_text()
                    .map(str::to_owned)
                    .ok_or(WireError::Shape("feature"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let max_frame = m
            .get(&Key::from("mf"))
            .and_then(Value::as_uint)
            .ok_or(WireError::Shape("mf"))?;
        Ok(HelloBody {
            versions,
            features,
            max_frame,
        })
    }
}

/// Length of a Welcome's transport id (ADR-021).
pub const WELCOME_ID_LEN: usize = 32;

/// What an `OFFER_STATE` says of a rejoin offer (ADR-021 item 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferState {
    /// The commit the offer's Welcome came from is on its author's selected
    /// branch.
    Current,
    /// It is not (any more).
    Withdrawn,
}

/// `OFFER_STATE` body: `{w, n, s}` — the author's state `s` (0 current,
/// 1 withdrawn) of the offer whose Welcome has transport id `w`, with its
/// sequence number `n` (it grows on every change); or `{w}` alone — the
/// invitee's query for that state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferStateBody {
    pub welcome: [u8; WELCOME_ID_LEN],
    /// `None` for a query.
    pub state: Option<(u64, OfferState)>,
}

impl OfferStateBody {
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        let mut m = Map::new();
        m.insert(Key::from("w"), Value::Bytes(self.welcome.to_vec()));
        if let Some((n, s)) = self.state {
            m.insert(Key::from("n"), Value::Uint(n));
            let code = match s {
                OfferState::Current => 0,
                OfferState::Withdrawn => 1,
            };
            m.insert(Key::from("s"), Value::Uint(code));
        }
        Ok(inim_cbor::encode(&Value::Map(m))?)
    }

    pub fn decode(buf: &[u8]) -> Result<OfferStateBody, WireError> {
        let m = map_of(buf, &["w", "n", "s"])?;
        let welcome: [u8; WELCOME_ID_LEN] = bytes_field(&m, "w")
            .ok_or(WireError::Shape("w missing"))?
            .try_into()
            .map_err(|_| WireError::Shape("w is not 32 bytes"))?;
        let n = m.get(&Key::from("n"));
        let s = m.get(&Key::from("s"));
        let state = match (n, s) {
            (None, None) => None,
            (Some(n), Some(s)) => {
                let n = n.as_uint().ok_or(WireError::Shape("n"))?;
                let s = match s.as_uint() {
                    Some(0) => OfferState::Current,
                    Some(1) => OfferState::Withdrawn,
                    _ => return Err(WireError::Shape("s")),
                };
                Some((n, s))
            }
            _ => {
                return Err(WireError::Shape(
                    "OFFER_STATE needs both n and s or neither",
                ));
            }
        };
        Ok(OfferStateBody { welcome, state })
    }
}

/// Bound of a `RECOVERY` group id (MDK `MAX_GROUP_RECOVERY_GROUP_ID_BYTES`).
pub const RECOVERY_MAX_GROUP_ID: usize = 1024;
/// Bound of a `RECOVERY` grant's KeyPackage (MDK
/// `MAX_GROUP_RECOVERY_KEY_PACKAGE_BYTES`).
pub const RECOVERY_MAX_KEY_PACKAGE: usize = 16 * 1024;
/// Bound of a `RECOVERY` grant's device signature (MDK
/// `MAX_GROUP_RECOVERY_SIGNATURE_BYTES`).
pub const RECOVERY_MAX_SIGNATURE: usize = 8 * 1024;

/// The coordinator's binding of a recovery to one exact leaf on its branch
/// (MDK `GroupRecoverySource`; ADR-021 item 10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoverySource {
    pub epoch: u64,
    pub epoch_authenticator_hash: [u8; 32],
    pub leaf_index: u32,
    pub leaf_hash: [u8; 32],
    pub device_key_hash: [u8; 32],
    pub coordinator_key_hash: [u8; 32],
}

/// One step of the recovery handshake (MDK `GroupRecoveryBody`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryStep {
    /// The halted member asks: `d` = SHA-256 of its copy's MLS signature key.
    Request { device_key_hash: [u8; 32] },
    /// The coordinator answers with the exact leaf it would replace.
    Challenge { source: RecoverySource },
    /// The halted member's fresh KeyPackage, signed with its old leaf key.
    Grant {
        source: RecoverySource,
        key_package: Vec<u8>,
        device_signature: Vec<u8>,
    },
}

/// `RECOVERY` body (ADR-021 item 10): `{g, r, x, k, …}` — group id `g`,
/// request id `r` (32 bytes), expiry `x` (Unix seconds), step `k` (0
/// request with `d`; 1 challenge with `s`; 2 grant with `s`, `p`, `sig`).
/// `s` is `{e, a, l, h, d, c}`: epoch, epoch-authenticator hash, leaf index,
/// leaf hash, device-key hash, coordinator-key hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryBody {
    pub group: Vec<u8>,
    pub request: [u8; 32],
    pub expires_at: u64,
    pub step: RecoveryStep,
}

fn source_value(s: &RecoverySource) -> Value {
    let mut m = Map::new();
    m.insert(Key::from("e"), Value::Uint(s.epoch));
    m.insert(
        Key::from("a"),
        Value::Bytes(s.epoch_authenticator_hash.to_vec()),
    );
    m.insert(Key::from("l"), Value::Uint(u64::from(s.leaf_index)));
    m.insert(Key::from("h"), Value::Bytes(s.leaf_hash.to_vec()));
    m.insert(Key::from("d"), Value::Bytes(s.device_key_hash.to_vec()));
    m.insert(
        Key::from("c"),
        Value::Bytes(s.coordinator_key_hash.to_vec()),
    );
    Value::Map(m)
}

fn b32(m: &Map, key: &'static str) -> Result<[u8; 32], WireError> {
    bytes_field(m, key)
        .ok_or(WireError::Shape(key))?
        .try_into()
        .map_err(|_| WireError::Shape(key))
}

fn source_of(m: &Map) -> Result<RecoverySource, WireError> {
    let s = m
        .get(&Key::from("s"))
        .and_then(Value::as_map)
        .ok_or(WireError::Shape("s"))?;
    for k in s.keys() {
        if !matches!(k.0.as_str(), "e" | "a" | "l" | "h" | "d" | "c") {
            return Err(WireError::Shape("unknown source key"));
        }
    }
    let leaf = s
        .get(&Key::from("l"))
        .and_then(Value::as_uint)
        .ok_or(WireError::Shape("l"))?;
    Ok(RecoverySource {
        epoch: s
            .get(&Key::from("e"))
            .and_then(Value::as_uint)
            .ok_or(WireError::Shape("e"))?,
        epoch_authenticator_hash: b32(s, "a")?,
        leaf_index: u32::try_from(leaf).map_err(|_| WireError::Shape("l"))?,
        leaf_hash: b32(s, "h")?,
        device_key_hash: b32(s, "d")?,
        coordinator_key_hash: b32(s, "c")?,
    })
}

impl RecoveryBody {
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        self.check()?;
        let mut m = Map::new();
        m.insert(Key::from("g"), Value::Bytes(self.group.clone()));
        m.insert(Key::from("r"), Value::Bytes(self.request.to_vec()));
        m.insert(Key::from("x"), Value::Uint(self.expires_at));
        match &self.step {
            RecoveryStep::Request { device_key_hash } => {
                m.insert(Key::from("k"), Value::Uint(0));
                m.insert(Key::from("d"), Value::Bytes(device_key_hash.to_vec()));
            }
            RecoveryStep::Challenge { source } => {
                m.insert(Key::from("k"), Value::Uint(1));
                m.insert(Key::from("s"), source_value(source));
            }
            RecoveryStep::Grant {
                source,
                key_package,
                device_signature,
            } => {
                m.insert(Key::from("k"), Value::Uint(2));
                m.insert(Key::from("s"), source_value(source));
                m.insert(Key::from("p"), Value::Bytes(key_package.clone()));
                m.insert(Key::from("sig"), Value::Bytes(device_signature.clone()));
            }
        }
        Ok(inim_cbor::encode(&Value::Map(m))?)
    }

    fn check(&self) -> Result<(), WireError> {
        if self.group.is_empty() || self.group.len() > RECOVERY_MAX_GROUP_ID {
            return Err(WireError::Shape("g"));
        }
        if self.expires_at == 0 {
            return Err(WireError::Shape("x"));
        }
        if let RecoveryStep::Grant {
            key_package,
            device_signature,
            ..
        } = &self.step
        {
            if key_package.is_empty() || key_package.len() > RECOVERY_MAX_KEY_PACKAGE {
                return Err(WireError::Shape("p"));
            }
            if device_signature.is_empty() || device_signature.len() > RECOVERY_MAX_SIGNATURE {
                return Err(WireError::Shape("sig"));
            }
        }
        Ok(())
    }

    pub fn decode(buf: &[u8]) -> Result<RecoveryBody, WireError> {
        let m = map_of(buf, &["g", "r", "x", "k", "d", "s", "p", "sig"])?;
        let k = m
            .get(&Key::from("k"))
            .and_then(Value::as_uint)
            .ok_or(WireError::Shape("k"))?;
        let has = |key: &str| m.contains_key(&Key::from(key));
        let allowed: &[&str] = match k {
            0 => &["d"],
            1 => &["s"],
            2 => &["s", "p", "sig"],
            _ => return Err(WireError::Shape("k")),
        };
        for key in ["d", "s", "p", "sig"] {
            if has(key) != allowed.contains(&key) {
                return Err(WireError::Shape("RECOVERY keys do not match its step"));
            }
        }
        let step = match k {
            0 => RecoveryStep::Request {
                device_key_hash: b32(&m, "d")?,
            },
            1 => RecoveryStep::Challenge {
                source: source_of(&m)?,
            },
            _ => RecoveryStep::Grant {
                source: source_of(&m)?,
                key_package: bytes_field(&m, "p").ok_or(WireError::Shape("p"))?.to_vec(),
                device_signature: bytes_field(&m, "sig")
                    .ok_or(WireError::Shape("sig"))?
                    .to_vec(),
            },
        };
        let body = RecoveryBody {
            group: bytes_field(&m, "g").ok_or(WireError::Shape("g"))?.to_vec(),
            request: b32(&m, "r")?,
            expires_at: m
                .get(&Key::from("x"))
                .and_then(Value::as_uint)
                .ok_or(WireError::Shape("x"))?,
            step,
        };
        body.check()?;
        Ok(body)
    }
}

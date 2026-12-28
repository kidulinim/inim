//! The frame (§6.3) and its type registry (ADR-003).

use inim_cbor::{Key, Map, Value};

use crate::{FRAME_SIZE, MAX_FRAGMENTS, WIRE_VERSION, WireError};

/// Frame types (ADR-003 registry). Codes 32–36 are reserved for relays and
/// 48–50 for group hubs (§19); they are refused like unknown types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FrameType {
    Hello = 1,
    Event = 2,
    Ack = 3,
    KpFetch = 4,
    KpResp = 5,
    SyncReq = 6,
    SyncResp = 7,
    EnrollReq = 8,
    EnrollResp = 9,
    Ping = 10,
    OfferState = 11,
    Recovery = 12,
}

impl FrameType {
    pub const ALL: [FrameType; 12] = [
        FrameType::Hello,
        FrameType::Event,
        FrameType::Ack,
        FrameType::KpFetch,
        FrameType::KpResp,
        FrameType::SyncReq,
        FrameType::SyncResp,
        FrameType::EnrollReq,
        FrameType::EnrollResp,
        FrameType::Ping,
        FrameType::OfferState,
        FrameType::Recovery,
    ];

    pub fn code(self) -> u64 {
        self as u64
    }

    pub fn from_code(code: u64) -> Result<FrameType, WireError> {
        FrameType::ALL
            .iter()
            .copied()
            .find(|t| t.code() == code)
            .ok_or(if is_reserved(code) {
                WireError::ReservedType(code)
            } else {
                WireError::UnknownType(code)
            })
    }

    pub fn name(self) -> &'static str {
        match self {
            FrameType::Hello => "HELLO",
            FrameType::Event => "EVENT",
            FrameType::Ack => "ACK",
            FrameType::KpFetch => "KP_FETCH",
            FrameType::KpResp => "KP_RESP",
            FrameType::SyncReq => "SYNC_REQ",
            FrameType::SyncResp => "SYNC_RESP",
            FrameType::EnrollReq => "ENROLL_REQ",
            FrameType::EnrollResp => "ENROLL_RESP",
            FrameType::Ping => "PING",
            FrameType::OfferState => "OFFER_STATE",
            FrameType::Recovery => "RECOVERY",
        }
    }
}

/// Reserved codes: relays (§19) and group hubs.
pub fn is_reserved(code: u64) -> bool {
    (32..=36).contains(&code) || (48..=50).contains(&code)
}

/// One frame: one datagram payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub t: FrameType,
    pub id: [u8; 16],
    /// `(index, count)` on fragments; `count` is 2…[`MAX_FRAGMENTS`].
    pub frag: Option<(u16, u16)>,
    pub body: Vec<u8>,
}

impl Frame {
    pub fn new(t: FrameType, id: [u8; 16], body: Vec<u8>) -> Frame {
        Frame {
            t,
            id,
            frag: None,
            body,
        }
    }

    fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert(Key::from("v"), Value::Uint(WIRE_VERSION));
        m.insert(Key::from("t"), Value::Uint(self.t.code()));
        m.insert(Key::from("id"), Value::Bytes(self.id.to_vec()));
        if let Some((i, n)) = self.frag {
            m.insert(
                Key::from("fr"),
                Value::Array(vec![Value::Uint(u64::from(i)), Value::Uint(u64::from(n))]),
            );
        }
        m.insert(Key::from("b"), Value::Bytes(self.body.clone()));
        Value::Map(m)
    }

    /// Canonical encoding; refuses a result longer than [`FRAME_SIZE`] and
    /// an invalid fragment header.
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        if let Some((i, n)) = self.frag {
            check_frag(u64::from(i), u64::from(n))?;
        }
        let out = inim_cbor::encode(&self.to_value())?;
        if out.len() > FRAME_SIZE {
            return Err(WireError::TooLong(out.len()));
        }
        Ok(out)
    }

    /// Encoded length without the size limit (for planning fragmentation).
    pub fn encoded_len(&self) -> Result<usize, WireError> {
        Ok(inim_cbor::encode(&self.to_value())?.len())
    }

    /// Strict decoding: the input must be one canonical frame of at most
    /// [`FRAME_SIZE`] bytes with exactly the frame keys.
    pub fn decode(buf: &[u8]) -> Result<Frame, WireError> {
        if buf.len() > FRAME_SIZE {
            return Err(WireError::TooLong(buf.len()));
        }
        let v = inim_cbor::decode(buf)?;
        let m = v.as_map().ok_or(WireError::Shape("frame is not a map"))?;
        // The version first: whatever a frame of another one looks like, it is
        // of another one.
        let ver = m
            .get(&Key::from("v"))
            .and_then(Value::as_uint)
            .ok_or(WireError::Shape("v missing or not a uint"))?;
        if ver != WIRE_VERSION {
            return Err(WireError::ProtocolMismatch(ver));
        }
        for k in m.keys() {
            if !matches!(k.0.as_str(), "v" | "t" | "id" | "fr" | "b") {
                return Err(WireError::Shape("unknown frame key"));
            }
        }
        let t = m
            .get(&Key::from("t"))
            .and_then(Value::as_uint)
            .ok_or(WireError::Shape("t missing or not a uint"))?;
        let t = FrameType::from_code(t)?;
        let id = m
            .get(&Key::from("id"))
            .and_then(Value::as_bytes)
            .ok_or(WireError::Shape("id missing or not bytes"))?;
        let id: [u8; 16] = id
            .try_into()
            .map_err(|_| WireError::Shape("id is not 16 bytes"))?;
        let frag = match m.get(&Key::from("fr")) {
            None => None,
            Some(fr) => {
                let a = fr
                    .as_array()
                    .ok_or(WireError::Shape("fr is not an array"))?;
                let [i, n] = a else {
                    return Err(WireError::Shape("fr is not [index, count]"));
                };
                let (i, n) = (
                    i.as_uint().ok_or(WireError::Shape("fr index"))?,
                    n.as_uint().ok_or(WireError::Shape("fr count"))?,
                );
                check_frag(i, n)?;
                Some((i as u16, n as u16))
            }
        };
        let body = m
            .get(&Key::from("b"))
            .and_then(Value::as_bytes)
            .ok_or(WireError::Shape("b missing or not bytes"))?
            .to_vec();
        Ok(Frame { t, id, frag, body })
    }
}

fn check_frag(i: u64, n: u64) -> Result<(), WireError> {
    if !(2..=MAX_FRAGMENTS as u64).contains(&n) {
        return Err(WireError::Fragment("count outside 2..=64"));
    }
    if i >= n {
        return Err(WireError::Fragment("index not below count"));
    }
    Ok(())
}

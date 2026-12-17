//! The I2CP messages the INIM fork uses, as bytes (I2CP specification;
//! i2pd `I2CP.cpp` at the pinned commit). A frame is a 4-byte big-endian
//! body length, a type byte and the body.

use std::collections::BTreeMap;

use crate::Error;
use crate::keys::{DEST_LEN, Destination, LocalKeys};
use crate::mapping;

/// Sent once by the client before the first frame.
pub const PROTOCOL_BYTE: u8 = 0x2A;
/// Largest frame body either side handles (`I2CP_MAX_MESSAGE_LENGTH`).
pub const MAX_BODY: usize = 65_535;
/// Largest `SendMessage` payload the router accepts in one I2NP Data
/// message (`f9-datagrams.md` §3 item 7; E-10).
pub const MAX_SEND_PAYLOAD: usize = 62_686;
/// The session id of a HostLookup without a session.
pub const NO_SESSION: u16 = 0xFFFF;

/// Message types.
pub mod ty {
    pub const CREATE_SESSION: u8 = 1;
    pub const DESTROY_SESSION: u8 = 3;
    pub const SEND_MESSAGE: u8 = 5;
    pub const SESSION_STATUS: u8 = 20;
    pub const MESSAGE_STATUS: u8 = 22;
    pub const MESSAGE_PAYLOAD: u8 = 31;
    pub const GET_DATE: u8 = 32;
    pub const SET_DATE: u8 = 33;
    pub const SEND_MESSAGE_EXPIRES: u8 = 36;
    pub const REQUEST_VARIABLE_LEASESET: u8 = 37;
    pub const HOST_LOOKUP: u8 = 38;
    pub const HOST_REPLY: u8 = 39;
    pub const CREATE_LEASESET2: u8 = 41;
}

/// SessionStatus codes.
pub mod session_status {
    pub const DESTROYED: u8 = 0;
    pub const CREATED: u8 = 1;
    pub const UPDATED: u8 = 2;
    pub const INVALID: u8 = 3;
    pub const REFUSED: u8 = 4;
}

/// MessageStatus codes the router sends.
pub mod message_status {
    pub const ACCEPTED: u8 = 1;
    pub const GUARANTEED_SUCCESS: u8 = 4;
    pub const GUARANTEED_FAILURE: u8 = 5;
    pub const NO_LOCAL_TUNNELS: u8 = 16;
    pub const NO_LEASESET: u8 = 21;
}

/// LeaseSet store types.
pub mod store_type {
    pub const STANDARD_LEASESET2: u8 = 3;
    pub const ENCRYPTED_LEASESET2: u8 = 5;
}

/// A lease offered in RequestVariableLeaseSet (LeaseSet1 form, 44 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lease {
    pub gateway: [u8; 32],
    pub tunnel_id: u32,
    pub end_ms: u64,
}

impl Lease {
    pub const LEN: usize = 44;

    pub fn parse(b: &[u8]) -> Result<Self, Error> {
        if b.len() < Self::LEN {
            return Err(Error::Malformed("lease"));
        }
        let mut gateway = [0u8; 32];
        gateway.copy_from_slice(&b[..32]);
        let tunnel_id = u32::from_be_bytes([b[32], b[33], b[34], b[35]]);
        let mut e = [0u8; 8];
        e.copy_from_slice(&b[36..44]);
        Ok(Lease {
            gateway,
            tunnel_id,
            end_ms: u64::from_be_bytes(e),
        })
    }

    pub fn to_bytes(&self) -> [u8; Self::LEN] {
        let mut b = [0u8; Self::LEN];
        b[..32].copy_from_slice(&self.gateway);
        b[32..36].copy_from_slice(&self.tunnel_id.to_be_bytes());
        b[36..].copy_from_slice(&self.end_ms.to_be_bytes());
        b
    }
}

/// What a HostLookup asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// An identity hash (type 0).
    Hash([u8; 32]),
    /// A name: a b33 address `<56 chars>.b32.i2p` (type 1; the fork
    /// resolves blinded addresses, F-1).
    Name(String),
}

/// Client → router.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToRouter {
    GetDate,
    /// The signed SessionConfig ([`session_config`]).
    CreateSession(Vec<u8>),
    DestroySession {
        session: u16,
    },
    /// `body` = store type, LeaseSet, private keys (as [`crate::ls2`] builds it).
    CreateLeaseSet2 {
        session: u16,
        body: Vec<u8>,
    },
    SendMessage {
        session: u16,
        to: Destination,
        payload: Vec<u8>,
        nonce: u32,
    },
    HostLookup {
        session: u16,
        request_id: u32,
        timeout_ms: u32,
        query: Lookup,
    },
}

/// Router → client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FromRouter {
    SetDate {
        date_ms: u64,
        version: String,
    },
    SessionStatus {
        session: u16,
        status: u8,
    },
    RequestVariableLeaseSet {
        session: u16,
        leases: Vec<Lease>,
    },
    MessageStatus {
        session: u16,
        message_id: u32,
        status: u8,
        size: u32,
        nonce: u32,
    },
    /// `payload` is the gzip frame as the sender built it.
    MessagePayload {
        session: u16,
        message_id: u32,
        payload: Vec<u8>,
    },
    /// `dest` is `None` when `result` is not 0.
    HostReply {
        session: u16,
        request_id: u32,
        result: u8,
        dest: Option<Destination>,
    },
    /// A type this client does not use (kept, not interpreted).
    Other {
        ty: u8,
        body: Vec<u8>,
    },
}

/// The SessionConfig of CreateSession: Destination, options, date, and the
/// Destination's signature over all three.
pub fn session_config(
    keys: &LocalKeys,
    options: &BTreeMap<String, String>,
    date_ms: u64,
) -> Result<Vec<u8>, Error> {
    let mut v = Vec::with_capacity(DEST_LEN + 128);
    v.extend_from_slice(keys.destination().as_bytes());
    v.extend_from_slice(&mapping::encode(options)?);
    v.extend_from_slice(&date_ms.to_be_bytes());
    let sig = keys.sign(&v);
    v.extend_from_slice(&sig);
    Ok(v)
}

fn put_frame(out: &mut Vec<u8>, ty: u8, body: &[u8]) -> Result<(), Error> {
    if body.len() > MAX_BODY {
        return Err(Error::TooLarge("I2CP message"));
    }
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.push(ty);
    out.extend_from_slice(body);
    Ok(())
}

impl ToRouter {
    /// The whole frame.
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        match self {
            ToRouter::GetDate => put_frame(&mut out, ty::GET_DATE, &[])?,
            ToRouter::CreateSession(cfg) => put_frame(&mut out, ty::CREATE_SESSION, cfg)?,
            ToRouter::DestroySession { session } => {
                put_frame(&mut out, ty::DESTROY_SESSION, &session.to_be_bytes())?
            }
            ToRouter::CreateLeaseSet2 { session, body } => {
                let mut b = Vec::with_capacity(2 + body.len());
                b.extend_from_slice(&session.to_be_bytes());
                b.extend_from_slice(body);
                put_frame(&mut out, ty::CREATE_LEASESET2, &b)?;
            }
            ToRouter::SendMessage {
                session,
                to,
                payload,
                nonce,
            } => {
                if payload.len() > MAX_SEND_PAYLOAD {
                    return Err(Error::TooLarge("SendMessage payload over 62 686 bytes"));
                }
                let mut b = Vec::with_capacity(2 + DEST_LEN + 8 + payload.len());
                b.extend_from_slice(&session.to_be_bytes());
                b.extend_from_slice(to.as_bytes());
                b.extend_from_slice(&(payload.len() as u32).to_be_bytes());
                b.extend_from_slice(payload);
                b.extend_from_slice(&nonce.to_be_bytes());
                put_frame(&mut out, ty::SEND_MESSAGE, &b)?;
            }
            ToRouter::HostLookup {
                session,
                request_id,
                timeout_ms,
                query,
            } => {
                let mut b = Vec::with_capacity(48);
                b.extend_from_slice(&session.to_be_bytes());
                b.extend_from_slice(&request_id.to_be_bytes());
                b.extend_from_slice(&timeout_ms.to_be_bytes());
                match query {
                    Lookup::Hash(h) => {
                        b.push(0);
                        b.extend_from_slice(h);
                    }
                    Lookup::Name(n) => {
                        let l =
                            u8::try_from(n.len()).map_err(|_| Error::TooLarge("lookup name"))?;
                        b.push(1);
                        b.push(l);
                        b.extend_from_slice(n.as_bytes());
                    }
                }
                put_frame(&mut out, ty::HOST_LOOKUP, &b)?;
            }
        }
        Ok(out)
    }
}

fn be16(b: &[u8], at: usize) -> Result<u16, Error> {
    b.get(at..at + 2)
        .map(|s| u16::from_be_bytes([s[0], s[1]]))
        .ok_or(Error::Malformed("I2CP field"))
}

fn be32(b: &[u8], at: usize) -> Result<u32, Error> {
    b.get(at..at + 4)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or(Error::Malformed("I2CP field"))
}

impl FromRouter {
    /// Decodes one frame body of type `t`.
    pub fn decode(t: u8, b: &[u8]) -> Result<Self, Error> {
        Ok(match t {
            ty::SET_DATE => {
                let d = b.get(..8).ok_or(Error::Malformed("SetDate"))?;
                let mut a = [0u8; 8];
                a.copy_from_slice(d);
                let version = match b.get(8) {
                    Some(&l) => {
                        let s = b
                            .get(9..9 + l as usize)
                            .ok_or(Error::Malformed("SetDate version"))?;
                        String::from_utf8_lossy(s).into_owned()
                    }
                    None => String::new(),
                };
                FromRouter::SetDate {
                    date_ms: u64::from_be_bytes(a),
                    version,
                }
            }
            ty::SESSION_STATUS => FromRouter::SessionStatus {
                session: be16(b, 0)?,
                status: *b.get(2).ok_or(Error::Malformed("SessionStatus"))?,
            },
            ty::REQUEST_VARIABLE_LEASESET => {
                let session = be16(b, 0)?;
                let n = *b
                    .get(2)
                    .ok_or(Error::Malformed("RequestVariableLeaseSet"))?
                    as usize;
                let raw = b
                    .get(3..3 + n * Lease::LEN)
                    .ok_or(Error::Malformed("RequestVariableLeaseSet leases"))?;
                let leases = raw
                    .chunks(Lease::LEN)
                    .map(Lease::parse)
                    .collect::<Result<_, _>>()?;
                FromRouter::RequestVariableLeaseSet { session, leases }
            }
            ty::MESSAGE_STATUS => FromRouter::MessageStatus {
                session: be16(b, 0)?,
                message_id: be32(b, 2)?,
                status: *b.get(6).ok_or(Error::Malformed("MessageStatus"))?,
                size: be32(b, 7)?,
                nonce: be32(b, 11)?,
            },
            ty::MESSAGE_PAYLOAD => {
                let session = be16(b, 0)?;
                let message_id = be32(b, 2)?;
                let len = be32(b, 6)? as usize;
                let payload = b
                    .get(10..10 + len)
                    .ok_or(Error::Malformed("MessagePayload length"))?
                    .to_vec();
                FromRouter::MessagePayload {
                    session,
                    message_id,
                    payload,
                }
            }
            ty::HOST_REPLY => {
                let session = be16(b, 0)?;
                let request_id = be32(b, 2)?;
                let result = *b.get(6).ok_or(Error::Malformed("HostReply"))?;
                let dest = if result == 0 {
                    Some(Destination::parse(&b[7..])?)
                } else {
                    None
                };
                FromRouter::HostReply {
                    session,
                    request_id,
                    result,
                    dest,
                }
            }
            _ => FromRouter::Other {
                ty: t,
                body: b.to_vec(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys() -> LocalKeys {
        LocalKeys::from_parts(&[7u8; 32], &[8u8; 32], &[9u8; 32])
    }

    #[test]
    fn session_config_is_signed_and_laid_out() {
        let k = keys();
        let opts = mapping::from_pairs([("i2cp.dontPublishLeaseSet", "true")]);
        let c = session_config(&k, &opts, 0x0102_0304_0506_0708).expect("cfg");
        let m = mapping::encode(&opts).expect("m");
        assert_eq!(&c[..DEST_LEN], k.destination().as_bytes());
        assert_eq!(&c[DEST_LEN..DEST_LEN + m.len()], &m[..]);
        let at = DEST_LEN + m.len();
        assert_eq!(&c[at..at + 8], &[1, 2, 3, 4, 5, 6, 7, 8]);
        let mut sig = [0u8; 64];
        sig.copy_from_slice(&c[at + 8..]);
        assert!(k.destination().verify(&c[..at + 8], &sig));
    }

    #[test]
    fn frames() {
        assert_eq!(ToRouter::GetDate.encode().expect("e"), vec![0, 0, 0, 0, 32]);
        assert_eq!(
            ToRouter::DestroySession { session: 0x1234 }
                .encode()
                .expect("e"),
            vec![0, 0, 0, 2, 3, 0x12, 0x34]
        );
        let name = "a".repeat(56) + ".b32.i2p";
        let f = ToRouter::HostLookup {
            session: NO_SESSION,
            request_id: 9,
            timeout_ms: 8000,
            query: Lookup::Name(name.clone()),
        }
        .encode()
        .expect("e");
        assert_eq!(f[4], ty::HOST_LOOKUP);
        assert_eq!(&f[5..15], &[0xff, 0xff, 0, 0, 0, 9, 0, 0, 0x1f, 0x40]);
        assert_eq!(&f[15..17], &[1, 64]);
        assert_eq!(&f[17..], name.as_bytes());
        let f = ToRouter::SendMessage {
            session: 1,
            to: keys().destination().clone(),
            payload: vec![0xAA; 3],
            nonce: 5,
        }
        .encode()
        .expect("e");
        assert_eq!(
            u32::from_be_bytes([f[0], f[1], f[2], f[3]]) as usize,
            2 + 391 + 4 + 3 + 4
        );
        assert_eq!(&f[f.len() - 4..], &[0, 0, 0, 5]);
        assert!(
            ToRouter::SendMessage {
                session: 1,
                to: keys().destination().clone(),
                payload: vec![0; MAX_SEND_PAYLOAD + 1],
                nonce: 5
            }
            .encode()
            .is_err()
        );
    }

    #[test]
    fn decode_router_messages() {
        let l = Lease {
            gateway: [4; 32],
            tunnel_id: 77,
            end_ms: 1_800_000_000_123,
        };
        let mut b = vec![0, 9, 2];
        b.extend_from_slice(&l.to_bytes());
        b.extend_from_slice(&l.to_bytes());
        assert_eq!(
            FromRouter::decode(ty::REQUEST_VARIABLE_LEASESET, &b).expect("d"),
            FromRouter::RequestVariableLeaseSet {
                session: 9,
                leases: vec![l, l]
            }
        );
        assert!(FromRouter::decode(ty::REQUEST_VARIABLE_LEASESET, &b[..b.len() - 1]).is_err());
        let mut b = vec![0, 1, 0, 0, 0, 2, 0];
        b.extend_from_slice(keys().destination().as_bytes());
        match FromRouter::decode(ty::HOST_REPLY, &b).expect("d") {
            FromRouter::HostReply {
                result: 0,
                dest: Some(d),
                request_id: 2,
                ..
            } => assert_eq!(&d, keys().destination()),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            FromRouter::decode(ty::HOST_REPLY, &[0, 1, 0, 0, 0, 2, 1]).expect("d"),
            FromRouter::HostReply {
                session: 1,
                request_id: 2,
                result: 1,
                dest: None
            }
        );
        assert_eq!(
            FromRouter::decode(
                ty::MESSAGE_STATUS,
                &[0, 1, 0, 0, 0, 3, 4, 0, 0, 0, 0, 0, 0, 0, 7]
            )
            .expect("d"),
            FromRouter::MessageStatus {
                session: 1,
                message_id: 3,
                status: 4,
                size: 0,
                nonce: 7
            }
        );
        assert_eq!(
            FromRouter::decode(
                ty::MESSAGE_PAYLOAD,
                &[0, 1, 0, 0, 0, 3, 0, 0, 0, 2, 0xA, 0xB]
            )
            .expect("d"),
            FromRouter::MessagePayload {
                session: 1,
                message_id: 3,
                payload: vec![0xA, 0xB]
            }
        );
        assert!(
            FromRouter::decode(
                ty::MESSAGE_PAYLOAD,
                &[0, 1, 0, 0, 0, 3, 0, 0, 0, 3, 0xA, 0xB]
            )
            .is_err()
        );
        let mut sd = 1_800_000_000_000u64.to_be_bytes().to_vec();
        sd.extend_from_slice(b"\x062.61.0");
        assert_eq!(
            FromRouter::decode(ty::SET_DATE, &sd).expect("d"),
            FromRouter::SetDate {
                date_ms: 1_800_000_000_000,
                version: "2.61.0".into()
            }
        );
    }
}

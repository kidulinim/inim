//! What a plane says, and why something is over.

use std::fmt;
use std::time::Duration;

use bytes::Bytes;
use quinn_proto::{ConnectionError, StreamId, TransportErrorCode, VarInt};

/// Why a side ends a connection or a stream (ADR-026). Nothing but this number
/// leaves the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Code {
    Closed = 0,
    Protocol = 1,
    Internal = 2,
    Limit = 3,
    RuleChanged = 4,
    ProfileLocked = 5,
}

impl From<Code> for VarInt {
    fn from(c: Code) -> VarInt {
        VarInt::from_u32(c as u32)
    }
}

/// A connection of this plane. Numbers are not used again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConnId(pub(crate) u64);

/// A stream, of whichever side.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Stream {
    pub conn: ConnId,
    pub(crate) id: StreamId,
}

impl fmt::Debug for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Stream({}/{})", self.conn.0, u64::from(self.id))
    }
}

/// Why a connection is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The contact has closed it, with this number.
    Closed(u64),
    /// This side has, by [`crate::Plane::close`].
    Here(Code),
    /// The contact's node does not know it: it has started anew, or had ended
    /// it before.
    Unknown,
    /// Nothing came for too long.
    Silent,
    /// It had no open stream for three minutes, as intended.
    Unused,
    /// Whoever had begun it has begun another one.
    Replaced,
    /// It was never made.
    NoAnswer,
    /// One of the two holds another key for the other one.
    KeyRefused,
    /// The contact speaks no version of the stream plane that this one does.
    Version,
    /// The contact has no place for one more connection.
    Full,
    /// One of the two did not keep to the protocol. The number is QUIC's.
    Fault(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A connection is made; `ours`: this side has begun it.
    Connected { conn: ConnId, ours: bool },
    /// The contact has opened a stream. Its first bytes may be there already.
    Opened(Stream),
    /// There is something to read: bytes, the end, or that it was cut off.
    Readable(Stream),
    /// A stream that took no more bytes takes some again.
    Writable(Stream),
    /// The contact has everything that was written, the end included.
    Delivered(Stream),
    /// The contact reads no more of this stream, for the reason in its code.
    Stopped(Stream, u64),
    /// [`crate::Plane::open`] had found no room, and there is some again.
    Room,
    /// The connection is over and all its streams with it. For a connection
    /// that was never made, of the contact's, this comes only if the contact
    /// should be told something: [`End::KeyRefused`], [`End::Version`].
    Ended { conn: ConnId, end: End },
}

/// The stream is not there, or not any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the stream is gone")]
pub struct Gone;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NoStream {
    #[error("no connection to the contact")]
    NoConnection,
    #[error("the contact takes no more streams for now")]
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unreachable {
    #[error("this profile has as many connections as it may have")]
    Full,
    #[error("the library makes no connection")]
    Library,
}

/// What [`crate::Plane::read`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    Bytes(Bytes),
    /// Nothing now; [`Event::Readable`] follows.
    Nothing,
    /// That was all, and it is complete.
    End,
    /// The contact has cut it off. What was read is not the whole.
    Cut(u64),
}

/// Numbers of a connection for the status display and for measuring.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Traffic {
    pub sent: u64,
    pub received: u64,
    pub packets_sent: u64,
    pub packets_lost: u64,
    pub window: u64,
    pub round_trip: Duration,
}

/// What the contact is told at the end of a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Word {
    Nothing,
    /// What the library has to say about a fault it found.
    Fault,
    Code(Code),
}

pub(crate) fn why(e: &ConnectionError) -> (End, Word) {
    match e {
        ConnectionError::VersionMismatch => (End::Version, Word::Nothing),
        ConnectionError::TransportError(e) => (fault(e.code), Word::Fault),
        ConnectionError::ConnectionClosed(c) => (fault(c.error_code), Word::Nothing),
        ConnectionError::ApplicationClosed(c) => (End::Closed(c.error_code.into()), Word::Nothing),
        ConnectionError::Reset => (End::Unknown, Word::Nothing),
        ConnectionError::TimedOut => (End::Silent, Word::Nothing),
        ConnectionError::LocallyClosed => (End::Here(Code::Closed), Word::Nothing),
        ConnectionError::CidsExhausted => (End::Here(Code::Internal), Word::Nothing),
    }
}

/// TLS says why it refuses with an alert (RFC 8446 §6), which QUIC carries as
/// an error code (RFC 9001 §4.8).
fn fault(code: TransportErrorCode) -> End {
    if code == TransportErrorCode::CONNECTION_REFUSED {
        return End::Full;
    }
    match u64::from(code) {
        // bad, unknown or no certificate, access denied
        0x12a | 0x12e | 0x131 | 0x174 => End::KeyRefused,
        // no common key exchange, version, application protocol
        0x128 | 0x146 | 0x147 | 0x178 => End::Version,
        n => End::Fault(n),
    }
}

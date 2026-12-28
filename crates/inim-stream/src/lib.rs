//! The stream plane of INIM (spec §7.11, ADR-026): files and contact services
//! need ordered streams with flow and congestion control, and this is QUIC
//! between two contacts for them.
//!
//! A [`Plane`] belongs to one contact on one lane. It is a state machine:
//! datagrams and the time go in, datagrams and [`Event`]s come out. It opens no
//! socket, starts no thread and reads no clock, so the rules of §7.11 about
//! hours of silence are tested in milliseconds.
//!
//! - [`StreamKey`], [`PublicKey`]: the Ed25519 pair a side makes for one
//!   contact. The public half goes to the contact inside MLS, and nothing else
//!   opens a connection.
//! - [`Plane`]: the connections with this contact, their streams, and when a
//!   connection ends.
//! - [`Budget`], [`Places`]: what the planes of a lane, and of a profile, share.
//! - [`Congestion`]: how fast to send.
//!
//! What a stream begins with is in `inim-wire` (`stream`), what is behind it in
//! `inim-services`.

mod ceiling;
mod congestion;
mod event;
mod key;
mod link;
mod plane;
#[cfg(test)]
mod plane_tests;
mod settings;
mod tls;

pub use ceiling::{Budget, Places};
pub use congestion::Congestion;
pub use event::{Code, ConnId, End, Event, Gone, NoStream, Read, Stream, Traffic, Unreachable};
pub use key::{KeyRefused, PublicKey, StreamKey};
pub use plane::Plane;
pub use settings::Settings;
pub use tls::ALPN;

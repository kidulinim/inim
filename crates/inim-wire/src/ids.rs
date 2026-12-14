//! Transport ids of the binding (ADR-021 item 1). The receiver recomputes
//! them from the bytes; they are never taken from the wire.

use sha2::{Digest, Sha256};

/// A 32-byte transport message id (the engine's `MessageId` bytes).
pub type TransportId = [u8; 32];

const MSG_DOMAIN: &[u8] = b"INIM/i2p/msg/v1";
const WELCOME_DOMAIN: &[u8] = b"INIM/i2p/welcome/v1";

fn hash_parts(domain: &[u8], parts: &[&[u8]]) -> TransportId {
    let mut h = Sha256::new();
    h.update(domain);
    for p in parts {
        h.update((p.len() as u64).to_be_bytes());
        h.update(p);
    }
    h.finalize().into()
}

/// `SHA-256("INIM/i2p/msg/v1" ‖ u64be(len m) ‖ m)` — the same bytes give the
/// same id on every path (fanout retry, catch-up).
pub fn group_message_id(mls: &[u8]) -> TransportId {
    hash_parts(MSG_DOMAIN, &[mls])
}

/// `SHA-256("INIM/i2p/welcome/v1" ‖ u64be(len r) ‖ r ‖ u64be(len m) ‖ m)`,
/// `r` = the invitee's 32-byte account id.
pub fn welcome_id(recipient: &[u8], mls: &[u8]) -> TransportId {
    hash_parts(WELCOME_DOMAIN, &[recipient, mls])
}

/// The frame id of an `EVENT`: the first 16 bytes of its transport id.
pub fn frame_id_of(id: &TransportId) -> [u8; 16] {
    let mut out = [0u8; 16];
    out.copy_from_slice(&id[..16]);
    out
}

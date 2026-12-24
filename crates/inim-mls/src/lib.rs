//! INIM's Marmot layer (spec v0.12 §6): the pinned MDK engine
//! (`cgka-engine` + `storage-sqlite`) over INIM's own transport binding.
//!
//! The binding (ADR-021, `docs/plans/p3-binding.md`): a group message is
//! wrapped under its epoch's group-event exporter key ([`I2pPeeler`]) inside
//! an INIM `EVENT` frame (`inim-wire`); transport ids are content-derived and
//! recomputed by the receiver; Welcomes travel raw over the authorized I2P
//! session (no inbox seal). Frames, fragmentation, ACK
//! levels and retry are `inim-wire` and `inim-node`.
//!
//! What this crate never links: `transport-nostr*`, `nostr-directory`,
//! `marmot-session`, `marmot-app`, `marmot-observability` (spec v0.12 §4;
//! checked by test E0-1).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use cgka_engine::account_identity_proof::{
    AccountIdentityProofRequest, AccountIdentityProofSigner,
};
use cgka_engine::{ConvergenceClock, Engine, EngineBuilder};
use cgka_traits::app_components::{
    AppComponentId, GROUP_ADMIN_POLICY_COMPONENT_ID, GROUP_LIFECYCLE_COMPONENT_ID,
    GROUP_PROFILE_COMPONENT_ID,
};
use cgka_traits::engine::{OutboundWelcome, SealedWelcome};
use cgka_traits::error::{EngineError, PeelerError};
use cgka_traits::group_context::GroupContextSnapshot;
use cgka_traits::ingest::{PeeledContent, PeeledMessage};
use cgka_traits::peeler::{PreparedGroupMessage, TransportPeeler};
use cgka_traits::transport::{
    EncryptedPayload, Timestamp, TransportEnvelope, TransportMessage, TransportSource,
};
use cgka_traits::types::{MemberId, MessageId};
use inim_core::Key32;
use k256::schnorr::SigningKey;
use k256::schnorr::signature::hazmat::PrehashSigner;
use storage_sqlite::{SqlCipherKey, SqliteAccountStorage};

pub mod host;

pub use cgka_engine;
pub use cgka_traits;
pub use storage_sqlite;

/// Transport source label of the INIM I2P binding.
pub const SOURCE: &str = "inim-i2p";

/// The app components INIM implements and advertises (p3-binding §5):
/// group profile, admin policy, lifecycle; the account identity proof
/// `0x8009` is added by the engine as a leaf-only component. Never the Nostr
/// routing component `0x8004` (AC-T-23): set explicitly so that a change of
/// the engine's default cannot add it.
pub const INIM_APP_COMPONENTS: [AppComponentId; 3] = [
    GROUP_PROFILE_COMPONENT_ID,
    GROUP_ADMIN_POLICY_COMPONENT_ID,
    GROUP_LIFECYCLE_COMPONENT_ID,
];

/// Snapshot key of `MLS-Exporter("marmot", "group-event", 32)`, the epoch
/// key the engine hands every peeler (the key Marmot's own transports wrap
/// group messages with).
pub const GROUP_EVENT_KEY_LABEL: &str = "marmot/group-event";
/// AEAD associated data of INIM's group wrap (domain separation).
const GROUP_WRAP_AAD: &[u8] = b"inim/i2p/group-wrap/v1";
const NONCE_LEN: usize = 12;

/// Group-message side of the INIM I2P binding (ADR-021): the MLS message is
/// wrapped as `nonce(12) ‖ ChaCha20-Poly1305(key, nonce, mls, aad)` with the
/// epoch's group-event exporter key, as Marmot's transports do. The engine
/// relies on that layer: a message sealed under an epoch or branch it has
/// not adopted fails to peel (`DecryptFailed`), and the engine keeps it
/// (`TransportDeferred`) and tries it against its candidate branches,
/// instead of failing inside MLS for good (p3-results finding 1). The nonce
/// is derived from the key and the MLS bytes, so a wrap is reproducible.
/// The id is content-derived over the wrapped bytes, so a retry of the same
/// bytes has the same id (spec §6.7); the delivery address is the engine's
/// transport group id (the MLS group id when no Nostr routing component
/// exists, which INIM never creates).
#[derive(Debug, Default)]
pub struct I2pPeeler;

fn group_key(ctx: &GroupContextSnapshot) -> Result<&[u8], PeelerError> {
    ctx.exporter_secret(GROUP_EVENT_KEY_LABEL)
        .ok_or_else(|| PeelerError::MissingContext {
            label: GROUP_EVENT_KEY_LABEL.into(),
        })
}

/// `nonce ‖ AEAD(key, nonce, mls, GROUP_WRAP_AAD)`.
pub fn wrap_group_bytes(key: &[u8], mls: &[u8]) -> Result<Vec<u8>, PeelerError> {
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"inim/i2p/group-wrap/nonce/v1");
    h.update(key);
    h.update(mls);
    let digest = h.finalize();
    let nonce = &digest[..NONCE_LEN];
    let cipher = chacha20poly1305::ChaCha20Poly1305::new_from_slice(key)
        .map_err(|e| PeelerError::WrapFailed(e.to_string()))?;
    let ct = cipher
        .encrypt(
            chacha20poly1305::Nonce::from_slice(nonce),
            Payload {
                msg: mls,
                aad: GROUP_WRAP_AAD,
            },
        )
        .map_err(|_| PeelerError::WrapFailed("group wrap".into()))?;
    let mut out = Vec::with_capacity(NONCE_LEN + ct.len());
    out.extend_from_slice(nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Opens [`wrap_group_bytes`]; `DecryptFailed` under any other key.
pub fn unwrap_group_bytes(key: &[u8], wrapped: &[u8]) -> Result<Vec<u8>, PeelerError> {
    use chacha20poly1305::aead::{Aead, KeyInit, Payload};
    let Some((nonce, ct)) = wrapped.split_at_checked(NONCE_LEN) else {
        return Err(PeelerError::Malformed("group wrap too short".into()));
    };
    let cipher = chacha20poly1305::ChaCha20Poly1305::new_from_slice(key)
        .map_err(|_| PeelerError::DecryptFailed)?;
    cipher
        .decrypt(
            chacha20poly1305::Nonce::from_slice(nonce),
            Payload {
                msg: ct,
                aad: GROUP_WRAP_AAD,
            },
        )
        .map_err(|_| PeelerError::DecryptFailed)
}

impl TransportPeeler for I2pPeeler {
    fn peel_group_message(
        &self,
        msg: &PreparedGroupMessage<'_>,
        ctx: &GroupContextSnapshot,
    ) -> Result<PeeledMessage, PeelerError> {
        let bytes = unwrap_group_bytes(group_key(ctx)?, &msg.content)?;
        Ok(PeeledMessage {
            id: msg.message.id.clone(),
            group_id: None,
            sender: None,
            content: PeeledContent::MlsMessage { bytes },
            origin: msg.message.clone(),
        })
    }

    fn wrap_group_message(
        &self,
        payload: &EncryptedPayload,
        ctx: &GroupContextSnapshot,
    ) -> Result<TransportMessage, PeelerError> {
        let wrapped = wrap_group_bytes(group_key(ctx)?, &payload.ciphertext)?;
        Ok(TransportMessage {
            id: MessageId::new(inim_wire::group_message_id(&wrapped).to_vec()),
            payload: wrapped,
            timestamp: Timestamp(0),
            causal_deps: vec![],
            source: TransportSource(SOURCE.into()),
            envelope: TransportEnvelope::GroupMessage {
                transport_group_id: ctx.transport_group_id().unwrap_or_default().to_vec(),
            },
        })
    }
}

/// What [`I2pPeeler`] opened a group message to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Opened {
    /// SHA-256 of the MLS bytes: the id the engine keeps the message by
    /// (`GroupEvent::MessageReceived::message_id`).
    pub content: [u8; 32],
    /// An application message: Marmot sends those as MLS `PrivateMessage`,
    /// commits and proposals in plaintext
    /// (`PURE_PLAINTEXT_WIRE_FORMAT_POLICY`).
    pub app: bool,
}

/// The group messages opened lately, by transport id: the engine names an
/// application message by its content, the frame it came in by its
/// transport id, and the host has to tell the sender of the frame what
/// became of the message (Phase 5 patch 1).
#[derive(Debug, Clone, Default)]
pub struct OpenedLog(Arc<Mutex<OpenedMaps>>);

#[derive(Debug, Default)]
struct OpenedMaps {
    /// transport id → what it opened to
    by_wire: BTreeMap<Vec<u8>, Opened>,
    /// MLS message id → the transport id it came under last
    by_content: BTreeMap<[u8; 32], Vec<u8>>,
}

/// Entries an [`OpenedLog`] keeps; beyond them the host falls back to what
/// the engine stored.
const OPENED_MAX: usize = 16_384;

impl OpenedLog {
    fn note(&self, id: &MessageId, mls: &[u8]) {
        use sha2::{Digest, Sha256};
        let Ok(mut m) = self.0.lock() else { return };
        if m.by_wire.len() >= OPENED_MAX {
            m.by_wire.clear();
            m.by_content.clear();
        }
        let content: [u8; 32] = Sha256::digest(mls).into();
        // MLSMessage: version (2 bytes), wire format (2 bytes; 2: private)
        let app = mls.get(2..4) == Some(&[0, 2]);
        let id = id.as_slice().to_vec();
        m.by_content.insert(content, id.clone());
        m.by_wire.insert(id, Opened { content, app });
    }

    pub fn get(&self, wire_id: &[u8]) -> Option<Opened> {
        self.0.lock().ok()?.by_wire.get(wire_id).copied()
    }

    /// The transport id the message `content` came under last.
    pub fn id_of(&self, content: &[u8]) -> Option<Vec<u8>> {
        let content = <[u8; 32]>::try_from(content).ok()?;
        self.0.lock().ok()?.by_content.get(&content).cloned()
    }

    pub fn forget(&self, wire_id: &[u8]) {
        if let Ok(mut m) = self.0.lock()
            && let Some(o) = m.by_wire.remove(wire_id)
        {
            m.by_content.remove(&o.content);
        }
    }
}

/// [`I2pPeeler`] that notes what it opens.
#[derive(Debug)]
struct NotingPeeler(OpenedLog);

impl TransportPeeler for NotingPeeler {
    fn peel_group_message(
        &self,
        msg: &PreparedGroupMessage<'_>,
        ctx: &GroupContextSnapshot,
    ) -> Result<PeeledMessage, PeelerError> {
        let peeled = I2pPeeler.peel_group_message(msg, ctx)?;
        if let PeeledContent::MlsMessage { bytes } = &peeled.content {
            self.0.note(&msg.message.id, bytes);
        }
        Ok(peeled)
    }

    fn wrap_group_message(
        &self,
        payload: &EncryptedPayload,
        ctx: &GroupContextSnapshot,
    ) -> Result<TransportMessage, PeelerError> {
        I2pPeeler.wrap_group_message(payload, ctx)
    }
}

/// Welcome side: the Welcome ciphertext travels raw inside the end-to-end
/// encrypted, destination-authenticated I2P session to the invitee (spec
/// §6.5 step 5; p3-binding §9). The engine never seals; the host binds these
/// rows before publishing. The id covers the recipient and the bytes, both
/// of which the receiver knows, so it recomputes the id (p3-binding §2).
pub fn seal_welcome(welcome: &OutboundWelcome) -> SealedWelcome {
    SealedWelcome {
        local_id: welcome.local_id.clone(),
        rewrap_material: None,
        message: TransportMessage {
            id: MessageId::new(
                inim_wire::welcome_id(welcome.recipient.as_slice(), &welcome.payload.ciphertext)
                    .to_vec(),
            ),
            payload: welcome.payload.ciphertext.clone(),
            timestamp: Timestamp(0),
            causal_deps: vec![],
            source: TransportSource(SOURCE.into()),
            envelope: TransportEnvelope::Welcome {
                recipient: welcome.recipient.clone(),
            },
        },
    }
}

/// Opens a raw Welcome delivery for `join_welcome` / `ingest_unsealed`.
pub fn unseal_welcome(msg: &TransportMessage) -> PeeledMessage {
    PeeledMessage {
        id: msg.id.clone(),
        group_id: None,
        sender: None,
        content: PeeledContent::Welcome {
            created_at: None,
            bytes: msg.payload.clone(),
            key_package_event_id: None,
            ratchet_tree_reference: None,
            key_package_ref: None,
        },
        origin: msg.clone(),
    }
}

/// Account identity proof signer from the profile's Nostr secret key
/// (BIP-340 over the proof event id; Marmot `account-identity-proof`).
pub struct NostrProofSigner {
    key: SigningKey,
}

impl std::fmt::Debug for NostrProofSigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NostrProofSigner([REDACTED])")
    }
}

impl NostrProofSigner {
    pub fn new(secret: &Key32) -> Result<Self, String> {
        SigningKey::from_slice(secret.expose())
            .map(|key| NostrProofSigner { key })
            .map_err(|_| "secret key out of range".to_owned())
    }

    /// The Marmot account identity: the 32-byte x-only public key.
    pub fn member_id(&self) -> MemberId {
        MemberId::new(self.key.verifying_key().to_bytes().to_vec())
    }
}

impl AccountIdentityProofSigner for NostrProofSigner {
    fn sign_account_identity_proof(
        &self,
        request: &AccountIdentityProofRequest,
    ) -> Result<[u8; 64], String> {
        if self.key.verifying_key().to_bytes().as_slice() != request.account_identity.as_slice() {
            return Err("proof request for another account".into());
        }
        let sig = self
            .key
            .sign_prehash(&request.proof_event_id()?)
            .map_err(|e| e.to_string())?;
        Ok(sig.to_bytes())
    }
}

/// Opens the engine database: SQLCipher, key derived from the profile root
/// key with the `INIM/db/engine/v1` label (spec v0.12 §9.3).
pub fn open_engine_storage(path: &Path, root: &Key32) -> Result<SqliteAccountStorage, String> {
    let k = inim_core::keystore::derive_db_key(root, inim_core::keystore::DB_LABEL_ENGINE);
    SqliteAccountStorage::open_encrypted(path, &SqlCipherKey::raw(*k.expose()))
        .map_err(|e| e.to_string())
}

/// Builds an engine for one profile: production protocol profile, INIM's
/// components ([`INIM_APP_COMPONENTS`]; no Nostr routing), the INIM peeler.
pub fn build_engine(
    storage: SqliteAccountStorage,
    nostr_secret: &Key32,
    clock: Option<Arc<dyn ConvergenceClock>>,
) -> Result<Engine<SqliteAccountStorage>, EngineError> {
    build_engine_with(storage, nostr_secret, clock, None)
}

/// [`build_engine`] with the engine's monotonic clock replaced: the clock
/// MDK's work budgets read (a background convergence slice yields after
/// 500 ms of it, a foreground deferred peel after 250 ms). `None` keeps the
/// system clock (production). The simulator gives a slow clock to make every
/// budget run out (p3-results finding 14, row V13).
pub fn build_engine_with(
    storage: SqliteAccountStorage,
    nostr_secret: &Key32,
    clock: Option<Arc<dyn ConvergenceClock>>,
    monotonic: Option<Arc<dyn cgka_traits::maintenance::MonotonicClock>>,
) -> Result<Engine<SqliteAccountStorage>, EngineError> {
    build_engine_noting(
        storage,
        nostr_secret,
        clock,
        monotonic,
        OpenedLog::default(),
    )
}

/// [`build_engine_with`] whose peeler notes in `opened` what it opens.
pub fn build_engine_noting(
    storage: SqliteAccountStorage,
    nostr_secret: &Key32,
    clock: Option<Arc<dyn ConvergenceClock>>,
    monotonic: Option<Arc<dyn cgka_traits::maintenance::MonotonicClock>>,
    opened: OpenedLog,
) -> Result<Engine<SqliteAccountStorage>, EngineError> {
    let signer = NostrProofSigner::new(nostr_secret).map_err(EngineError::Other)?;
    let id = signer.member_id();
    let mut b = EngineBuilder::new(storage)
        .identity(id.as_slice().to_vec())
        .account_identity_proof_signer(Arc::new(signer))
        .supported_app_components(INIM_APP_COMPONENTS)
        .peeler(Box::new(NotingPeeler(opened)));
    if let Some(c) = clock {
        b = b.convergence_clock(c);
    }
    if let Some(m) = monotonic {
        b = b.monotonic_clock(m);
    }
    b.build()
}

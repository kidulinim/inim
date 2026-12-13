//! INIM's Marmot layer (spec v0.12 §6): the pinned MDK engine
//! (`cgka-engine` + `storage-sqlite`) over INIM's own transport binding.
//!
//! Status: **E-0 evaluation code** (Phase 0, `docs/plans/e0-test-matrix.md`).
//! The binding here is the minimal one E-0 needs: MLS bytes pass through
//! unchanged inside INIM frames, Welcomes travel raw over the authorized
//! I2P session. The final binding (envelope, ids, sealing, size limits) is
//! ADR-021; Phase 3 replaces the stand-ins below.
//!
//! What this crate never links: `transport-nostr*`, `nostr-directory`,
//! `marmot-session`, `marmot-app`, `marmot-observability` (spec v0.12 §4;
//! checked by test E0-1).

use std::path::Path;
use std::sync::Arc;

use cgka_engine::account_identity_proof::{
    AccountIdentityProofRequest, AccountIdentityProofSigner,
};
use cgka_engine::{ConvergenceClock, Engine, EngineBuilder};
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
use sha2::{Digest, Sha256};
use storage_sqlite::{SqlCipherKey, SqliteAccountStorage};

pub mod host;

pub use cgka_engine;
pub use cgka_traits;
pub use storage_sqlite;

/// Transport source label of the INIM I2P binding.
pub const SOURCE: &str = "inim-i2p";
/// Domain of group-message ids: SHA-256(domain ‖ MLS bytes).
const MSG_ID_DOMAIN: &[u8] = b"INIM/i2p/msg/v1";
/// Domain of Welcome-delivery ids.
const WELCOME_ID_DOMAIN: &[u8] = b"INIM/i2p/welcome/v1";

fn id_of(domain: &[u8], parts: &[&[u8]]) -> MessageId {
    let mut h = Sha256::new();
    h.update(domain);
    for p in parts {
        h.update((p.len() as u64).to_be_bytes());
        h.update(p);
    }
    MessageId::new(h.finalize().to_vec())
}

/// Group-message side of the INIM I2P binding (E-0 version): the MLS message
/// bytes are the payload; the id is content-derived, so a retry of the same
/// ciphertext has the same id (spec §6.7 "retries resend identical bytes");
/// the delivery address is the engine's transport group id (the MLS group id
/// when no Nostr routing component exists, which INIM never creates).
#[derive(Debug, Default)]
pub struct I2pPeeler;

impl TransportPeeler for I2pPeeler {
    fn peel_group_message(
        &self,
        msg: &PreparedGroupMessage<'_>,
        _ctx: &GroupContextSnapshot,
    ) -> Result<PeeledMessage, PeelerError> {
        Ok(PeeledMessage {
            id: msg.message.id.clone(),
            group_id: None,
            sender: None,
            content: PeeledContent::MlsMessage {
                bytes: msg.message.payload.clone(),
            },
            origin: msg.message.clone(),
        })
    }

    fn wrap_group_message(
        &self,
        payload: &EncryptedPayload,
        ctx: &GroupContextSnapshot,
    ) -> Result<TransportMessage, PeelerError> {
        Ok(TransportMessage {
            id: id_of(MSG_ID_DOMAIN, &[&payload.ciphertext]),
            payload: payload.ciphertext.clone(),
            timestamp: Timestamp(0),
            causal_deps: vec![],
            source: TransportSource(SOURCE.into()),
            envelope: TransportEnvelope::GroupMessage {
                transport_group_id: ctx.transport_group_id().unwrap_or_default().to_vec(),
            },
        })
    }
}

/// Welcome side (E-0 version): the Welcome ciphertext travels raw inside the
/// end-to-end encrypted, destination-authenticated I2P session to the
/// invitee (spec §6.5 step 5). The engine never seals; the core does it and
/// binds the sealed rows before publishing.
pub fn seal_welcome(welcome: &OutboundWelcome) -> SealedWelcome {
    SealedWelcome {
        local_id: welcome.local_id.clone(),
        rewrap_material: None,
        message: TransportMessage {
            id: id_of(
                WELCOME_ID_DOMAIN,
                &[
                    welcome.local_id.as_slice(),
                    welcome.recipient.as_slice(),
                    &welcome.payload.ciphertext,
                ],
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

/// Builds an engine for one profile: production protocol profile, default
/// group components (profile, admin policy, lifecycle; no Nostr routing),
/// the INIM peeler.
pub fn build_engine(
    storage: SqliteAccountStorage,
    nostr_secret: &Key32,
    clock: Option<Arc<dyn ConvergenceClock>>,
) -> Result<Engine<SqliteAccountStorage>, EngineError> {
    let signer = NostrProofSigner::new(nostr_secret).map_err(EngineError::Other)?;
    let id = signer.member_id();
    let mut b = EngineBuilder::new(storage)
        .identity(id.as_slice().to_vec())
        .account_identity_proof_signer(Arc::new(signer))
        .peeler(Box::new(I2pPeeler));
    if let Some(c) = clock {
        b = b.convergence_clock(c);
    }
    b.build()
}

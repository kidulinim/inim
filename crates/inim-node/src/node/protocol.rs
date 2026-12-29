//! A contact whose version of the protocol is not ours (Phase 5 patch P5.5;
//! AC-T-28, spec §6.3).
//!
//! A frame says its version first, and one of another version is not looked at.
//! What stays the same for ever is `HELLO` ([`inim_wire::HelloBody`]): of
//! version 1, with the versions its sender speaks. So whoever sends something
//! of another version gets mine, once in [`HELLO_AGAIN_MS`] at most, and knows
//! what I speak.
//!
//! **Told, never worked around.** That we do not understand each other is told
//! once ([`NodeEvent::ContactProtocol`]) and shown at the contact until
//! something of it is understood again. Nothing is tried in another version:
//! somebody between us who can drop or change what we send must not be able to
//! make us speak an older one. What we send goes on as it is, for the contact
//! may be back with the version we know.
//!
//! Known of a contact alone, a router-proven sender at its lane. Whoever asks
//! at a link in a later version hears nothing, as everybody whose request
//! cannot be read. Of frames it is known in memory: after a start the next one
//! says it again. Of what is said inside our conversation it is kept, for a
//! card may come once in years: until something of it is read, or this node is
//! another build, which may know more (Phase 5 patch P5.6).

use std::collections::BTreeMap;

use inim_wire::contact::ContactError;
use inim_wire::{FRAME_SIZE, FrameType, HelloBody, NEEDED};

use super::{IN_ACK, IN_REQUESTED, Node, NodeEvent};
use crate::{Dest, HELLO_VERSION, Npub, Result};
use inim_transport_api::LocalId;

/// The features this node knows by name, of those that whoever names them needs
/// the other one to know.
const FEATURES: &[&str] = &[];

/// Why a request of mine ended whose answer is of another version.
pub(super) const REASON: &str = "protocol_mismatch";

/// How often a contact that speaks another version is told what I speak.
pub const HELLO_AGAIN_MS: u64 = 3_600_000;

/// What a contact speaks that I do not.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProtocolMismatch {
    /// The versions it speaks, as far as it said.
    pub theirs: Vec<u64>,
    /// Features it needs me to know, by their names.
    pub needs: Vec<String>,
}

/// Of what a mismatch is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Of {
    /// Its frames.
    Frames,
    /// What it says inside our conversation: a card, a key, an offer.
    Payload,
}

/// What the node keeps in memory for this module.
#[derive(Default)]
pub(super) struct Protocols {
    not: BTreeMap<Npub, BTreeMap<Of, ProtocolMismatch>>,
    /// When it was told last what I speak.
    said: BTreeMap<Npub, u64>,
}

/// The `HELLO` of this node; `streams`: it has the stream plane.
pub(super) fn my_hello(streams: bool) -> HelloBody {
    let streams = streams.then_some(super::streams::FEATURE);
    HelloBody {
        versions: vec![HELLO_VERSION],
        features: FEATURES
            .iter()
            .copied()
            .chain(streams)
            .map(str::to_owned)
            .collect(),
        max_frame: FRAME_SIZE as u64,
    }
}

/// What this `HELLO` says that I cannot do.
fn lacks(h: &HelloBody) -> Option<ProtocolMismatch> {
    let needs: Vec<String> = (h.features.iter())
        .filter(|f| f.ends_with(NEEDED) && !FEATURES.contains(&f.as_str()))
        .cloned()
        .collect();
    (!h.versions.contains(&HELLO_VERSION) || !needs.is_empty()).then(|| ProtocolMismatch {
        theirs: h.versions.clone(),
        needs,
    })
}

impl Node {
    /// What `npub`, a contact, speaks that I do not; `None`: we understand
    /// each other, as far as is known.
    pub fn protocol_of(&self, npub: &Npub) -> Option<&ProtocolMismatch> {
        self.protocols.not.get(npub)?.values().next()
    }

    /// Something of `peer` is of another version, or needs what I do not have.
    pub(super) fn not_understood(&mut self, peer: Npub, of: Of, what: ProtocolMismatch) {
        self.bump("protocol_not_understood");
        let known = self.protocols.not.entry(peer).or_default();
        let new = known.is_empty();
        known.insert(of, what.clone());
        if new {
            self.tell(NodeEvent::ContactProtocol {
                npub: peer,
                mismatch: Some(what),
            });
        }
    }

    /// Something of `peer` was understood.
    pub(super) fn understood(&mut self, peer: &Npub, of: Of) {
        let Some(known) = self.protocols.not.get_mut(peer) else {
            return;
        };
        let any = known.remove(&of).is_some();
        if known.is_empty() {
            self.protocols.not.remove(peer);
            if any {
                self.tell(NodeEvent::ContactProtocol {
                    npub: *peer,
                    mismatch: None,
                });
            }
        }
    }

    /// The contact is made anew, or is one no more: nothing is known of it.
    pub(super) fn forget_protocol(&mut self, peer: &Npub) -> Result<()> {
        self.protocols.not.remove(peer);
        self.protocols.said.remove(peer);
        self.db.no_unread_version(peer)
    }

    /// After a start: whose payloads could not be read. It was told then.
    pub(super) fn protocols_resume(&mut self) -> Result<()> {
        let contacts: Vec<Npub> = self.dest_of.keys().copied().collect();
        for (n, theirs) in self.db.unread_versions(&contacts)? {
            let what = ProtocolMismatch {
                theirs: vec![theirs],
                needs: Vec::new(),
            };
            let known = self.protocols.not.entry(n).or_default();
            known.insert(Of::Payload, what);
        }
        Ok(())
    }

    /// A frame of `peer` is of version `theirs`: it is not looked at, and the
    /// peer is told what I speak.
    pub(super) fn frame_of_another_version(&mut self, peer: Npub, theirs: u64, now: u64) {
        let what = ProtocolMismatch {
            theirs: vec![theirs],
            needs: Vec::new(),
        };
        self.not_understood(peer, Of::Frames, what);
        let last = self.protocols.said.get(&peer).copied();
        if last.is_some_and(|t| now < t + HELLO_AGAIN_MS) {
            return;
        }
        self.protocols.said.insert(peer, now);
        match my_hello(self.streams.on).encode() {
            Ok(body) => {
                self.bump("hello_of_version");
                self.send_control(&peer, FrameType::Hello, body);
            }
            Err(e) => self.bump_wire(&e),
        }
    }

    /// What the `HELLO` of `peer` says of its versions and features.
    pub(super) fn hello_says(&mut self, peer: Npub, h: &HelloBody) -> Result<()> {
        match lacks(h) {
            Some(what) => self.not_understood(peer, Of::Frames, what),
            None => self.understood(&peer, Of::Frames),
        }
        self.stream_hello(
            &peer,
            h.features.iter().any(|f| f == super::streams::FEATURE),
        )
    }

    /// A payload of `peer` in our conversation could not be read: `error` of
    /// its version, or of itself.
    pub(super) fn payload_of(
        &mut self,
        peer: Npub,
        error: Option<&ContactError>,
        now: u64,
    ) -> Result<()> {
        if !self.dest_of.contains_key(&peer) {
            // an offer of somebody I do not know yet
            return Ok(());
        }
        let known = (self.protocols.not.get(&peer)).and_then(|k| k.get(&Of::Payload));
        let known = known.map(|w| w.theirs.clone());
        match error {
            Some(ContactError::ProtocolMismatch(v)) => {
                if known.as_deref() != Some(&[*v]) {
                    self.db.put_unread_version(&peer, *v, now / 1000)?;
                }
                let what = ProtocolMismatch {
                    theirs: vec![*v],
                    needs: Vec::new(),
                };
                self.not_understood(peer, Of::Payload, what);
            }
            Some(_) => {}
            None if known.is_some() => {
                self.db.no_unread_version(&peer)?;
                self.understood(&peer, Of::Payload);
            }
            None => {}
        }
        Ok(())
    }

    /// Whoever my request went to answers in another version: it is over, for
    /// the answer to it will never be read.
    pub(super) fn answer_of_another_version(
        &mut self,
        lane: LocalId,
        from: Dest,
        now: u64,
    ) -> Result<()> {
        for r in self.db.invite_ins()? {
            if r.local_id == lane
                && [IN_REQUESTED, IN_ACK].contains(&r.state.as_str())
                && super::enroll::enroll_dest_of(&r) == Some(from)
            {
                self.end_request(&r, Some(REASON), now)?;
                self.bump("enroll_answer_not_understood");
            }
        }
        self.refresh_enroll_wake()
    }
}

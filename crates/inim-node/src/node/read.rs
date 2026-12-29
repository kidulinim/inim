//! What the user has read, and whom that is told (Phase 5 patch P5.5; spec
//! §8.2 `READ`, ADR-021 item 15).
//!
//! How far a group is read is kept for the user, whoever is told: everything
//! that came up to a message, by the place it came in. What comes later is
//! unread, also if it was written before.
//!
//! **A receipt goes to the author alone**, in the conversation of the two, for
//! messages of a group too. Said in the group it would go to everybody, as one
//! more message of an epoch, and all would see who has read what. Whoever has
//! no conversation with the author says nothing.
//!
//! **Nobody is told unless the user says so**, for all or for one contact, and
//! what contacts say is taken only while they are told in turn. What was read
//! while it was off is not told later.
//!
//! **One at a time.** While a receipt is on its way to somebody, what is read
//! collects, and goes with the next one. No timer: the first leaves at once,
//! and after it as many as there are answers.

use std::collections::BTreeSet;

use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_mls::cgka_traits::types::MessageId;
use inim_wire::frame_id_of;
use inim_wire::read::{D_TAG_READ, MAX_READ, READ_ID, Read};
use inim_wire::stream::D_TAG_STREAM_KEY;

use super::{CrashPoint, Node, member};
use crate::db::{Direction, Fate, MessageRow, MessageState};
use crate::profile::INIM_APP_KIND;
use crate::{NodeError, Npub, Result};

/// How long receipts are kept, in seconds: longer than anything of them is
/// repeated (four times the 14 days a message has).
const KEPT_S: u64 = 4 * crate::SYNC_WINDOW_MS / 1000;

/// What the node keeps in memory for this module.
#[derive(Default)]
pub(super) struct Reading {
    /// Contacts to look at: there may be something to tell them.
    pub(super) due: BTreeSet<Npub>,
}

impl Node {
    // ------------------------------------------------------- the reader

    /// The user has read `group` up to `app_event_id`, any message of it: this
    /// one and all that came before it. How many of others were read now.
    pub fn mark_read(&mut self, group: &[u8], app_event_id: &str, now: u64) -> Result<u64> {
        self.begin(now)?;
        let seq = self
            .db
            .place_of(group, app_event_id)?
            .ok_or(NodeError::Refused("no_such_message"))?;
        let n = self
            .db
            .mark_read(group, seq, &|author| self.can_be_told(author))?;
        if n > 0 {
            self.hit(CrashPoint::ReadBeforeReceipt)?;
            self.reading.due.extend(self.db.untold_authors()?);
            self.pump(now)?;
        }
        Ok(n)
    }

    /// The messages of others in `group` that the user has not read, the
    /// oldest first (their app event ids).
    pub fn unread(&self, group: &[u8]) -> Result<Vec<String>> {
        self.db.unread(group)
    }

    /// Whether contacts are told what was read, and those for whom it is
    /// otherwise.
    pub fn read_receipts(&self) -> Result<(bool, Vec<(Npub, bool)>)> {
        self.db.read_policy()
    }

    /// Whether `npub` is told.
    pub fn tells_what_is_read(&self, npub: &Npub) -> Result<bool> {
        self.db.told_what_is_read(npub)
    }

    /// Contacts are told what was read, or not (the default). It holds for
    /// what is read from now on.
    pub fn set_read_receipts(&mut self, told: bool, now: u64) -> Result<()> {
        self.begin(now)?;
        self.db.set_read_policy(None, Some(told), now / 1000)
    }

    /// The same for one contact; `None`: as for all.
    pub fn set_read_receipts_for(
        &mut self,
        npub: &Npub,
        told: Option<bool>,
        now: u64,
    ) -> Result<()> {
        self.begin(now)?;
        self.db.set_read_policy(Some(npub), told, now / 1000)
    }

    /// Whether `author` is to be told, and can be.
    fn can_be_told(&self, author: &Npub) -> Result<bool> {
        Ok(self.db.told_what_is_read(author)? && self.receipt_goes_in(author)?.is_some())
    }

    /// The conversation a receipt for `author` goes in.
    fn receipt_goes_in(&self, author: &Npub) -> Result<Option<Vec<u8>>> {
        if !self.dest_of.contains_key(author) || self.refused.contains(author) {
            return Ok(None);
        }
        Ok(self
            .conversation_with(author)?
            .filter(|g| !self.is_former(g) && !self.is_damaged(g)))
    }

    /// At open: whatever is to be told still.
    pub(super) fn read_resume(&mut self) -> Result<()> {
        self.reading.due.extend(self.db.untold_authors()?);
        self.reading.due.extend(self.db.receipts()?);
        Ok(())
    }

    /// Writes the receipts whose turn it is.
    pub(super) fn read_pump(&mut self, now: u64) -> Result<()> {
        for author in std::mem::take(&mut self.reading.due) {
            if self.db.receipt_on_way(&author)? {
                continue;
            }
            let Some(of) = self.db.next_untold(&author, MAX_READ)? else {
                continue;
            };
            let conversation = match self.receipt_goes_in(&author)? {
                Some(g) if self.db.told_what_is_read(&author)? => g,
                _ => {
                    self.db.forget_untold(&author)?;
                    continue;
                }
            };
            let ids = of
                .ids
                .iter()
                .filter_map(|a| hex::decode(a.get(..2 * READ_ID)?).ok()?.try_into().ok())
                .collect();
            let body = Read {
                group: (of.group_id != conversation).then(|| of.group_id.clone()),
                ids,
            }
            .to_content()
            .map_err(|_| NodeError::Refused("receipt"))?;
            let event = MarmotAppEvent::new(
                hex::encode(self.npub),
                now / 1000,
                INIM_APP_KIND,
                vec![vec!["d".into(), D_TAG_READ.into()]],
                body,
            );
            let own = MessageRow {
                message_id: None,
                group_id: conversation.clone(),
                app_event_id: event.id.clone(),
                author: self.npub,
                direction: Direction::Out,
                kind: INIM_APP_KIND,
                created_at: event.created_at,
                epoch: None,
                payload: event
                    .encode()
                    .map_err(|_| NodeError::Refused("app_event_encode"))?,
                state: MessageState::Sent,
            };
            self.db.put_receipt(&author, &own, &of, now / 1000)?;
            self.bump("receipt");
            self.hit(CrashPoint::ReceiptAfterStored)?;
            self.outbox_add(&conversation);
        }
        Ok(())
    }

    /// Old receipts go, and messages with a stream key, mine and those of others
    /// (once in a while).
    pub(super) fn prune_receipts(&mut self, now: u64) -> Result<()> {
        let before = (now / 1000).saturating_sub(KEPT_S);
        if self.db.prune_payloads(D_TAG_READ, before)? > 0 {
            self.bump("receipts_forgotten");
        }
        // what they said is in a table of its own
        if self.db.prune_payloads(D_TAG_STREAM_KEY, before)? > 0 {
            self.bump("stream_keys_forgotten");
        }
        Ok(())
    }

    // ------------------------------------------------------- the author

    /// `author` says in `group` what it has read of my messages. Only in our
    /// conversation, and only while I tell it what I read.
    pub(super) fn on_read(
        &mut self,
        group: &[u8],
        author: Npub,
        content: &str,
        now: u64,
    ) -> Result<()> {
        if self.conversation_with(&author)?.as_deref() != Some(group) {
            self.bump("read_elsewhere");
            return Ok(());
        }
        let r = Read::from_content(content);
        self.payload_of(author, r.as_ref().err(), now)?;
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                self.bump(match e.category() {
                    "protocol_mismatch" => "read_later_version",
                    _ => "read_malformed",
                });
                return Ok(());
            }
        };
        if !self.db.told_what_is_read(&author)? {
            self.bump("read_not_wanted");
            return Ok(());
        }
        let of = r.group.unwrap_or_else(|| group.to_vec());
        for id in &r.ids {
            let mut mine = false;
            for app in self.db.own_named(&of, id)? {
                let Some(d) = self.db.delivery(&of, &app, &author)? else {
                    continue;
                };
                mine = true;
                if d.fate != Fate::Delivered {
                    // its `ACK` was lost, or is still to come
                    self.has_it(&of, &app, author, now)?;
                }
                let told = self.db.set_read(&of, &app, &author, now / 1000)?;
                self.events.extend(told);
            }
            if !mine {
                self.bump("read_of_none");
            }
        }
        Ok(())
    }

    /// `peer` has my message `app`, as it says itself: nothing of it goes
    /// there any more.
    fn has_it(&mut self, group: &[u8], app: &str, peer: Npub, now: u64) -> Result<()> {
        let Some(newest) = self.db.own_wires(group, app)?.first().copied() else {
            return Ok(());
        };
        let Some(e) = self.db.own_event(&newest)? else {
            return Ok(());
        };
        self.bump("read_before_ack");
        self.delivered_to(peer, &e, now)?;
        self.link.remove(&peer, &frame_id_of(&newest));
        self.host
            .ack_target(&MessageId::new(newest.to_vec()), &member(&peer))?;
        self.look_at_outbox(group);
        Ok(())
    }
}

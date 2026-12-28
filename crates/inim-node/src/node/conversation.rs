//! A contact's conversation, and those that were before it was added again
//! (Phase 5 patch 2b; spec §6.5, ADR-005, patch D10, note 5).
//!
//! An enrollment makes one 1:1 group: the contact's conversation. When the
//! contact is added again, the conversation so far is closed in the very
//! transaction that takes the new enrollment, at either side: whoever asks
//! may have stolen the contact's secret key, so what I write is not to go on
//! as if nothing had happened. A closed conversation is read, and what was on
//! its way to me still arrives; nothing of mine leaves in it any more, and
//! what waited there has failed for `conversation_closed`.
//!
//! Which group it is, is stored, not guessed by its members: a group of three
//! that one left has two members as well.

use inim_mls::host::Acked;

use super::*;
use crate::db::Stage;

/// Why nothing goes out in a conversation of before.
pub(super) const CLOSED: &str = "conversation_closed";

impl Node {
    /// The conversation with `npub`: the 1:1 group its enrollment made.
    /// `None`: there is none, or none yet, for whoever was just added again.
    ///
    /// Without an enrollment that says which (peers met in a group), it is
    /// the only group of the two that was not there before.
    pub fn conversation_with(&self, npub: &Npub) -> Result<Option<Vec<u8>>> {
        if let Some(g) = self.db.conversation(npub)? {
            // (who is in one whose state cannot be read, nobody can say: it is
            // the one it was, patch P5.5)
            return Ok(Some(g).filter(|g| self.is_damaged(g) || self.two_of_us(g, npub)));
        }
        let before = self.db.groups_before(npub)?;
        let mut only = None;
        for g in self.live_groups()? {
            if !before.contains(&g) && self.one_to_one(&g, npub) {
                if only.is_some() {
                    return Ok(None);
                }
                only = Some(g);
            }
        }
        Ok(only)
    }

    /// Whether `group` is a conversation that is only read.
    pub fn is_former(&self, group: &[u8]) -> bool {
        self.former.contains(group)
    }

    /// The conversations that are only read, the oldest first, with whom they
    /// were.
    pub fn former_conversations(&self) -> Result<Vec<(Vec<u8>, Npub)>> {
        self.db.former_conversations()
    }

    /// Nothing is written to, and nothing changed in, a former conversation.
    pub(super) fn may_write(&mut self, group: &[u8]) -> Result<()> {
        if self.is_former(group) {
            self.bump("former_refused");
            return Err(NodeError::Refused(CLOSED));
        }
        if self.is_damaged(group) {
            return Err(NodeError::Refused("group_damaged"));
        }
        Ok(())
    }

    /// What a new enrollment with `npub` closes, for the transaction that
    /// takes it: its conversation, unless others are in it by now.
    pub(super) fn conversation_to_close(&self, npub: &Npub) -> Result<Option<Vec<u8>>> {
        self.conversation_with(npub)
    }

    /// The transaction that closed `group` is through.
    pub(super) fn conversation_closed(
        &mut self,
        npub: &Npub,
        group: Option<Vec<u8>>,
        now: u64,
    ) -> Result<()> {
        let Some(group) = group else { return Ok(()) };
        self.bump("conversation_closed");
        self.former.insert(group.clone());
        self.quiet_former(npub, &group, now)
    }

    pub(super) fn former_groups(&self) -> Result<BTreeSet<Vec<u8>>> {
        let all = self.db.former_conversations()?;
        Ok(all.into_iter().map(|(g, _)| g).collect())
    }

    /// At open, before anything leaves: a crash may have come between the
    /// closing and this.
    pub(super) fn conversations_resume(&mut self, now: u64) -> Result<()> {
        for (g, n) in self.db.former_conversations()? {
            self.quiet_former(&n, &g, now)?;
        }
        Ok(())
    }

    /// What waits in `group` for `npub` goes nowhere. May run again.
    fn quiet_former(&mut self, npub: &Npub, group: &[u8], now: u64) -> Result<()> {
        for (frame, what) in self.link.frames_to(npub) {
            if matches!(&what, What::Group { group: g, .. } | What::Welcome { group: g, .. } if g == group)
            {
                self.link.remove(npub, &frame);
            }
        }
        let gid = GroupId::new(group.to_vec());
        for row in self.db.changes(false)? {
            if row.group_id.as_deref() != Some(group) {
                continue;
            }
            if row.stage == Stage::Engine
                && let Some(i) = &row.intent
            {
                self.host
                    .withdraw_intent(&gid, &MessageId::new(i.clone()))?;
            }
            self.change_closed(&row, now)?;
        }
        for i in self.db.own_queued(group)? {
            // the engine keeps it for later: it is mine again, and refused
            if self
                .host
                .withdraw_intent(&gid, &MessageId::new(i.clone()))?
            {
                self.db.give_back(group, &i)?;
                self.outbox_add(group);
            }
        }
        let mut commits = Vec::new();
        for f in self.host.engine.outbound_fanouts_for_group(&gid)? {
            if f.application_message().is_none() {
                commits.push(f.message_id().clone());
            }
            self.refuse_group_target(npub, f.message_id(), group, CLOSED, now)?;
        }
        for app in self.db.open_at(group, npub)? {
            self.give_up(group, &app, npub, CLOSED, now)?;
        }
        for id in commits {
            // Nobody is left who could take it: my copy of the group has the
            // change, hers does not (or she has it, and what she wrote after
            // it can be read). An invitation stays where it is: confirmed, it
            // would let somebody in.
            let invites = self
                .db
                .change_by_wire(id.as_slice())?
                .is_none_or(|c| c.kind == ChangeKind::Invite);
            if !invites && self.host.settle_unowed(&id, now)? == Acked::Confirmed {
                self.bump("former_commit_settled");
            }
        }
        self.look_at_outbox(group);
        Ok(())
    }
}

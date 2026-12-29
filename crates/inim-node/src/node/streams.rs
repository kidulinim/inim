//! The keys of the stream plane (spec §7.11 "Keys", ADR-026;
//! docs/plans/e13-node.md): all that the node has to do with streams.
//!
//! For each contact I make an Ed25519 key and say its public half inside MLS;
//! the contact does the same. With both of them the transport is told that this
//! contact may use streams on its lane (A10). When which key is said is decided
//! by [`crate::stream_keys`]; here is what it says done.
//!
//! **Said to whoever is there.** A key goes to a contact that was heard since
//! its lane opened, for streams go nowhere else. Nobody who has been away for
//! months has one waiting, and the node is not woken for it.
//!
//! **In the conversation of the two.** In a group everybody would get it, so
//! nobody says it there unasked: only who wants a stream does
//! ([`Node::want_stream`]), and the one it asked answers. Then the message names
//! whom it is for.
//!
//! **With the access it goes.** A revocation deletes both keys in its own
//! transaction, and A11 leaves before the router is told anything. An
//! enrollment begins with new ones.
//!
//! **Switched off** ([`super::NodeOptions::streams`]) the keys of others are
//! kept, and that is all.

use std::collections::{BTreeMap, BTreeSet};

use inim_mls::cgka_traits::app_event::MarmotAppEvent;
use inim_transport_api::{Action, LocalId, StreamRefusal, StreamState};
use inim_wire::contact::ContactCard;
use inim_wire::stream::{D_TAG_STREAM_KEY, StreamKeyMsg};
use zeroize::Zeroizing;

use super::dests::card_remote;
use super::{CrashPoint, GroupStatus, Node, random32};
use crate::db::{Arrival, Db, Direction, MessageRow, MessageState, StreamKeyRow, public_of};
use crate::profile::INIM_APP_KIND;
use crate::stream_keys::{Say, Told, number};
use crate::{Dest, NodeError, Npub, Result};

/// The feature a `HELLO` names (without `!`: whoever does not know it passes
/// over it).
pub(super) const FEATURE: &str = "streams";

/// A contact that is heard all the time is looked at this often.
const LOOK_MS: u64 = 60_000;

/// What the node keeps in memory for this module.
#[derive(Default)]
pub(super) struct Streams {
    pub(super) on: bool,
    /// Contacts to look at: something may be to be said to them.
    pub(super) due: BTreeSet<Npub>,
    /// When a limit is over that something for them waits for.
    wakes: BTreeMap<Npub, u64>,
    /// When they were looked at last because they were heard.
    looked: BTreeMap<Npub, u64>,
    /// Whom I want a stream with, and have no key of yet.
    wanted: BTreeSet<Npub>,
    /// What the transport said last.
    states: BTreeMap<Npub, StreamState>,
}

impl Streams {
    pub(super) fn new(on: bool) -> Streams {
        Streams {
            on,
            ..Streams::default()
        }
    }

    pub(super) fn wake(&self) -> Option<u64> {
        self.wakes.values().min().copied()
    }

    fn forget(&mut self, npub: &Npub) {
        self.due.remove(npub);
        self.wakes.remove(npub);
        self.looked.remove(npub);
        self.wanted.remove(npub);
        self.states.remove(npub);
    }
}

impl Node {
    // ------------------------------------------------------ who wants one

    /// I want a stream with `npub`: whether both keys are there. If not, mine
    /// is said, in a group too, and the other one answers with its own; then
    /// the transport says that it is ready ([`Self::stream_state`]). Refused
    /// (`no_streams_there`) if the last `HELLO` of its node names no streams:
    /// nothing would come of waiting.
    pub fn want_stream(&mut self, npub: &Npub, now: u64) -> Result<bool> {
        self.begin(now)?;
        if !self.streams.on {
            return Err(NodeError::Refused("streams_off"));
        }
        if self.peer_lane(npub)?.is_none() || self.refused.contains(npub) {
            return Err(NodeError::Refused("not_a_contact"));
        }
        let row = self.db.stream_key(npub)?.unwrap_or_default();
        if row.pair.without {
            return Err(NodeError::Refused("no_streams_there"));
        }
        if row.pair.ready() && row.pair.told != Told::Never {
            return Ok(true);
        }
        self.streams.wanted.insert(*npub);
        self.streams.due.insert(*npub);
        self.pump(now)?;
        Ok(false)
    }

    /// How streams stand with `npub`, as the transport said last; `None`: it
    /// has said nothing of it.
    pub fn stream_state(&self, npub: &Npub) -> Option<StreamState> {
        self.streams.states.get(npub).copied()
    }

    /// Whether anything is kept of the keys for `npub` (tests).
    #[cfg(feature = "sim")]
    pub fn knows_stream_key_for_test(&self, npub: &Npub) -> Result<bool> {
        Ok(self.db.stream_key(npub)?.is_some())
    }

    // ------------------------------------------------------- when to look

    /// At open: what was on its way, and what was still to be said.
    pub(super) fn streams_resume(&mut self) -> Result<()> {
        if self.streams.on {
            self.streams.due.extend(self.db.stream_keys_owed()?);
        }
        Ok(())
    }

    /// `peer` is heard on its lane: `first`, for the first time since that
    /// opened.
    pub(super) fn stream_heard(&mut self, peer: &Npub, first: bool, now: u64) {
        if !self.streams.on {
            return;
        }
        let last = self.streams.looked.get(peer);
        if first || last.is_none_or(|t| now >= t + LOOK_MS || now < *t) {
            self.streams.looked.insert(*peer, now);
            self.streams.due.insert(*peer);
        }
    }

    /// The `HELLO` of `peer` names streams, or does not.
    pub(super) fn stream_hello(&mut self, peer: &Npub, streams: bool) -> Result<()> {
        if !self.streams.on || self.peer_lane(peer)?.is_none() {
            return Ok(());
        }
        let mut row = self.db.stream_key(peer)?.unwrap_or_default();
        if row.pair.hello(streams) {
            self.db.tx(|c| Db::put_stream_key(c, peer, &row))?;
        }
        self.streams.due.insert(*peer);
        Ok(())
    }

    pub(super) fn streams_tick(&mut self, now: u64) {
        let over: Vec<Npub> = (self.streams.wakes.iter())
            .filter(|(_, t)| **t <= now)
            .map(|(n, _)| *n)
            .collect();
        for n in over {
            self.streams.wakes.remove(&n);
            self.streams.due.insert(n);
        }
    }

    /// Says the keys whose turn it is.
    pub(super) fn streams_pump(&mut self, now: u64) -> Result<()> {
        for npub in std::mem::take(&mut self.streams.due) {
            if self.streams.on {
                self.look_at_stream(npub, now)?;
            }
        }
        Ok(())
    }

    fn look_at_stream(&mut self, npub: Npub, now: u64) -> Result<()> {
        self.streams.wakes.remove(&npub);
        let mut row = self.db.stream_key(&npub)?.unwrap_or_default();
        if row.pair.ready() && row.pair.told != Told::Never {
            self.streams.wanted.remove(&npub);
        }
        if let (Told::OnWay, Some((g, app))) = (row.pair.told, &row.message) {
            match self.db.arrival(g, app, &npub)? {
                Arrival::OnWay => {}
                Arrival::Arrived => row.pair.arrived(now),
                Arrival::Never => row.pair.lost(),
            }
            if row.pair.told != Told::OnWay {
                self.db.tx(|c| Db::put_stream_key(c, &npub, &row))?;
            }
        }
        if self.hello.quiet.contains(&npub)
            || self.refused.contains(&npub)
            || !self.dest_of.contains_key(&npub)
            || self.peer_lane(&npub)?.is_none()
        {
            // it comes up again when it is heard
            return Ok(());
        }
        let ours = self
            .conversation_with(&npub)?
            .filter(|g| !self.is_former(g) && !self.is_damaged(g));
        let by_itself = ours.is_some() || self.streams.wanted.contains(&npub);
        let Some(say) = row.pair.next(now, by_itself) else {
            if let Some(t) = row.pair.wake() {
                self.streams.wakes.insert(npub, t.max(now + 1));
            }
            return Ok(());
        };
        let (group, to) = match ours {
            Some(g) => (g, None),
            None => match self.group_for_stream_key(&npub)? {
                Some(g) => (g, Some(npub)),
                None => return Ok(()),
            },
        };
        self.say_stream_key(npub, row, say, group, to, now)
    }

    /// A group the two of us share and that can be written to.
    fn group_for_stream_key(&self, npub: &Npub) -> Result<Option<Vec<u8>>> {
        for g in self.groups_shared(npub)? {
            if !self.is_former(&g) && self.group_status(&g)? == GroupStatus::Ok {
                return Ok(Some(g));
            }
        }
        Ok(None)
    }

    fn say_stream_key(
        &mut self,
        npub: Npub,
        mut row: StreamKeyRow,
        say: Say,
        group: Vec<u8>,
        to: Option<Npub>,
        now: u64,
    ) -> Result<()> {
        let new = match say {
            Say::Mine => None,
            Say::New { above } => {
                let seed = Zeroizing::new(random32());
                let mine = row.pair.mine.map_or(0, |m| m.0);
                let key = (number(above.max(mine), now), public_of(&seed));
                row.seed = Some(seed);
                Some(key)
            }
        };
        row.pair.said(new, now);
        let Some((n, key)) = row.pair.mine else {
            return Ok(());
        };
        let body = StreamKeyMsg {
            key,
            number: n,
            holds: row.pair.theirs.map_or(0, |t| t.0),
            to,
        }
        .to_content()
        .map_err(|_| NodeError::Refused("stream_key"))?;
        let event = MarmotAppEvent::new(
            hex::encode(self.npub),
            now / 1000,
            INIM_APP_KIND,
            vec![vec!["d".into(), D_TAG_STREAM_KEY.into()]],
            body,
        );
        let own = MessageRow {
            message_id: None,
            group_id: group.clone(),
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
        row.message = Some((group.clone(), event.id));
        self.db.say_stream_key(&npub, &row, &own, now / 1000)?;
        self.bump("stream_key_said");
        if new.is_some() {
            self.bump("stream_key_made");
        }
        self.hit(CrashPoint::StreamKeyAfterStored)?;
        if new.is_some() {
            self.emit_stream_peer(&npub, &row)?;
        }
        self.outbox_add(&group);
        Ok(())
    }

    // ------------------------------------------------- the key of a contact

    /// `author` says its key for me in `group` (queued in `app_inbox`).
    pub(super) fn on_stream_key(
        &mut self,
        group: &[u8],
        author: Npub,
        content: &str,
        now: u64,
    ) -> Result<()> {
        let k = StreamKeyMsg::from_content(content);
        self.payload_of(author, k.as_ref().err(), now)?;
        let k = match k {
            Ok(k) => k,
            Err(e) => {
                self.bump(match e.category() {
                    "protocol_mismatch" => "stream_key_later_version",
                    _ => "stream_key_malformed",
                });
                return Ok(());
            }
        };
        if self.is_former(group) {
            // of the time before it was made a contact anew
            self.bump("stream_key_of_before");
            return Ok(());
        }
        if self.refused.contains(&author)
            || self.db.is_blocked(&author)?
            || self.db.access_ended(&author)?
        {
            self.bump("stream_key_not_wanted");
            return Ok(());
        }
        let for_me = match k.to {
            Some(to) => to == self.npub,
            None => self.two_of_us(group, &author),
        };
        if !for_me {
            self.bump("stream_key_for_nobody");
            return Ok(());
        }
        let mut row = self.db.stream_key(&author)?.unwrap_or_default();
        let before = row.pair.clone();
        let what = row.pair.heard(k.number, k.key, k.holds, now);
        if row.pair != before {
            self.db.tx(|c| Db::put_stream_key(c, &author, &row))?;
        }
        if what.mine_is_old {
            // this copy came back from a backup, or somebody runs another one
            self.bump("stream_key_mine_is_old");
        }
        if what.no_number {
            self.bump("stream_key_no_number");
        }
        if what.key {
            self.bump("stream_key_taken");
            self.streams.wanted.remove(&author);
            self.hit(CrashPoint::StreamKeyAfterTaken)?;
            self.emit_stream_peer(&author, &row)?;
        }
        self.streams.due.insert(author);
        Ok(())
    }

    // ------------------------------------------------------- the transport

    /// A10 for `npub`, if both keys are there and its lane is open.
    fn emit_stream_peer(&mut self, npub: &Npub, row: &StreamKeyRow) -> Result<()> {
        let (Some(seed), Some((_, peer_key)), true) = (&row.seed, row.pair.theirs, self.streams.on)
        else {
            return Ok(());
        };
        let Some(p) = self.peer_lane(npub)? else {
            return Ok(());
        };
        let Ok(card) = ContactCard::decode(&p.card) else {
            return Ok(());
        };
        if self.open_dests.contains(&p.local_id) {
            self.out.push(Action::SetStreamPeer {
                id: p.local_id,
                remote: card_remote(&card),
                own_seed: seed.clone(),
                peer_key,
            });
            self.bump("stream_peer_set");
        }
        Ok(())
    }

    /// The same for all contacts of a lane that opens: the transport holds the
    /// keys in memory only. After their credentials (A5).
    pub(super) fn emit_stream_peers(&mut self, id: LocalId) -> Result<()> {
        if !self.streams.on {
            return Ok(());
        }
        for p in self.db.peer_lanes()? {
            if p.local_id == id
                && let Some(row) = self.db.stream_key(&p.npub)?
            {
                self.emit_stream_peer(&p.npub, &row)?;
            }
        }
        Ok(())
    }

    /// A contact is at another address now: the transport has its keys for that
    /// one, once it has the credential.
    pub(super) fn stream_peer_moved(&mut self, npub: &Npub) -> Result<()> {
        if let Some(row) = self.db.stream_key(npub)? {
            self.emit_stream_peer(npub, &row)?;
        }
        Ok(())
    }

    /// A11, if the transport was given keys for `npub`, whose address at lane
    /// `id` is, or was, `remote_hash`. Before the router is told that it may
    /// not come any more.
    pub(super) fn emit_stream_clear(&mut self, had: bool, id: LocalId, remote_hash: Dest) {
        if had && self.streams.on && self.open_dests.contains(&id) {
            self.out.push(Action::ClearStreamPeer { id, remote_hash });
            self.bump("stream_peer_cleared");
        }
    }

    /// Whether the transport has, or is to have, keys for `npub`.
    pub(super) fn has_stream_keys(&self, npub: &Npub) -> Result<bool> {
        Ok(self.streams.on && self.db.stream_key(npub)?.is_some_and(|r| r.pair.ready()))
    }

    /// The access of `npub` ended, or it is made a contact anew: its row went in
    /// the transaction of that.
    pub(super) fn stream_over(&mut self, npub: &Npub) {
        self.streams.forget(npub);
    }

    /// E12.
    pub(super) fn on_stream_peer(
        &mut self,
        id: LocalId,
        remote_hash: Dest,
        state: StreamState,
        now: u64,
    ) -> Result<()> {
        self.begin(now)?;
        let Some(npub) = self.by_dest.get(&remote_hash).copied() else {
            self.bump("stream_peer_unknown");
            return Ok(());
        };
        if !self.streams.on || self.lane_of(&npub) != Some(id) {
            self.bump("stream_peer_unknown");
            return Ok(());
        }
        self.streams.states.insert(npub, state);
        if state == StreamState::Refused(StreamRefusal::Key)
            && let Some(mut row) = self.db.stream_key(&npub)?
        {
            self.bump("stream_key_refused");
            let before = row.pair.clone();
            row.pair.refused();
            if row.pair != before {
                self.db.tx(|c| Db::put_stream_key(c, &npub, &row))?;
            }
            self.streams.due.insert(npub);
        }
        self.pump(now)
    }
}

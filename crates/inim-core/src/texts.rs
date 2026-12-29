//! Texts sent through the API (ADR-015 §11; migration 15): which message an
//! idempotency key was used for, and which agent wrote a message.
//!
//! A row is written before the node gets the message. Whether the node has the
//! message is not known here: the daemon asks the node, which stores a message
//! of its own before anything else happens to it.

use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::agents::AgentId;
use crate::audit::{ACTOR_OWNER, agent_actor};
use crate::{CoreError, Result};

/// How long a key is remembered (seconds).
pub const KEY_LIFE_S: u64 = 7 * 86_400;
/// Longest key (characters).
pub const KEY_MAX: usize = 128;
/// Ended keys dropped with each new text: more than one, so that they do not
/// pile up, and never so many that a text waits for them.
const DROPPED_AT_ONCE: i64 = 100;
/// Domain of the hash of a text.
const HASH_DOMAIN: &[u8] = b"INIM/sent-text/v1";
/// Domain of the hash of a text that answers a message.
const ANSWER_DOMAIN: &[u8] = b"INIM/sent-answer/v1";

/// A message by its app event id.
pub type MessageId = [u8; 32];

/// Whether `key` can be an idempotency key: 1 … [`KEY_MAX`] characters, none a
/// control character. It is compared as it is.
pub fn is_key(key: &str) -> bool {
    let n = key.chars().count();
    (1..=KEY_MAX).contains(&n) && !key.chars().any(char::is_control)
}

/// What is kept of what a call said: of its text, and of the message it answers
/// if it answers one.
fn hash(text: &str, reply_to: Option<&MessageId>) -> [u8; 32] {
    let of = |parts: &[&[u8]]| -> [u8; 32] {
        let mut h = Sha256::new();
        for p in parts {
            h.update(p);
        }
        h.finalize().into()
    };
    let text = of(&[HASH_DOMAIN, text.as_bytes()]);
    reply_to.map_or(text, |id| of(&[ANSWER_DOMAIN, id, &text]))
}

/// Keys are each caller's own: `None` is the owner.
fn actor(by: Option<&AgentId>) -> String {
    by.map_or_else(|| ACTOR_OWNER.to_owned(), agent_actor)
}

/// Keys used then or earlier have ended.
fn ended(now: u64) -> i64 {
    now.saturating_sub(KEY_LIFE_S) as i64
}

fn id32(v: Vec<u8>) -> Result<[u8; 32]> {
    v.try_into()
        .map_err(|_| CoreError::Integrity("32 bytes of a text's row".into()))
}

/// What a key was used for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyUse {
    pub conversation: Vec<u8>,
    /// The contact whose conversation it was, if it was one.
    pub peer: Option<[u8; 32]>,
    pub message: MessageId,
    /// The message was asked for again, or taken back: the node had it for
    /// certain, and never gets it a second time.
    pub taken: bool,
    text_hash: Option<[u8; 32]>,
}

impl KeyUse {
    /// Whether it was for this text, in answer to this message. Of a message
    /// that was taken back and forgotten nobody knows any more what it said:
    /// its key is spent, whatever text comes with it.
    pub fn is_for(&self, text: &str, reply_to: Option<&MessageId>) -> bool {
        self.text_hash.is_none_or(|h| h == hash(text, reply_to))
    }
}

/// What `key` was used for by this caller within the last [`KEY_LIFE_S`].
pub fn key_use(
    conn: &Connection,
    now: u64,
    by: Option<&AgentId>,
    key: &str,
) -> Result<Option<KeyUse>> {
    type Row = (Vec<u8>, Option<Vec<u8>>, Vec<u8>, bool, Option<Vec<u8>>);
    let row: Option<Row> = conn
        .query_row(
            "SELECT conversation, peer, message, taken, text_hash FROM text_keys
             WHERE actor = ?1 AND key = ?2 AND at > ?3",
            params![actor(by), key, ended(now)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    row.map(|(conversation, peer, message, taken, text_hash)| {
        Ok(KeyUse {
            conversation,
            peer: peer.map(id32).transpose()?,
            message: id32(message)?,
            taken,
            text_hash: text_hash.map(id32).transpose()?,
        })
    })
    .transpose()
}

/// A text about to go to the node.
#[derive(Debug, Clone, Copy)]
pub struct NewText<'a> {
    /// The agent that sends it; `None`: the owner.
    pub by: Option<&'a AgentId>,
    pub key: Option<&'a str>,
    pub conversation: &'a [u8],
    /// The contact whose conversation it is, if it is one.
    pub peer: Option<&'a [u8; 32]>,
    pub message: &'a MessageId,
    pub text: &'a str,
    /// The message it answers.
    pub reply_to: Option<&'a MessageId>,
}

/// Writes down a text before the node gets it. If this fails it must not get
/// it. An ended use of the same key makes room.
pub fn begin(conn: &Connection, now: u64, t: &NewText<'_>) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM text_keys WHERE rowid IN
           (SELECT rowid FROM text_keys WHERE at <= ?1 ORDER BY at LIMIT ?2)",
        params![ended(now), DROPPED_AT_ONCE],
    )?;
    if let Some(key) = t.key {
        tx.execute(
            "INSERT OR REPLACE INTO text_keys
               (actor, key, conversation, peer, message, text_hash, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                actor(t.by),
                key,
                t.conversation,
                t.peer.map(|p| &p[..]),
                &t.message[..],
                &hash(t.text, t.reply_to)[..],
                now as i64
            ],
        )?;
    }
    if let Some(agent) = t.by {
        tx.execute(
            "INSERT INTO agent_texts (message, agent, at) VALUES (?1, ?2, ?3)",
            params![&t.message[..], &agent[..], now as i64],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// The node has nothing of the message, for it refused it or never got it: as
/// if nobody had asked.
pub fn undo(conn: &Connection, message: &MessageId) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM text_keys WHERE message = ?1",
        params![&message[..]],
    )?;
    not_an_agents(&tx, message)?;
    tx.commit()?;
    Ok(())
}

fn not_an_agents(conn: &Connection, message: &MessageId) -> Result<()> {
    conn.execute(
        "DELETE FROM agent_texts WHERE message = ?1",
        params![&message[..]],
    )?;
    Ok(())
}

/// The node has the message for certain: from now on its key sends nothing,
/// also when the node knows the message no more.
pub fn taken(conn: &Connection, message: &MessageId) -> Result<()> {
    conn.execute(
        "UPDATE text_keys SET taken = 1 WHERE message = ?1 AND taken = 0",
        params![&message[..]],
    )?;
    Ok(())
}

/// The message was taken back before it left, and the node has forgotten it:
/// nothing here tells what it said any more. Its key stays used up.
pub fn forget(conn: &Connection, message: &MessageId) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "UPDATE text_keys SET taken = 1, text_hash = NULL
         WHERE message = ?1 AND (taken = 0 OR text_hash IS NOT NULL)",
        params![&message[..]],
    )?;
    not_an_agents(&tx, message)?;
    tx.commit()?;
    Ok(())
}

/// Forgets the texts of a conversation that is deleted with all it holds: who
/// wrote them, and their keys. In the transaction of the caller, and before the
/// messages themselves: they say which texts these are.
pub fn forget_all(conn: &Connection, conversation: &[u8]) -> Result<()> {
    conn.execute(
        "DELETE FROM agent_texts WHERE lower(hex(message)) IN
           (SELECT app_event_id FROM messages WHERE group_id = ?1)",
        [conversation],
    )?;
    conn.execute(
        "DELETE FROM text_keys WHERE conversation = ?1",
        [conversation],
    )?;
    Ok(())
}

/// The agent that wrote the message; `None`: none did.
pub fn written_by(conn: &Connection, message: &MessageId) -> Result<Option<AgentId>> {
    let v: Option<Vec<u8>> = conn
        .query_row(
            "SELECT agent FROM agent_texts WHERE message = ?1",
            params![&message[..]],
            |r| r.get(0),
        )
        .optional()?;
    v.map(|v| {
        v.try_into()
            .map_err(|_| CoreError::Integrity("an agent's id".into()))
    })
    .transpose()
}

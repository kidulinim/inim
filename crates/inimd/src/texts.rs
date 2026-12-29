//! Texts: sent once and only once, sent again when they failed, and taken back
//! (ADR-015 §11): `send_message`, `messages.send_again` and
//! `messages.withdraw`, for the owner and for agents. Everything here runs on
//! the node's thread, one call after another.
//!
//! A program that got no answer makes the same call again, with the same
//! idempotency key. The key says which message it was; whether there is that
//! message is asked of the node, which stores a message of its own before
//! anything else happens to it. So whenever inimd dies, the repetition finds
//! the message, or nobody has ever had it.

use inim_core::agents::AgentId;
use inim_core::texts::{self, MessageId, NewText};
use inim_ipc::{MessageParams, RpcError, SendParams, parse_params};
use inim_mls::cgka_traits::app_event::{MARMOT_APP_EVENT_KIND_CHAT, MarmotAppEvent};
use inim_node::profile::INIM_APP_KIND;
use inim_node::{
    Delivery, DeliveryState, MAX_APP_PAYLOAD, Node, NodeError, Npub, reply_tags, reply_to,
};
use serde_json::value::RawValue;
use serde_json::{Value, json};

use crate::agent_gate::{Gate, peer_of};
use crate::node_api::{
    delivery_json, delivery_str, node_err, not_found, npub_str, parse_npub, resolve,
};
use crate::node_host::Job;

#[cfg(test)]
mod tests;

/// A tag with eight random bytes in every text: two equal texts within one
/// second are two messages, and an id does not give away its text to somebody
/// who sees only ids. Whoever reads the text ignores the tag.
const SALT_TAG: &str = "salt";

// ---- parameters ------------------------------------------------------------------

pub fn parse_send(raw: Option<&RawValue>) -> Result<SendParams, RpcError> {
    let mut p: SendParams = parse_params(raw)?;
    if p.text.is_empty() {
        return Err(RpcError::invalid_params("empty text"));
    }
    if p.idempotency_key
        .as_deref()
        .is_some_and(|k| !texts::is_key(k))
    {
        return Err(RpcError::invalid_params(format!(
            "an idempotency key is 1 … {} characters without control characters",
            texts::KEY_MAX
        )));
    }
    if let Some(id) = &p.reply_to {
        let id = message_id(id.trim()).ok_or_else(|| {
            RpcError::invalid_params("reply_to is an app_event_id, 64 hex digits")
        })?;
        p.reply_to = Some(hex::encode(id));
    }
    Ok(p)
}

/// The conversation and the message.
pub fn parse_message(raw: Option<&RawValue>) -> Result<(String, MessageId), RpcError> {
    let p: MessageParams = parse_params(raw)?;
    let id = message_id(p.app_event_id.trim())
        .ok_or_else(|| RpcError::invalid_params("an app_event_id is 64 hex digits"))?;
    Ok((p.conv, id))
}

pub fn message_id(s: &str) -> Option<MessageId> {
    hex::decode(s).ok()?.try_into().ok()
}

/// The message that a call of `send_message` answers.
fn answered(p: &SendParams) -> Option<MessageId> {
    message_id(p.reply_to.as_deref()?)
}

// ---- what a message is ---------------------------------------------------------------

fn new_text(me: &Npub, created_at: u64, p: &SendParams) -> Result<MarmotAppEvent, RpcError> {
    let mut salt = [0u8; 8];
    getrandom::fill(&mut salt).map_err(|e| RpcError::app("internal", e.to_string()))?;
    let mut tags = vec![vec![SALT_TAG.to_owned(), hex::encode(salt)]];
    tags.extend(p.reply_to.iter().flat_map(|id| reply_tags(id)));
    Ok(MarmotAppEvent::new(
        hex::encode(me),
        created_at,
        MARMOT_APP_EVENT_KIND_CHAT,
        tags,
        p.text.as_str(),
    ))
}

/// Refuses a text that the node would refuse, for its length or since what it
/// answers is not in `group`: it is not to wait for a yes in vain.
pub fn may_be_sent(n: &Node, now: u64, group: &[u8], p: &SendParams) -> Result<(), RpcError> {
    let event = new_text(&n.npub(), now / 1000, p)?;
    let len = event.encode().map(|e| e.len());
    if !len.is_ok_and(|l| l <= MAX_APP_PAYLOAD) {
        return Err(node_err(NodeError::Refused("frame_too_large")));
    }
    if let Some(id) = reply_to(&event) {
        let named = n.db().message(group, id).map_err(node_err)?;
        if named.is_none_or(|(_, m)| m.kind != MARMOT_APP_EVENT_KIND_CHAT) {
            return Err(node_err(NodeError::Refused("no_such_message")));
        }
    }
    Ok(())
}

/// Whether the node has this text of mine.
pub fn is_there(n: &Node, group: &[u8], id: &MessageId) -> Result<bool, NodeError> {
    let kind = n.db().own_kind(group, &hex::encode(id))?;
    Ok(kind.is_some_and(|k| k != INIM_APP_KIND))
}

/// Where a message of mine stands, in one word: how far it got where it got
/// least far; `delivered` when everybody has it, `read` when everybody said
/// that it was read, `failed` when it is on its
/// way to nobody and somebody will not get it, `withdrawn` when I took it
/// back (one that had failed before stays `failed`). `waits`: the node has
/// not made it for anybody yet.
fn standing(d: &[Delivery], waits: bool) -> &'static str {
    use DeliveryState::{Delivered, Failed, Queued, Read, Received, Sent};
    if d.iter().any(|x| x.reason.as_deref() == Some("cancelled")) {
        return "withdrawn";
    }
    match [Queued, Sent, Received, Failed, Delivered, Read]
        .into_iter()
        .find(|s| d.iter().any(|x| x.state == *s))
    {
        Some(s) => delivery_str(s),
        // behind a change of the group, or there was nobody to write to
        None if waits => "queued",
        None => "sent",
    }
}

/// The message as it stands now. One the node has no more was taken back
/// before it left.
fn as_it_stands(n: &Node, group: &[u8], id: &MessageId) -> Result<Value, RpcError> {
    let app = hex::encode(id);
    let waits = n.db().own_waits(group, &app).map_err(node_err)?;
    let d = n.deliveries(group, &app).map_err(node_err)?;
    let state = waits.map_or("withdrawn", |(waits, _)| standing(&d, waits));
    Ok(answer(group, &app, state, true, &d))
}

fn answer(group: &[u8], app: &str, state: &str, repeated: bool, d: &[Delivery]) -> Value {
    json!({
        "app_event_id": app,
        "group": hex::encode(group),
        "state": state,
        // true: an earlier call sent it, this one sent nothing
        "repeated": repeated,
        "delivery": d.iter().map(delivery_json).collect::<Vec<_>>(),
    })
}

/// Whether `to` names the conversation the key was used in: its group id or,
/// of a contact's conversation (`peer`), the npub, also when that npub names a
/// newer one by now.
pub fn names(to: &str, group: &[u8], peer: Option<&Npub>) -> bool {
    let to = to.trim();
    if to.starts_with("npub1") {
        peer.is_some() && parse_npub(to).ok().as_ref() == peer
    } else {
        hex::decode(to).is_ok_and(|g| g == group)
    }
}

/// The contact whose conversation `group` is: the npub names it too.
pub fn contact_of(n: &Node, group: &[u8]) -> Result<Option<Npub>, RpcError> {
    let Some(k) = peer_of(n, group) else {
        return Ok(None);
    };
    let its = n.conversation_with(&k).map_err(node_err)?;
    Ok((its.as_deref() == Some(group)).then_some(k))
}

/// What a call of `send_message` asks for.
pub enum Asked {
    /// A text to be sent.
    Now,
    /// What an earlier call with this key asked for.
    Before(Known),
    /// Something else than the earlier call with this key.
    Otherwise,
}

/// A message an earlier call has sent.
pub struct Known {
    pub group: Vec<u8>,
    id: MessageId,
    /// It is asked for again for the first time.
    pub first: bool,
}

pub fn key_conflict() -> RpcError {
    RpcError::app(
        "idempotency_conflict",
        "this idempotency key was used for another text, another conversation or in answer to something else",
    )
}

impl Gate {
    /// Looks the key up among those of the caller (`None`: the owner).
    pub fn asked(
        &self,
        n: &Node,
        now: u64,
        by: Option<&AgentId>,
        p: &SendParams,
    ) -> Result<Asked, RpcError> {
        let Some(key) = &p.idempotency_key else {
            return Ok(Asked::Now);
        };
        let Some(k) = self.core(|c| texts::key_use(c.for_agents()?, now / 1000, by, key))? else {
            return Ok(Asked::Now);
        };
        let there = is_there(n, &k.conversation, &k.message).map_err(node_err)?;
        if !there {
            if !k.taken {
                // inimd died before the node got it: nobody ever had it
                self.core(|c| texts::undo(c.for_agents()?, &k.message))?;
                return Ok(Asked::Now);
            }
            // It was taken back and is forgotten. When inimd died before that
            // was done here as well, it is now.
            self.core(|c| texts::forget(c.for_agents()?, &k.message))?;
        }
        // Of a text that is forgotten nobody can say any more whether it was
        // this one: its key sends nothing, whatever comes with it.
        let same = !there || k.is_for(&p.text, answered(p).as_ref());
        Ok(if same && names(&p.to, &k.conversation, k.peer.as_ref()) {
            Asked::Before(Known {
                group: k.conversation,
                id: k.message,
                first: !k.taken,
            })
        } else {
            Asked::Otherwise
        })
    }

    /// The answer to a call that was made before.
    fn known(&self, n: &Node, k: &Known) -> Result<Value, RpcError> {
        if k.first {
            self.core(|c| texts::taken(c.for_agents()?, &k.id))?;
        }
        as_it_stands(n, &k.group, &k.id)
    }

    /// The agent that wrote a message of mine.
    pub fn text_by(&self, id: &MessageId) -> Result<Option<AgentId>, RpcError> {
        self.core(|c| texts::written_by(c.for_agents()?, id))
    }

    /// Sends a text into `group`. By an agent, or with a key, it is written
    /// down first.
    fn send(
        &self,
        n: &mut Node,
        now: u64,
        by: Option<&AgentId>,
        group: &[u8],
        p: &SendParams,
    ) -> Result<Value, RpcError> {
        let event = new_text(&n.npub(), now / 1000, p)?;
        let id =
            message_id(&event.id).ok_or_else(|| RpcError::app("internal", "an id that is none"))?;
        let key = p.idempotency_key.as_deref();
        let kept = by.is_some() || key.is_some();
        if kept {
            let peer = contact_of(n, group)?;
            let reply_to = answered(p);
            let t = NewText {
                by,
                key,
                conversation: group,
                peer: peer.as_ref(),
                message: &id,
                text: &p.text,
                reply_to: reply_to.as_ref(),
            };
            self.core(|c| texts::begin(c.for_agents()?, now / 1000, &t))?;
        }
        if let Err(e) = n.send_app_event(group, &event, now) {
            match is_there(n, group, &id) {
                Ok(false) => {
                    if kept && let Err(e) = self.core(|c| texts::undo(c.for_agents()?, &id)) {
                        tracing::error!(error = %e, "a refused text stays written down");
                    }
                    return Err(node_err(e));
                }
                // Stored is stored: it goes, whatever else went wrong.
                Ok(true) if !matches!(e, NodeError::Crashed(_)) => {
                    tracing::warn!(error = %e, "after a text was stored");
                }
                // The next call with its key finds out.
                _ => return Err(node_err(e)),
            }
        }
        let d = n.deliveries(group, &event.id).unwrap_or_default();
        Ok(answer(group, &event.id, "queued", false, &d))
    }

    /// Takes back a text of mine in `group`.
    fn withdraw(
        &self,
        n: &mut Node,
        now: u64,
        group: &[u8],
        id: &MessageId,
    ) -> Result<Value, RpcError> {
        if !is_there(n, group, id).map_err(node_err)? {
            return Err(not_found("message"));
        }
        // First of all: once the node has forgotten it, only this says that
        // its key sends nothing any more.
        self.core(|c| texts::taken(c.for_agents()?, id))?;
        let app = hex::encode(id);
        let w = n.cancel_message(group, &app, now).map_err(node_err)?;
        let state = if w.gone {
            if let Err(e) = self.core(|c| texts::forget(c.for_agents()?, id)) {
                tracing::error!(error = %e, "the hash of a text taken back is still there");
            }
            "withdrawn"
        } else {
            standing(&n.deliveries(group, &app).map_err(node_err)?, false)
        };
        let npubs = |k: &[Npub]| k.iter().map(npub_str).collect::<Vec<_>>();
        Ok(json!({
            "app_event_id": app,
            "group": hex::encode(group),
            "state": state,
            // nobody has it, and nobody will
            "gone": w.gone,
            "maybe": npubs(&w.maybe),
            "has": npubs(&w.has),
        }))
    }

    /// Sends a text of mine that failed once more to whom it failed at: the
    /// same text, nobody sees it twice. What was taken back stays so.
    fn send_again(
        &self,
        n: &mut Node,
        now: u64,
        group: &[u8],
        id: &MessageId,
    ) -> Result<Value, RpcError> {
        if !is_there(n, group, id).map_err(node_err)? {
            return Err(not_found("message"));
        }
        let app = hex::encode(id);
        n.send_again(group, &app, now).map_err(node_err)?;
        let d = n.deliveries(group, &app).map_err(node_err)?;
        Ok(answer(group, &app, standing(&d, true), false, &d))
    }

    // ---- jobs ----

    /// An agent's text.
    pub fn send_job(&self, by: AgentId, group: Vec<u8>, p: SendParams) -> Job {
        let gate = self.clone();
        Box::new(move |n, now| gate.send(n, now, Some(&by), &group, &p))
    }

    pub fn known_job(&self, k: Known) -> Job {
        let gate = self.clone();
        Box::new(move |n, _| gate.known(n, &k))
    }

    pub fn withdraw_job(&self, group: Vec<u8>, id: MessageId) -> Job {
        let gate = self.clone();
        Box::new(move |n, now| gate.withdraw(n, now, &group, &id))
    }

    pub fn again_job(&self, group: Vec<u8>, id: MessageId) -> Job {
        let gate = self.clone();
        Box::new(move |n, now| gate.send_again(n, now, &group, &id))
    }

    /// The owner's calls about texts of the profile; `None`: another method.
    pub fn text_job(&self, method: &str, raw: Option<&RawValue>) -> Option<Result<Job, RpcError>> {
        let gate = self.clone();
        Some(match method {
            "send_message" => parse_send(raw).map(|p| -> Job {
                Box::new(move |n, now| match gate.asked(n, now, None, &p)? {
                    Asked::Now => {
                        let group = resolve(n, &p.to)?;
                        gate.send(n, now, None, &group, &p)
                    }
                    Asked::Before(k) => gate.known(n, &k),
                    Asked::Otherwise => Err(key_conflict()),
                })
            }),
            "messages.withdraw" => parse_message(raw).map(|(conv, id)| -> Job {
                Box::new(move |n, now| {
                    let group = resolve(n, &conv)?;
                    gate.withdraw(n, now, &group, &id)
                })
            }),
            "messages.send_again" => parse_message(raw).map(|(conv, id)| -> Job {
                Box::new(move |n, now| {
                    let group = resolve(n, &conv)?;
                    gate.send_again(n, now, &group, &id)
                })
            }),
            _ => return None,
        })
    }
}

//! Reading texts (ADR-015 §12): `messages.list`, a page of a conversation, and
//! `messages.get`, the one an event names. Reading takes nothing away.
//!
//! A page ends after so many messages, or once they hold as much as the
//! longest one may, or once the answer is long enough for a line. So whatever
//! somebody writes, the conversation can be read (R-26 of p6-plan), and the
//! node's thread waits for no more than one page (R-14).

use inim_ipc::{MessageParams, MessagesParams, RpcError, parse_params};
use inim_mls::cgka_traits::app_event::{MARMOT_APP_EVENT_KIND_CHAT, MarmotAppEvent};
use inim_node::db::{Direction, MessageRow, MessageState, PageFrom};
use inim_node::profile::INIM_APP_KIND;
use inim_node::{MAX_APP_PAYLOAD, Node, reply_to};
use serde_json::value::RawValue;
use serde_json::{Value, json};

use crate::lists::fitting;
use crate::node_api::{delivery_json, node_err, not_found, npub_str, resolve};
use crate::node_host::Job;

/// Default and largest page.
const DEFAULT: u32 = 50;
pub const MOST: u32 = 200;

#[cfg(test)]
mod tests;

/// The message as the API shows it. The user has read `group` up to the place
/// `read_to`.
fn shown(
    n: &Node,
    group: &[u8],
    (place, m): &(i64, MessageRow),
    read_to: i64,
) -> Result<Value, RpcError> {
    let incoming = m.direction == Direction::In;
    // what became of a message of mine at each recipient
    let delivery = if incoming {
        None
    } else {
        let d = n.deliveries(group, &m.app_event_id).map_err(node_err)?;
        Some(d.iter().map(delivery_json).collect::<Vec<Value>>())
    };
    let text = (m.kind == MARMOT_APP_EVENT_KIND_CHAT)
        .then(|| MarmotAppEvent::decode(&m.payload).ok())
        .flatten();
    let mut v = json!({
        "place": place,
        "app_event_id": m.app_event_id,
        "author": npub_str(&m.author),
        "direction": if incoming { "in" } else { "out" },
        "kind": m.kind,
        "created_at": m.created_at,
        "state": match m.state {
            MessageState::Delivered => "delivered",
            MessageState::Sent => "sent",
            MessageState::Invalidated => "invalidated",
        },
        "text": text.as_ref().map(|e| &e.content),
        "untrusted": incoming,
        // of others' messages: whether the user has read it. The owner's alone
        "read": (incoming && m.kind != INIM_APP_KIND).then_some(*place <= read_to),
        "delivery": delivery,
    });
    if let Some(id) = text.as_ref().and_then(reply_to) {
        v["reply_to"] = json!(id);
    }
    Ok(v)
}

/// Which page `p` asks for.
fn from(p: &MessagesParams) -> Result<PageFrom, RpcError> {
    let place = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    match (p.before, p.after) {
        (None, None) => Ok(PageFrom::End),
        (Some(n), None) => Ok(PageFrom::Before(place(n))),
        (None, Some(n)) => Ok(PageFrom::After(place(n))),
        (Some(_), Some(_)) => Err(RpcError::invalid_params("give before or after, not both")),
    }
}

/// How long a message is as it is stored.
pub fn length(n: &Node, group: &[u8], app_event_id: &str) -> Result<usize, RpcError> {
    let m = n.db().message(group, app_event_id).map_err(node_err)?;
    Ok(m.map_or(0, |(_, m)| m.payload.len()))
}

fn read_page(n: &Node, p: &MessagesParams, from: PageFrom) -> Result<Value, RpcError> {
    let g = resolve(n, &p.conv)?;
    let limit = p.limit.unwrap_or(DEFAULT).clamp(1, MOST) as usize;
    let service = p.service != Some(false);
    let page = n
        .db()
        .messages_page(&g, from, service, limit, MAX_APP_PAYLOAD)
        .map_err(node_err)?;
    let read_to = n.db().read_to(&g).map_err(node_err)?;
    let mut rows = page
        .rows
        .iter()
        .map(|m| shown(n, &g, m, read_to))
        .collect::<Result<Vec<Value>, _>>()?;
    // what stands nearest to the place comes first until it is known how much
    // of it fits
    let back = !matches!(from, PageFrom::After(_));
    if back {
        rows.reverse();
    }
    // of a text to many the list of who has it is the longer part
    let fit = fitting(&rows, limit);
    let more = page.more || fit < rows.len();
    rows.truncate(fit);
    let next = rows.last().filter(|_| more).map(|m| m["place"].clone());
    if back {
        rows.reverse();
    }
    Ok(json!({ "group": hex::encode(&g), "messages": rows, "next": next }))
}

fn read_one(n: &Node, p: &MessageParams, all: bool) -> Result<Value, RpcError> {
    let g = resolve(n, &p.conv)?;
    let m = n
        .db()
        .message(&g, &p.app_event_id)
        .map_err(node_err)?
        // what the nodes write each other is nothing to read
        .filter(|(_, m)| all || m.kind != INIM_APP_KIND)
        .ok_or_else(|| not_found("message"))?;
    let read_to = n.db().read_to(&g).map_err(node_err)?;
    let message = shown(n, &g, &m, read_to)?;
    Ok(json!({ "group": hex::encode(&g), "message": message }))
}

/// `messages.list` and `messages.get`, for the owner (`all`) or an agent;
/// `None`: another method.
pub fn reading_job(
    method: &str,
    raw: Option<&RawValue>,
    all: bool,
) -> Option<Result<Job, RpcError>> {
    Some(match method {
        "messages.list" => parse_params::<MessagesParams>(raw).and_then(|p| {
            let from = from(&p)?;
            Ok(Box::new(move |n: &mut Node, _| read_page(n, &p, from)) as Job)
        }),
        "messages.get" => parse_params::<MessageParams>(raw)
            .map(|p| -> Job { Box::new(move |n, _| read_one(n, &p, all)) }),
        _ => return None,
    })
}

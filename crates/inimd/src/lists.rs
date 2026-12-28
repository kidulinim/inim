//! Lists go out a page at a time (ADR-015 §12): an object with the list under
//! its name and, in `next`, where to go on, null when that was all. The node
//! and the core answer with whole lists; here they are cut.
//!
//! A page ends after so many rows, or when it is long enough for a line. The
//! place to go on from is made of the last row itself, not of a number: rows
//! that come or go in between make nobody miss one or see one twice.

use std::mem::discriminant;

use inim_core::audit;
use inim_core::events::Connection;
use inim_ipc::{MAX_LINE, PageParams, RpcError, parse_params};
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};

use crate::node_api::parse_npub;
use crate::server::core_err;

/// The most rows in one answer.
pub const MAX_ROWS: usize = 1000;
/// Rows of the audit log in one, if nobody says how many.
const AUDIT_DEFAULT: u32 = 50;
/// How long a page of more than one row gets, in bytes of JSON.
pub const PAGE_BYTES: usize = MAX_LINE / 2;

/// How the rows of a list are ordered.
#[derive(Debug, Clone, Copy)]
enum Order {
    /// By these fields, a field that is null or missing first. An empty name:
    /// by the row itself.
    By(&'static [&'static str]),
    /// As they come, the oldest first; none of these rows ever goes.
    AsGiven(&'static str),
}

const LISTS: &[(&str, &str, Order)] = &[
    ("contacts.list", "contacts", Order::By(&["npub"])),
    ("blocklist.list", "blocked", Order::By(&[""])),
    ("offers.list", "offers", Order::By(&["npub"])),
    (
        "requests.list",
        "requests",
        Order::By(&["received_at", "id", "npub"]),
    ),
    (
        "approvals.list",
        "approvals",
        Order::By(&["created_at", "id"]),
    ),
    ("search.list", "searches", Order::By(&["created_at", "id"])),
    ("agents.list", "agents", Order::AsGiven("id")),
    ("invite.list", "invitations", Order::AsGiven("id")),
    ("link.list", "links", Order::AsGiven("id")),
];

fn list_of(method: &str) -> Option<(&'static str, Order)> {
    LISTS
        .iter()
        .find(|(m, ..)| *m == method)
        .map(|(_, name, order)| (*name, *order))
}

/// What of the parameters is for the page, and what is left for the method.
pub fn split(
    method: &str,
    raw: Option<&RawValue>,
) -> Result<(PageParams, Option<Box<RawValue>>), RpcError> {
    let whole = || raw.map(ToOwned::to_owned);
    if list_of(method).is_none() {
        return Ok((PageParams::default(), whole()));
    }
    let Some(Ok(mut o)) = raw.map(|r| serde_json::from_str::<Map<String, Value>>(r.get())) else {
        // none, or not an object: the method says so itself
        return Ok((PageParams::default(), whole()));
    };
    let page: Map<String, Value> = ["after", "limit"]
        .iter()
        .filter_map(|k| o.remove(*k).map(|v| ((*k).to_owned(), v)))
        .collect();
    let page = serde_json::from_value(Value::Object(page))
        .map_err(|e| RpcError::invalid_params(e.to_string()))?;
    let rest = serde_json::value::to_raw_value(&o)
        .map_err(|e| RpcError::app("internal", e.to_string()))?;
    Ok((page, Some(rest)))
}

/// What a row is ordered by: numbers as numbers, also at the end of an id
/// (`call:9` before `call:10`), and npubs as keys.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Number(u64),
    Key([u8; 32]),
    Text(String, u64),
}

impl Part {
    fn of(v: &Value) -> Part {
        match v {
            Value::Null => Part::Number(0),
            Value::Number(n) => Part::Number(n.as_u64().unwrap_or(0)),
            v => Part::read(v.as_str().unwrap_or_default()),
        }
    }

    fn read(s: &str) -> Part {
        if let Ok(npub) = parse_npub(s) {
            return Part::Key(npub);
        }
        let numbered = s.rsplit_once(':').map(|(name, n)| (name, n.parse()));
        match numbered {
            Some((name, Ok(n))) => Part::Text(name.to_owned(), n),
            _ => Part::Text(s.to_owned(), 0),
        }
    }
}

fn at<'a>(row: &'a Value, field: &str) -> &'a Value {
    if field.is_empty() { row } else { &row[field] }
}

fn place(row: &Value, fields: &[&str]) -> Vec<Part> {
    fields.iter().map(|f| Part::of(at(row, f))).collect()
}

/// The place as it goes out: the values of the fields, in order.
fn written(row: &Value, fields: &[&str]) -> String {
    let one = |f: &&str| match at(row, f) {
        Value::String(s) => s.clone(),
        v => v.as_u64().unwrap_or(0).to_string(),
    };
    fields.iter().map(one).collect::<Vec<_>>().join(":")
}

/// A place as it came back, if it is one in a list with rows like `row`.
fn read(place: &str, fields: &[&str], row: &Value) -> Option<Vec<Part>> {
    let mut parts = place.splitn(fields.len(), ':');
    let one = |f: &&str| {
        let s = parts.next()?;
        let like = Part::of(at(row, f));
        let part = match like {
            Part::Number(_) => Part::Number(s.parse().ok()?),
            _ => Part::read(s),
        };
        (discriminant(&part) == discriminant(&like)).then_some(part)
    };
    fields.iter().map(one).collect()
}

fn no_place() -> RpcError {
    RpcError::invalid_params("after is `next` of the last answer")
}

/// The page of `answer` that `p` asks for. What is no list stays as it is.
pub fn page(method: &str, p: &PageParams, answer: Value) -> Result<Value, RpcError> {
    let Some((name, order)) = list_of(method) else {
        return Ok(answer);
    };
    let Value::Array(mut rows) = answer else {
        return Ok(answer);
    };
    let fields: &[&str] = match &order {
        Order::By(fields) => {
            rows.sort_by_cached_key(|r| place(r, fields));
            fields
        }
        Order::AsGiven(id) => std::slice::from_ref(id),
    };
    if let (Some(after), Some(first)) = (&p.after, rows.first()) {
        let after = read(after, fields, first).ok_or_else(no_place)?;
        let seen = match order {
            Order::By(_) => rows.partition_point(|r| place(r, fields) <= after),
            Order::AsGiven(_) => {
                let its = rows.iter().position(|r| place(r, fields) == after);
                its.ok_or_else(no_place)? + 1
            }
        };
        rows.drain(..seen);
    }
    let limit = p
        .limit
        .map_or(MAX_ROWS, |n| (n as usize).clamp(1, MAX_ROWS));
    let n = fitting(&rows, limit);
    let next = (n < rows.len()).then(|| written(&rows[n - 1], fields));
    rows.truncate(n);
    Ok(json!({ name: rows, "next": next }))
}

/// `list_audit_log`: the newest first, so a page goes on with what is older.
pub fn audit_log(c: &Connection, raw: Option<&RawValue>) -> Result<Value, RpcError> {
    let p: PageParams = parse_params(raw)?;
    let after = p
        .after
        .map_or(Ok(i64::MAX), |s| s.parse())
        .map_err(|_| no_place())?;
    let limit = p.limit.unwrap_or(AUDIT_DEFAULT).clamp(1, MAX_ROWS as u32);
    let rows = audit::before(c, after, limit + 1).map_err(core_err)?;
    let mut rows: Vec<Value> = rows.iter().map(|r| json!(r)).collect();
    let n = fitting(&rows, limit as usize);
    let next = (n < rows.len()).then(|| rows[n - 1]["id"].to_string());
    rows.truncate(n);
    Ok(json!({ "entries": rows, "next": next }))
}

/// How many of `rows` make a page of at most `limit`: one at least, if there
/// is one.
pub fn fitting(rows: &[Value], limit: usize) -> usize {
    let mut bytes = 0;
    let fits = |(i, r): &(usize, &Value)| {
        bytes += r.to_string().len() + 1;
        *i == 0 || bytes <= PAGE_BYTES
    };
    rows.iter().take(limit).enumerate().take_while(fits).count()
}

#[cfg(test)]
mod tests;

//! Audit log (spec §10.3, §14.1): security-relevant actions without
//! plaintext or secrets. Who acted is `owner` or `agent:<id>` (ADR-015 §8).

use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::{Value, json};

use crate::Result;
use crate::agents::AgentId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    Refused,
    Failed,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::Refused => "refused",
            Outcome::Failed => "failed",
        }
    }
}

/// The actor of everything done with the owner token.
pub const ACTOR_OWNER: &str = "owner";

/// Rows kept of one agent. The owner's are never pushed out.
pub const AGENT_ROWS: i64 = 10_000;

/// The actor name of an agent.
pub fn agent_actor(id: &AgentId) -> String {
    format!("agent:{}", hex::encode(id))
}

fn insert(
    conn: &Connection,
    now: u64,
    actor: &str,
    action: &str,
    outcome: Outcome,
    detail: Option<Value>,
) -> Result<i64> {
    let detail = detail.map(|d| d.to_string());
    conn.execute(
        "INSERT INTO audit_log (at, action, actor, outcome, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![now as i64, action, actor, outcome.as_str(), detail],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Appends one record of the owner. `detail` must hold only non-secret facts.
pub fn record(
    conn: &Connection,
    now: u64,
    action: &str,
    outcome: Outcome,
    detail: Option<Value>,
) -> Result<()> {
    insert(conn, now, ACTOR_OWNER, action, outcome, detail).map(|_| ())
}

/// Appends one record of an agent and drops its oldest ones beyond
/// [`AGENT_ROWS`].
pub fn record_agent(
    conn: &Connection,
    now: u64,
    agent: &AgentId,
    action: &str,
    outcome: Outcome,
    detail: Option<Value>,
) -> Result<i64> {
    let actor = agent_actor(agent);
    let id = insert(conn, now, &actor, action, outcome, detail)?;
    conn.execute(
        "DELETE FROM audit_log WHERE actor = ?1 AND id <=
           (SELECT id FROM audit_log WHERE actor = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)",
        params![actor, AGENT_ROWS],
    )?;
    Ok(id)
}

/// The row of an agent's action before it happens: `failed`, `interrupted`
/// until [`finish`] says otherwise. If this fails the action must not happen.
pub fn begin(conn: &Connection, now: u64, agent: &AgentId, action: &str) -> Result<i64> {
    record_agent(
        conn,
        now,
        agent,
        action,
        Outcome::Failed,
        Some(json!({ "interrupted": true })),
    )
}

/// Completes the row `id`.
pub fn finish(conn: &Connection, id: i64, outcome: Outcome, detail: Option<Value>) -> Result<()> {
    let detail = detail.map(|d| d.to_string());
    conn.execute(
        "UPDATE audit_log SET outcome = ?2, detail = ?3 WHERE id = ?1",
        params![id, outcome.as_str(), detail],
    )?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuditEntry {
    pub id: i64,
    pub at: u64,
    pub action: String,
    pub actor: String,
    pub outcome: String,
    pub detail: Option<String>,
}

/// Most recent entries first.
pub fn recent(conn: &Connection, limit: u32) -> Result<Vec<AuditEntry>> {
    before(conn, i64::MAX, limit)
}

/// The entries before the one with this number, most recent first.
pub fn before(conn: &Connection, id: i64, limit: u32) -> Result<Vec<AuditEntry>> {
    let mut stmt = conn.prepare(
        "SELECT id, at, action, actor, outcome, detail FROM audit_log
         WHERE id < ?1 ORDER BY id DESC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![id, limit], |r| {
        Ok(AuditEntry {
            id: r.get(0)?,
            at: r.get::<_, i64>(1)?.max(0) as u64,
            action: r.get(2)?,
            actor: r.get(3)?,
            outcome: r.get(4)?,
            detail: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

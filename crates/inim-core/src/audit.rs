//! Audit log (spec §10.3, §14.1): security-relevant actions without
//! plaintext or secrets.

use rusqlite::{Connection, params};
use serde::Serialize;

use crate::Result;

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

/// Who acted. Phase 2 has only the profile owner; Phase 6 adds agent tokens.
pub const ACTOR_OWNER: &str = "owner";

/// Appends one record. `detail` must hold only non-secret facts.
pub fn record(
    conn: &Connection,
    now: u64,
    action: &str,
    outcome: Outcome,
    detail: Option<serde_json::Value>,
) -> Result<()> {
    let detail = detail.map(|d| d.to_string());
    conn.execute(
        "INSERT INTO audit_log (at, action, actor, outcome, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![now as i64, action, ACTOR_OWNER, outcome.as_str(), detail],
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
    let mut stmt = conn.prepare(
        "SELECT id, at, action, actor, outcome, detail FROM audit_log ORDER BY id DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map([limit], |r| {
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

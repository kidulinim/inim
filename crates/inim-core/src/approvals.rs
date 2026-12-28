//! Calls of agents that wait for a yes (ADR-015 §9; migration 18). The call
//! itself is kept, as it was found when the agent asked: who decides sees
//! what will run. When it is settled its parameters go, and what became of it
//! is written in one transaction with the event that tells of it.
//!
//! What a call is, and whether its right still stands, is not known here; the
//! daemon says it.

use rusqlite::{Connection, Row, params};

use crate::agents::AgentId;
use crate::{CoreError, Result, audit, events};

/// How long a call waits for somebody to decide, and how long it is known
/// what became of it (s).
pub const LIVES_S: u64 = 7 * 86_400;
/// How long the yes to an export is good (s).
pub const ALLOWED_S: u64 = 600;
/// Calls that wait, of one agent and of all together.
pub const MAX_OPEN_EACH: usize = 16;
pub const MAX_OPEN: usize = 64;
/// The texts of one agent that wait, and those of all, in bytes: one may be
/// 256 KiB long. What other calls say is short.
pub const MAX_BYTES_EACH: usize = 1 << 20;
pub const MAX_BYTES: usize = 4 << 20;
/// Of how many calls of one agent it is known what became of them.
pub const MAX_KNOWN_EACH: usize = 256;

/// Where a call stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Nobody has decided.
    Open,
    /// The yes is there and it runs, or inimd died in between.
    Running,
    /// The yes is there, and the agent makes the call.
    Allowed,
    Done,
    Failed,
    /// inimd died while it ran: it may have been done.
    Unsure,
    Rejected,
    /// Taken back by the agent.
    Withdrawn,
    /// Nobody decided in time, or the token or the right has ended.
    Expired,
}

const STATES: &[(State, &str)] = &[
    (State::Open, "open"),
    (State::Running, "running"),
    (State::Allowed, "allowed"),
    (State::Done, "done"),
    (State::Failed, "failed"),
    (State::Unsure, "unsure"),
    (State::Rejected, "rejected"),
    (State::Withdrawn, "withdrawn"),
    (State::Expired, "expired"),
];

impl State {
    pub fn as_str(self) -> &'static str {
        STATES
            .iter()
            .find(|(s, _)| *s == self)
            .map_or("", |(_, n)| n)
    }

    fn parse(s: &str) -> Result<State> {
        STATES
            .iter()
            .find(|(_, n)| *n == s)
            .map(|(s, _)| *s)
            .ok_or_else(|| CoreError::Integrity(format!("approvals state {s:?}")))
    }

    pub fn is_settled(self) -> bool {
        !matches!(self, State::Open | State::Running | State::Allowed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub id: i64,
    pub agent: AgentId,
    pub method: String,
    pub capability: String,
    pub conversation: Option<Vec<u8>>,
    /// The contact whose npub names that conversation.
    pub peer: Option<[u8; 32]>,
    /// `None` once it is settled.
    pub params: Option<String>,
    pub key: Option<String>,
    pub state: State,
    /// A JSON object.
    pub outcome: Option<String>,
    /// `owner` or `agent:<id>`.
    pub decided_by: Option<String>,
    pub created_at: u64,
    pub expires_at: u64,
    pub settled_at: Option<u64>,
}

/// A call that is to wait.
#[derive(Debug, Clone, Copy)]
pub struct Ask<'a> {
    pub agent: &'a AgentId,
    pub method: &'a str,
    pub capability: &'a str,
    pub conversation: Option<&'a [u8]>,
    pub peer: Option<&'a [u8; 32]>,
    /// A JSON object.
    pub params: &'a str,
    pub key: Option<&'a str>,
}

/// The event that tells of a change: its type and what it says.
pub type Tells = (&'static str, String);

const COLUMNS: &str = "id, agent, method, capability, conversation, params, key, state, outcome,
     decided_by, created_at, expires_at, settled_at, peer";

fn approval(r: &Row<'_>) -> Result<Approval> {
    let time = |v: i64| v.max(0) as u64;
    Ok(Approval {
        id: r.get(0)?,
        agent: r
            .get::<_, Vec<u8>>(1)?
            .try_into()
            .map_err(|_| CoreError::Integrity("an agent's id".into()))?,
        method: r.get(2)?,
        capability: r.get(3)?,
        conversation: r.get(4)?,
        params: r.get(5)?,
        key: r.get(6)?,
        state: State::parse(&r.get::<_, String>(7)?)?,
        outcome: r.get(8)?,
        decided_by: r.get(9)?,
        created_at: time(r.get(10)?),
        expires_at: time(r.get(11)?),
        settled_at: r.get::<_, Option<i64>>(12)?.map(time),
        peer: r
            .get::<_, Option<Vec<u8>>>(13)?
            .and_then(|v| v.try_into().ok()),
    })
}

fn select(conn: &Connection, rest: &str, p: impl rusqlite::Params) -> Result<Vec<Approval>> {
    read(conn, &format!("SELECT {COLUMNS} FROM approvals {rest}"), p)
}

fn read(conn: &Connection, sql: &str, p: impl rusqlite::Params) -> Result<Vec<Approval>> {
    let mut st = conn.prepare(sql)?;
    let mut rows = st.query(p)?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(approval(r)?);
    }
    Ok(out)
}

// ---- asking ----------------------------------------------------------------------

/// Keeps a call until somebody decides; `now` in Unix milliseconds. `tells`
/// makes the event, once the number is known. What became of the agent's
/// oldest calls beyond [`MAX_KNOWN_EACH`] is forgotten.
pub fn ask(
    conn: &Connection,
    now: u64,
    a: &Ask<'_>,
    tells: impl FnOnce(&Approval) -> Tells,
) -> Result<Approval> {
    let tx = conn.unchecked_transaction()?;
    // as long as the text is, and not as JSON writes it: up to six times that.
    // The length of a TEXT ends at a zero, that of a BLOB does not.
    const LONG: &str = "length(CAST(coalesce(json_extract(params, '$.text'), '') AS BLOB))";
    let [all, its, all_bytes, its_bytes, more]: [i64; 5] = tx.query_row(
        &format!(
            "SELECT count(*), coalesce(sum(agent = ?1), 0), coalesce(sum({LONG}), 0),
                    coalesce(sum((agent = ?1) * {LONG}), 0),
                    (SELECT {LONG} FROM (SELECT ?2 AS params))
             FROM approvals WHERE settled_at IS NULL"
        ),
        params![&a.agent[..], a.params],
        |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?]),
    )?;
    if its >= MAX_OPEN_EACH as i64
        || all >= MAX_OPEN as i64
        || its_bytes + more > MAX_BYTES_EACH as i64
        || all_bytes + more > MAX_BYTES as i64
    {
        return Err(CoreError::Refused("approvals_full"));
    }
    let now_s = now / 1000;
    tx.execute(
        "INSERT INTO approvals
           (agent, method, capability, conversation, params, key, state, created_at, expires_at,
            peer)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'open', ?7, ?8, ?9)",
        params![
            &a.agent[..],
            a.method,
            a.capability,
            a.conversation,
            a.params,
            a.key,
            now_s as i64,
            (now_s + LIVES_S) as i64,
            a.peer.map(|k| &k[..])
        ],
    )?;
    let made = one(&tx, tx.last_insert_rowid())?;
    tx.execute(
        "DELETE FROM approvals WHERE agent = ?1 AND settled_at IS NOT NULL AND id <=
           (SELECT id FROM approvals WHERE agent = ?1 AND settled_at IS NOT NULL
            ORDER BY id DESC LIMIT 1 OFFSET ?2)",
        params![&a.agent[..], MAX_KNOWN_EACH as i64],
    )?;
    tell(&tx, now, &made, tells(&made))?;
    tx.commit()?;
    Ok(made)
}

/// The event goes with its conversation.
fn tell(tx: &Connection, now: u64, a: &Approval, (kind, body): Tells) -> Result<()> {
    events::write_about(tx, now, a.conversation.as_deref(), (kind, &body))?;
    Ok(())
}

fn one(conn: &Connection, id: i64) -> Result<Approval> {
    get(conn, id)?.ok_or_else(|| CoreError::Integrity("an approval went missing".into()))
}

// ---- reading ---------------------------------------------------------------------

pub fn get(conn: &Connection, id: i64) -> Result<Option<Approval>> {
    Ok(select(conn, "WHERE id = ?1", [id])?.pop())
}

/// The same call of this agent, if it waits already.
pub fn same(
    conn: &Connection,
    agent: &AgentId,
    method: &str,
    call: &str,
) -> Result<Option<Approval>> {
    Ok(select(
        conn,
        "WHERE agent = ?1 AND method = ?2 AND params = ?3 AND state = 'open'",
        params![&agent[..], method, call],
    )?
    .pop())
}

/// The last one this agent asked for with `key`.
pub fn with_key(conn: &Connection, agent: &AgentId, key: &str) -> Result<Option<Approval>> {
    Ok(select(
        conn,
        "WHERE agent = ?1 AND key = ?2 ORDER BY id DESC LIMIT 1",
        params![&agent[..], key],
    )?
    .pop())
}

/// Those that are not settled and the last `settled` of the others, the
/// oldest first; `of`: only this agent's.
pub fn list(conn: &Connection, of: Option<&AgentId>, settled: usize) -> Result<Vec<Approval>> {
    select(
        conn,
        "WHERE (?1 IS NULL OR agent = ?1) AND (settled_at IS NULL OR id IN
           (SELECT id FROM approvals WHERE settled_at IS NOT NULL AND (?1 IS NULL OR agent = ?1)
            ORDER BY id DESC LIMIT ?2))
         ORDER BY id",
        params![of.map(|a| &a[..]), settled as i64],
    )
}

/// Those that are not settled, without their parameters: a call can be long,
/// and this is asked often.
pub fn live(conn: &Connection) -> Result<Vec<Approval>> {
    let columns = COLUMNS.replace("params", "NULL");
    read(
        conn,
        &format!("SELECT {columns} FROM approvals WHERE settled_at IS NULL ORDER BY id"),
        [],
    )
}

/// Those inimd was at when it died.
pub fn cut_off(conn: &Connection) -> Result<Vec<Approval>> {
    select(conn, "WHERE state = 'running' ORDER BY id", [])
}

// ---- deciding --------------------------------------------------------------------

/// The actor name of who decides; `None`: the owner.
pub fn decider(by: Option<&AgentId>) -> String {
    by.map_or(audit::ACTOR_OWNER.to_owned(), audit::agent_actor)
}

/// The yes: from here on it runs. False: it waits no more.
pub fn begin(conn: &Connection, now: u64, id: i64, by: Option<&AgentId>) -> Result<bool> {
    let n = conn.execute(
        "UPDATE approvals SET state = 'running', decided_by = ?2
         WHERE id = ?1 AND state = 'open' AND expires_at > ?3",
        params![id, decider(by), (now / 1000) as i64],
    )?;
    Ok(n == 1)
}

/// The yes to a call the agent makes itself, good for [`ALLOWED_S`]. False:
/// it waits no more.
pub fn allow(
    conn: &Connection,
    now: u64,
    id: i64,
    by: Option<&AgentId>,
    tells: impl FnOnce(&Approval) -> Tells,
) -> Result<bool> {
    let tx = conn.unchecked_transaction()?;
    let now_s = now / 1000;
    let n = tx.execute(
        "UPDATE approvals SET state = 'allowed', decided_by = ?2, expires_at = ?4
         WHERE id = ?1 AND state = 'open' AND expires_at > ?3",
        params![id, decider(by), now_s as i64, (now_s + ALLOWED_S) as i64],
    )?;
    if n == 0 {
        return Ok(false);
    }
    let a = one(&tx, id)?;
    tell(&tx, now, &a, tells(&a))?;
    tx.commit()?;
    Ok(true)
}

/// The yes to `method` that `agent` has and has not used yet.
pub fn allowed(
    conn: &Connection,
    now: u64,
    agent: &AgentId,
    method: &str,
) -> Result<Option<Approval>> {
    Ok(select(
        conn,
        "WHERE agent = ?1 AND method = ?2 AND state = 'allowed' AND expires_at > ?3
         ORDER BY id LIMIT 1",
        params![&agent[..], method, (now / 1000) as i64],
    )?
    .pop())
}

/// The end of it: its parameters go. `by`: who decided, if that is not known
/// yet. False: it was settled before, and nothing is told.
pub fn settle(
    conn: &Connection,
    now: u64,
    id: i64,
    state: State,
    outcome: Option<&str>,
    by: Option<&str>,
    tells: impl FnOnce(&Approval) -> Tells,
) -> Result<bool> {
    if !state.is_settled() {
        return Err(CoreError::Internal("an end that is none".into()));
    }
    let tx = conn.unchecked_transaction()?;
    let n = tx.execute(
        "UPDATE approvals SET state = ?2, outcome = ?3, decided_by = coalesce(decided_by, ?4),
                params = NULL, settled_at = ?5
         WHERE id = ?1 AND settled_at IS NULL",
        params![id, state.as_str(), outcome, by, (now / 1000) as i64],
    )?;
    if n == 0 {
        return Ok(false);
    }
    let a = one(&tx, id)?;
    tell(&tx, now, &a, tells(&a))?;
    tx.commit()?;
    Ok(true)
}

/// Forgets every call into a conversation that is deleted with all it holds,
/// also those that wait, in the transaction of the caller, who deletes its
/// events. How many.
pub fn forget(conn: &Connection, conversation: &[u8]) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM approvals WHERE conversation = ?1",
        [conversation],
    )?)
}

/// Forgets what became of those settled [`LIVES_S`] ago. How many.
pub fn forget_old(conn: &Connection, now: u64) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM approvals WHERE settled_at <= ?1",
        [(now / 1000) as i64 - LIVES_S as i64],
    )?)
}

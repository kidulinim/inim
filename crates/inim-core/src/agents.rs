//! Agents in the profile's database (ADR-015 §3, §4; migration 13): programs
//! with a token of their own, the rights each has, and what each made.
//!
//! The functions take the connection the core gives out: [`Core::for_owner`]
//! for the owner's commands, [`Core::for_agents`] for an agent's calls, which
//! are no activity. What a capability allows is not known here; the daemon
//! checks it.
//!
//! [`Core::for_owner`]: crate::Core::for_owner
//! [`Core::for_agents`]: crate::Core::for_agents

use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::secret::SecretString;
use crate::{CoreError, Result};

/// What every token starts with; secret scanners find it by that.
pub const TOKEN_PREFIX: &str = "inim-agent-v1.";
/// Domain of the stored hash.
const HASH_DOMAIN: &[u8] = b"INIM/agent-token/v1";

/// How long a token lives unless the owner says otherwise, and at most (s).
pub const DEFAULT_LIFE_S: u64 = 90 * 86_400;
pub const MAX_LIFE_S: u64 = 366 * 86_400;
/// Tokens that are not revoked.
pub const MAX_AGENTS: usize = 64;
/// Rights of one token that are not revoked.
pub const MAX_RIGHTS: usize = 256;
/// Longest name (characters).
pub const NAME_MAX: usize = 64;
/// Texts a minute: default and largest value.
pub const DEFAULT_SENDS_PER_MIN: u32 = 20;
pub const MAX_SENDS_PER_MIN: u32 = 600;

pub type AgentId = [u8; 8];

/// What a right is for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Scope {
    /// The capability has no scope.
    None,
    /// One conversation, by its group id.
    Conversation(Vec<u8>),
    /// Every conversation, those to come as well.
    All,
    /// Those that came of the agent itself, also in time to come
    /// ([`crate::origins`]; migration 19).
    Own,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRight {
    pub capability: String,
    pub scope: Scope,
    /// Whatever changes something waits for a yes (migration 18).
    pub ask: bool,
    /// Whose 1:1 conversation it is, for display.
    pub npub: Option<[u8; 32]>,
    /// `None`: as long as the token.
    pub expires_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Right {
    pub id: i64,
    pub capability: String,
    pub scope: Scope,
    pub ask: bool,
    pub npub: Option<[u8; 32]>,
    pub created_at: u64,
    pub expires_at: Option<u64>,
    pub revoked_at: Option<u64>,
}

impl Right {
    /// Whether it holds at `now`; the token has an end of its own.
    pub fn holds(&self, now: u64) -> bool {
        self.revoked_at.is_none() && self.expires_at.is_none_or(|t| now < t)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub id: AgentId,
    pub name: String,
    pub sends_per_min: u32,
    pub created_at: u64,
    pub expires_at: u64,
    pub revoked_at: Option<u64>,
    pub rights: Vec<Right>,
}

impl Agent {
    pub fn holds(&self, now: u64) -> bool {
        self.revoked_at.is_none() && now < self.expires_at
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAgent {
    pub name: String,
    pub sends_per_min: u32,
    pub expires_at: u64,
    pub rights: Vec<NewRight>,
}

/// What an agent made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Made {
    /// A one-time invitation, by its id.
    Invite,
    /// A request of mine on somebody's invitation, by its id and that npub.
    Request,
    /// A search, by its id.
    Search,
    /// A public link, by its id.
    Link,
}

impl Made {
    fn as_str(self) -> &'static str {
        match self {
            Made::Invite => "invite",
            Made::Request => "request",
            Made::Search => "search",
            Made::Link => "link",
        }
    }

    fn parse(s: &str) -> Result<Made> {
        Ok(match s {
            "invite" => Made::Invite,
            "request" => Made::Request,
            "search" => Made::Search,
            "link" => Made::Link,
            other => return Err(CoreError::Integrity(format!("agent_made kind {other:?}"))),
        })
    }
}

// ---- token -------------------------------------------------------------------

fn hash(id: &AgentId, secret: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(HASH_DOMAIN);
    h.update(id);
    h.update(secret);
    h.finalize().into()
}

fn hex_exact<const N: usize>(s: &str) -> Option<[u8; N]> {
    // one spelling only: lowercase
    if s.len() != 2 * N
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let mut out = [0u8; N];
    hex::decode_to_slice(s, &mut out).ok()?;
    Some(out)
}

/// Id and secret of a well-formed token.
fn parse_token(token: &str) -> Option<(AgentId, Zeroizing<[u8; 32]>)> {
    let (id, secret) = token.strip_prefix(TOKEN_PREFIX)?.split_once('.')?;
    Some((hex_exact(id)?, Zeroizing::new(hex_exact(secret)?)))
}

/// Whether `s` has the form of an agent's token (nothing else is checked).
pub fn is_token(s: &str) -> bool {
    parse_token(s).is_some()
}

/// Who holds `token`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenCheck {
    Good(AgentId),
    /// The id is known, the token is not good: `reason` is for the audit log,
    /// the caller hears the same in every case.
    Refused {
        id: AgentId,
        reason: &'static str,
    },
    Unknown,
}

/// Checks a token (ADR-015 §3). The secret is compared in constant time.
pub fn check(conn: &Connection, now: u64, token: &str) -> Result<TokenCheck> {
    let Some((id, secret)) = parse_token(token) else {
        return Ok(TokenCheck::Unknown);
    };
    let row: Option<(Vec<u8>, i64, Option<i64>)> = conn
        .query_row(
            "SELECT secret_hash, expires_at, revoked_at FROM agent_tokens WHERE id = ?1",
            params![&id[..]],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let got = hash(&id, &secret);
    let Some((stored, expires_at, revoked_at)) = row else {
        return Ok(TokenCheck::Unknown);
    };
    let refused = |reason| Ok(TokenCheck::Refused { id, reason });
    if !bool::from(got[..].ct_eq(&stored)) {
        return refused("secret");
    }
    if revoked_at.is_some() {
        return refused("revoked");
    }
    if now >= expires_at.max(0) as u64 {
        return refused("expired");
    }
    Ok(TokenCheck::Good(id))
}

// ---- making and changing -------------------------------------------------------

fn invalid(m: impl Into<String>) -> CoreError {
    CoreError::InvalidArgument(m.into())
}

/// The name as it is kept: trimmed, 1 … [`NAME_MAX`] characters, none a
/// control character.
pub fn check_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > NAME_MAX || n.chars().any(char::is_control) {
        return Err(invalid(format!(
            "an agent's name is 1 … {NAME_MAX} characters without control characters"
        )));
    }
    Ok(n.to_owned())
}

/// The end of a token or right that lives `ttl_s` from `now`.
pub fn end_after(now: u64, ttl_s: Option<u64>) -> Result<u64> {
    match ttl_s.unwrap_or(DEFAULT_LIFE_S) {
        t @ 1..=MAX_LIFE_S => Ok(now + t),
        _ => Err(invalid(format!(
            "ttl_s is 1 … {MAX_LIFE_S} seconds ({} days)",
            MAX_LIFE_S / 86_400
        ))),
    }
}

fn insert_right(conn: &Connection, now: u64, agent: &AgentId, r: &NewRight) -> Result<Right> {
    let (scope, conversation) = match &r.scope {
        Scope::None => (None, None),
        Scope::Conversation(g) => (Some("conversation"), Some(g.as_slice())),
        Scope::All => (Some("all"), None),
        Scope::Own => (Some("own"), None),
    };
    conn.execute(
        "INSERT INTO agent_permissions
           (agent, capability, scope, conversation, npub, created_at, expires_at, ask)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            &agent[..],
            r.capability,
            scope,
            conversation,
            r.npub.as_ref().map(|n| &n[..]),
            now as i64,
            r.expires_at.map(|t| t as i64),
            r.ask
        ],
    )?;
    Ok(Right {
        id: conn.last_insert_rowid(),
        capability: r.capability.clone(),
        scope: r.scope.clone(),
        ask: r.ask,
        npub: r.npub,
        created_at: now,
        expires_at: r.expires_at,
        revoked_at: None,
    })
}

/// Makes an agent with its rights, all or nothing. The token is in the
/// answer and nowhere else.
pub fn create(conn: &Connection, now: u64, a: &NewAgent) -> Result<(Agent, SecretString)> {
    let name = check_name(&a.name)?;
    if a.sends_per_min == 0 || a.sends_per_min > MAX_SENDS_PER_MIN {
        return Err(invalid(format!(
            "texts a minute are 1 … {MAX_SENDS_PER_MIN}"
        )));
    }
    if a.rights.len() > MAX_RIGHTS {
        return Err(CoreError::Refused("agent_rights_full"));
    }
    let mut id: AgentId = [0; 8];
    let mut secret = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut id).map_err(|e| CoreError::Internal(e.to_string()))?;
    getrandom::fill(secret.as_mut()).map_err(|e| CoreError::Internal(e.to_string()))?;
    let tx = conn.unchecked_transaction()?;
    let (live, taken): (i64, bool) = tx.query_row(
        "SELECT count(*), coalesce(max(name = ?1), 0) FROM agent_tokens WHERE revoked_at IS NULL",
        params![name],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if taken {
        return Err(CoreError::Refused("agent_name_taken"));
    }
    if live >= MAX_AGENTS as i64 {
        return Err(CoreError::Refused("agents_full"));
    }
    tx.execute(
        "INSERT INTO agent_tokens (id, name, secret_hash, sends_per_min, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            &id[..],
            name,
            &hash(&id, &secret)[..],
            a.sends_per_min,
            now as i64,
            a.expires_at as i64
        ],
    )?;
    let rights = a
        .rights
        .iter()
        .map(|r| insert_right(&tx, now, &id, r))
        .collect::<Result<Vec<_>>>()?;
    tx.commit()?;
    let hex_secret = Zeroizing::new(hex::encode(secret.as_ref()));
    let token = SecretString::new(format!(
        "{TOKEN_PREFIX}{}.{}",
        hex::encode(id),
        hex_secret.as_str()
    ));
    Ok((
        Agent {
            id,
            name,
            sends_per_min: a.sends_per_min,
            created_at: now,
            expires_at: a.expires_at,
            revoked_at: None,
            rights,
        },
        token,
    ))
}

/// The agent, unless it is unknown or revoked.
fn live(conn: &Connection, id: &AgentId) -> Result<()> {
    let revoked: Option<Option<i64>> = conn
        .query_row(
            "SELECT revoked_at FROM agent_tokens WHERE id = ?1",
            params![&id[..]],
            |r| r.get(0),
        )
        .optional()?;
    match revoked {
        None => Err(CoreError::Refused("no_such_agent")),
        Some(Some(_)) => Err(CoreError::Refused("agent_revoked")),
        Some(None) => Ok(()),
    }
}

pub fn grant(conn: &Connection, now: u64, id: &AgentId, r: &NewRight) -> Result<Right> {
    live(conn, id)?;
    let n: i64 = conn.query_row(
        "SELECT count(*) FROM agent_permissions WHERE agent = ?1 AND revoked_at IS NULL",
        params![&id[..]],
        |r| r.get(0),
    )?;
    if n >= MAX_RIGHTS as i64 {
        return Err(CoreError::Refused("agent_rights_full"));
    }
    insert_right(conn, now, id, r)
}

/// Revokes one right; an agent has no other's.
pub fn revoke_right(conn: &Connection, now: u64, id: &AgentId, right: i64) -> Result<()> {
    live(conn, id)?;
    let n = conn.execute(
        "UPDATE agent_permissions SET revoked_at = coalesce(revoked_at, ?3)
         WHERE id = ?1 AND agent = ?2",
        params![right, &id[..], now as i64],
    )?;
    if n == 0 {
        return Err(CoreError::Refused("no_such_right"));
    }
    Ok(())
}

/// Revokes the token for good.
pub fn revoke(conn: &Connection, now: u64, id: &AgentId) -> Result<()> {
    live(conn, id)?;
    conn.execute(
        "UPDATE agent_tokens SET revoked_at = ?2 WHERE id = ?1",
        params![&id[..], now as i64],
    )?;
    Ok(())
}

/// A new end; also of a token that has ended, not of a revoked one.
pub fn renew(conn: &Connection, id: &AgentId, expires_at: u64) -> Result<()> {
    live(conn, id)?;
    conn.execute(
        "UPDATE agent_tokens SET expires_at = ?2 WHERE id = ?1",
        params![&id[..], expires_at as i64],
    )?;
    Ok(())
}

// ---- reading ---------------------------------------------------------------------

pub(crate) fn id_of(v: Vec<u8>) -> Result<AgentId> {
    v.try_into()
        .map_err(|_| CoreError::Integrity("an agent's id".into()))
}

fn time(v: Option<i64>) -> Option<u64> {
    v.map(|t| t.max(0) as u64)
}

/// Every agent with its rights, the oldest first; `all`: the revoked ones
/// and the revoked rights too.
pub fn load(conn: &Connection, all: bool) -> Result<Vec<Agent>> {
    let mut st = conn.prepare(
        "SELECT id, name, sends_per_min, created_at, expires_at, revoked_at FROM agent_tokens
         WHERE ?1 OR revoked_at IS NULL ORDER BY created_at, rowid",
    )?;
    let mut rows = st.query([all])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(Agent {
            id: id_of(r.get(0)?)?,
            name: r.get(1)?,
            sends_per_min: r.get(2)?,
            created_at: r.get::<_, i64>(3)?.max(0) as u64,
            expires_at: r.get::<_, i64>(4)?.max(0) as u64,
            revoked_at: time(r.get(5)?),
            rights: Vec::new(),
        });
    }
    let mut st = conn.prepare(
        "SELECT agent, id, capability, scope, conversation, npub, created_at, expires_at,
                revoked_at, ask
         FROM agent_permissions WHERE ?1 OR revoked_at IS NULL ORDER BY id",
    )?;
    let mut rows = st.query([all])?;
    while let Some(r) = rows.next()? {
        let agent = id_of(r.get(0)?)?;
        let Some(a) = out.iter_mut().find(|a| a.id == agent) else {
            continue;
        };
        let conversation: Option<Vec<u8>> = r.get(4)?;
        let scope = match (r.get::<_, Option<String>>(3)?.as_deref(), conversation) {
            (None, None) => Scope::None,
            (Some("all"), None) => Scope::All,
            (Some("own"), None) => Scope::Own,
            (Some("conversation"), Some(g)) => Scope::Conversation(g),
            _ => return Err(CoreError::Integrity("the scope of a right".into())),
        };
        a.rights.push(Right {
            id: r.get(1)?,
            capability: r.get(2)?,
            scope,
            ask: r.get(9)?,
            npub: r
                .get::<_, Option<Vec<u8>>>(5)?
                .and_then(|v| v.try_into().ok()),
            created_at: r.get::<_, i64>(6)?.max(0) as u64,
            expires_at: time(r.get(7)?),
            revoked_at: time(r.get(8)?),
        });
    }
    Ok(out)
}

/// `agent` made `object`. The last one counts: a public link can be asked
/// again when a request to it has ended.
pub fn made(conn: &Connection, now: u64, agent: &AgentId, kind: Made, object: &[u8]) -> Result<()> {
    conn.execute(
        "INSERT INTO agent_made (kind, object, agent, at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (kind, object) DO UPDATE SET agent = excluded.agent, at = excluded.at",
        params![kind.as_str(), object, &agent[..], now as i64],
    )?;
    Ok(())
}

/// `object` is the owner's now.
pub fn forget_made(conn: &Connection, kind: Made, object: &[u8]) -> Result<()> {
    conn.execute(
        "DELETE FROM agent_made WHERE kind = ?1 AND object = ?2",
        params![kind.as_str(), object],
    )?;
    Ok(())
}

/// The setting of the profile that lets agents make invitations that accept
/// whoever uses them (spec §10.5): off until the owner turns it on.
const AUTO_ACCEPT: &str = "agents.auto_accept";

pub fn auto_accept(conn: &Connection) -> Result<bool> {
    Ok(setting(conn, AUTO_ACCEPT)?.as_deref() == Some("true"))
}

pub fn set_auto_accept(conn: &Connection, now: u64, on: bool) -> Result<()> {
    set(conn, now, AUTO_ACCEPT, if on { "true" } else { "false" })
}

/// When agents changed transit without a question, the last times, in Unix
/// seconds.
const TRANSIT_TIMES: &str = "agents.transit_times";
/// So often all of them together may within a day. Whoever sees a router switch
/// at his bidding a few times knows it among all others.
pub const TRANSIT_A_DAY: usize = 4;
const DAY_S: u64 = 86_400;

/// The times of the last day; one that lies ahead, since the clock was put
/// back, counts too.
fn transit_times(conn: &Connection, now: u64) -> Result<Vec<u64>> {
    let kept = setting(conn, TRANSIT_TIMES)?;
    let times: Vec<u64> = kept
        .map_or(Ok(Vec::new()), |t| serde_json::from_str(&t))
        .map_err(|e| CoreError::Integrity(format!("{TRANSIT_TIMES}: {e}")))?;
    Ok(times
        .into_iter()
        .filter(|t| t.saturating_add(DAY_S) > now)
        .collect())
}

/// Whether agents have changed transit as often as they may without a question.
pub fn transit_is_used_up(conn: &Connection, now: u64) -> Result<bool> {
    Ok(transit_times(conn, now)?.len() >= TRANSIT_A_DAY)
}

/// They are about to change it once more.
pub fn note_transit(conn: &Connection, now: u64) -> Result<()> {
    let mut times = transit_times(conn, now)?;
    times.push(now);
    set(
        conn,
        now,
        TRANSIT_TIMES,
        &serde_json::json!(times).to_string(),
    )
}

fn setting(conn: &Connection, key: &str) -> Result<Option<String>> {
    let v = conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
        r.get(0)
    });
    Ok(v.optional()?)
}

fn set(conn: &Connection, now: u64, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, value, now as i64],
    )?;
    Ok(())
}

/// What agents made, and who.
pub fn all_made(conn: &Connection) -> Result<Vec<(Made, Vec<u8>, AgentId)>> {
    let mut st = conn.prepare("SELECT kind, object, agent FROM agent_made")?;
    let mut rows = st.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push((
            Made::parse(&r.get::<_, String>(0)?)?,
            r.get(1)?,
            id_of(r.get(2)?)?,
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_has_one_spelling() {
        let id = "0123456789abcdef";
        let secret = "ab".repeat(32);
        assert!(is_token(&format!("{TOKEN_PREFIX}{id}.{secret}")));
        for bad in [
            String::new(),
            secret.clone(),
            format!("{TOKEN_PREFIX}{id}"),
            format!("{TOKEN_PREFIX}{id}.{}", &secret[2..]),
            format!("{TOKEN_PREFIX}{id}.{secret}00"),
            format!("{TOKEN_PREFIX}{}.{secret}", &id[2..]),
            format!("{TOKEN_PREFIX}{}.{secret}", id.to_uppercase()),
            format!("{TOKEN_PREFIX}{id}.{}", "zz".repeat(32)),
            format!("inim-agent-v2.{id}.{secret}"),
            format!("{TOKEN_PREFIX}{id}.{secret}\n"),
        ] {
            assert!(!is_token(&bad), "{bad:?}");
        }
    }

    #[test]
    fn lives_and_names() {
        assert_eq!(end_after(10, None).expect("default"), 10 + DEFAULT_LIFE_S);
        assert_eq!(end_after(10, Some(1)).expect("shortest"), 11);
        assert_eq!(
            end_after(10, Some(MAX_LIFE_S)).expect("longest"),
            10 + MAX_LIFE_S
        );
        assert!(end_after(10, Some(0)).is_err());
        assert!(end_after(10, Some(MAX_LIFE_S + 1)).is_err());
        assert_eq!(check_name("  helper ").expect("name"), "helper");
        assert!(check_name(&"x".repeat(NAME_MAX)).is_ok());
        assert!(check_name(&"ж".repeat(NAME_MAX)).is_ok());
        for bad in ["", "  ", "a\nb", "a\u{7f}b", &"x".repeat(NAME_MAX + 1)] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }
}

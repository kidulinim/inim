//! Of whom a contact's conversation came (ADR-015 §4, the scope *own*;
//! migration 19).
//!
//! It is an agent's own if what made it was that agent's doing and nobody
//! else's: the agent looked for the person, had asked them, or they came by
//! its invitation or link, and meanwhile no other way to that person was open,
//! neither the owner's nor another agent's. Every other one is the owner's.
//! Who said yes does not matter.
//!
//! Afterwards nobody can tell. The node lets somebody in who waits when I ask
//! for them, by whatever way they wait; of two enrollments that cross it rolls
//! one back; and what is left it forgets when the two have met. So it is
//! written down as it happens (`agent_asked`): when somebody here asks for a
//! person, before the node is ([`asks`]), and after the steps of the node
//! ([`settle`]). What is not written down is the owner's, so that a crash at
//! the wrong moment errs on that side.

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::agents::{AgentId, id_of};
use crate::approvals::Tells;
use crate::{CoreError, Result, events};

type Npub = [u8; 32];

/// A conversation that came of an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Own {
    pub agent: AgentId,
    pub group: Vec<u8>,
    pub npub: Npub,
    /// The enrollment that made it.
    pub invite_id: Option<[u8; 16]>,
}

/// How an agent came to have something under way with a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// It looks for them.
    Search,
    /// It uses an invitation or a link of theirs.
    Request,
}

/// Something under way between an agent and a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnderWay {
    pub agent: AgentId,
    /// The invitation's id; a search is an invitation for one person.
    pub id: [u8; 16],
    pub npub: Npub,
}

/// What [`settle`] has found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Settled {
    /// The new conversations that are an agent's own.
    pub own: Vec<Own>,
    /// Whether an agent was told that one is not.
    pub told: bool,
}

fn exact<const N: usize>(v: Vec<u8>) -> Result<[u8; N]> {
    v.try_into()
        .map_err(|_| CoreError::Integrity("the origin of a conversation".into()))
}

fn there_is(conn: &Connection, sql: &str, p: impl rusqlite::Params) -> Result<bool> {
    Ok(conn.query_row(&format!("SELECT EXISTS ({sql})"), p, |r| r.get(0))?)
}

// ---- what is under way -----------------------------------------------------------

/// The requests that came to my invitations and links; `open`: there is no
/// conversation yet.
const CAME: &str = "SELECT id, claimant AS npub, received_at, updated_at,
            state IN ('pending', 'accepted', 'delivered') AS open FROM invite_claim
     UNION ALL
     SELECT link_id, requester, received_at, updated_at,
            state IN ('pending', 'accepted', 'delivered') FROM link_request";

/// The ways to the person `npub` that are not the agent `agent`'s and are open,
/// or have been since `at`: names of columns, or parameters. Of two that cross
/// one reads `failed` a moment later, a request in my box `used`, a search
/// `found`: so of what came or ended since then the state does not matter.
fn others_ways(npub: &str, agent: &str, at: &str) -> String {
    format!(
        "SELECT 1 FROM (
             SELECT id, npub, open OR max(received_at, updated_at) >= {at} AS counts FROM ({CAME})
             UNION ALL
             SELECT id, npub, 1 FROM asked_again WHERE id IS NOT NULL
           ) w
           WHERE w.npub = {npub} AND w.counts
             AND NOT EXISTS (SELECT 1 FROM agent_made m
                             WHERE m.kind IN ('invite', 'link', 'search') AND m.object = w.id
                               AND m.agent = {agent})
         UNION ALL
         SELECT 1 FROM box_request b
           WHERE b.npub = {npub} AND (b.state = 'pending' OR b.received_at >= {at})
         UNION ALL
         SELECT 1 FROM box_search s
           WHERE s.npub = {npub} AND (s.state = 'open' OR max(s.created_at, s.updated_at) >= {at})
             AND NOT EXISTS (SELECT 1 FROM agent_made m
                             WHERE m.kind = 'search' AND m.object = s.id AND m.agent = {agent})
         UNION ALL
         SELECT 1 FROM invite_in i
           WHERE i.inviter = {npub}
             AND (i.state IN ('requested', 'acknowledged', 'accepted')
                  OR max(i.created_at, i.updated_at) >= {at})
             AND NOT EXISTS (SELECT 1 FROM agent_made m
                             WHERE m.kind = 'request' AND substr(m.object, 1, 16) = i.id
                               AND substr(m.object, 17) = i.inviter AND m.agent = {agent})
         UNION ALL
         SELECT 1 FROM agent_asked o WHERE o.npub = {npub} AND o.agent <> {agent}"
    )
}

fn others_way(conn: &Connection, npub: &Npub, agent: &AgentId, since: i64) -> Result<bool> {
    let p = params![&npub[..], &agent[..], since];
    there_is(conn, &others_ways("?1", "?2", "?3"), p)
}

/// Who has come by an agent's invitation or link and is not written down yet;
/// also when the conversation is there already, but nobody has asked whose.
fn new_comers() -> String {
    format!(
        "SELECT m.agent, c.id, c.npub, c.received_at FROM ({CAME}) c
         JOIN agent_made m ON m.kind IN ('invite', 'link') AND m.object = c.id
         WHERE NOT EXISTS (SELECT 1 FROM agent_asked a
                           WHERE a.kind = 'claim' AND a.id = c.id AND a.npub = c.npub)
           AND (c.open OR EXISTS (
                SELECT 1 FROM peer_lane p JOIN conversation n ON n.npub = p.npub AND n.former = 0
                WHERE p.npub = c.npub AND p.invite_id = c.id AND p.inviter <> p.npub
                  AND NOT EXISTS (SELECT 1 FROM conversation_origin o
                                  WHERE o.group_id = n.group_id)))"
    )
}

/// Agent, id and npub, in this order.
fn under_way(r: &Row<'_>) -> Result<UnderWay> {
    Ok(UnderWay {
        agent: id_of(r.get(0)?)?,
        id: exact(r.get(1)?)?,
        npub: exact(r.get(2)?)?,
    })
}

/// Brings `agent_asked` up to date with what the node has; in a transaction.
fn look(tx: &Connection) -> Result<()> {
    tx.execute(
        &format!(
            "INSERT INTO agent_asked (agent, id, npub, at, kind, shared)
             SELECT n.*, 'claim', 0 FROM ({}) n",
            new_comers()
        ),
        [],
    )?;
    // what was an agent's alone, and is not any more
    let ways = others_ways("agent_asked.npub", "agent_asked.agent", "agent_asked.at");
    tx.execute(
        &format!("UPDATE agent_asked SET shared = 1 WHERE shared = 0 AND EXISTS ({ways})"),
        [],
    )?;
    Ok(())
}

/// Somebody here asks for `npub`, by a search or by an invitation of theirs:
/// the agent `by`, or the owner. Called **before** the node is, for a person who
/// waits is let in at once and may leave no trace of it. Whether what is under
/// way with that person is no agent's alone, by this or by what there was: then
/// so is what `by` begins now ([`begun`]). `now` in seconds.
pub fn asks(conn: &Connection, now: u64, by: Option<&AgentId>, npub: &Npub) -> Result<bool> {
    let tx = conn.unchecked_transaction()?;
    look(&tx)?;
    let shared = match by {
        None => true,
        // asked once more, it is still what it was
        Some(a) => {
            others_way(&tx, npub, a, now as i64)?
                || there_is(
                    &tx,
                    "SELECT 1 FROM agent_asked WHERE npub = ?1 AND agent = ?2 AND shared = 1",
                    params![&npub[..], &a[..]],
                )?
        }
    };
    if shared {
        tx.execute(
            "UPDATE agent_asked SET shared = 1 WHERE npub = ?1",
            [&npub[..]],
        )?;
    }
    tx.commit()?;
    Ok(shared)
}

/// The node has taken it: what `a` says is under way, since `now` (seconds).
pub fn begun(conn: &Connection, now: u64, kind: Asked, a: &UnderWay, shared: bool) -> Result<()> {
    conn.execute(
        "INSERT INTO agent_asked (kind, id, npub, agent, at, shared)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (kind, id, npub) DO UPDATE SET agent = excluded.agent,
                                                    shared = max(shared, excluded.shared)",
        params![
            match kind {
                Asked::Search => "search",
                Asked::Request => "request",
            },
            &a.id[..],
            &a.npub[..],
            &a.agent[..],
            now as i64,
            shared
        ],
    )?;
    Ok(())
}

/// Whether something of these ids is under way: nobody can say yet whose the
/// conversation will be.
pub fn is_under_way(conn: &Connection, id: &[u8; 16], npub: &Npub) -> Result<bool> {
    there_is(
        conn,
        "SELECT 1 FROM agent_asked WHERE id = ?1 AND npub = ?2",
        params![&id[..], &npub[..]],
    )
}

/// Drops what has come to nothing. Not what has made a contact: until there is
/// the conversation it says whose that will be. Between the steps of the node,
/// for in the middle of one a contact may be missing.
pub fn clean(conn: &Connection) -> Result<()> {
    if !any_under_way(conn)? {
        return Ok(());
    }
    let over = format!(
        "FROM agent_asked
         WHERE NOT EXISTS (SELECT 1 FROM peer_lane p WHERE p.npub = agent_asked.npub)
           AND NOT EXISTS (SELECT 1 FROM ({CAME}) c
                           WHERE c.id = agent_asked.id AND c.npub = agent_asked.npub AND c.open
                             AND agent_asked.kind <> 'request')
           AND NOT EXISTS (SELECT 1 FROM box_search s
                           WHERE agent_asked.kind = 'search' AND s.id = agent_asked.id
                             AND s.state = 'open')
           AND NOT EXISTS (SELECT 1 FROM invite_in i
                           WHERE agent_asked.kind = 'request' AND i.id = agent_asked.id
                             AND i.inviter = agent_asked.npub
                             AND i.state IN ('requested', 'acknowledged', 'accepted'))"
    );
    if there_is(conn, &format!("SELECT 1 {over}"), [])? {
        conn.execute(&format!("DELETE {over}"), [])?;
    }
    Ok(())
}

// ---- whose a conversation is -------------------------------------------------------

/// The agent whose doing alone the contact `npub` is, as it is written down.
pub fn doing(conn: &Connection, npub: &Npub) -> Result<Option<AgentId>> {
    let v: Option<Vec<u8>> = conn
        .query_row(
            "SELECT a.agent FROM peer_lane p
             JOIN agent_asked a ON a.npub = p.npub AND a.id = p.invite_id
                               AND (a.kind = 'request') = (p.inviter = p.npub)
             WHERE p.npub = ?1 AND a.shared = 0
               AND NOT EXISTS (SELECT 1 FROM owners_contact o WHERE o.npub = p.npub)",
            [&npub[..]],
            |r| r.get(0),
        )
        .optional()?;
    v.map(id_of).transpose()
}

const UNDECIDED: &str = "SELECT c.group_id, c.npub, c.former, p.npub IS NOT NULL, p.invite_id
     FROM conversation c LEFT JOIN peer_lane p ON p.npub = c.npub
     WHERE NOT EXISTS (SELECT 1 FROM conversation_origin o WHERE o.group_id = c.group_id)";

/// A conversation nobody has asked about yet.
struct New {
    group: Vec<u8>,
    npub: Npub,
    /// It was closed before anybody asked.
    former: bool,
    /// The person is a contact, by this enrollment. Somebody met in a group
    /// has none.
    contact: bool,
    invite_id: Option<[u8; 16]>,
}

/// Of one person the former ones first.
fn undecided(conn: &Connection) -> Result<Vec<New>> {
    let mut st = conn.prepare(&format!("{UNDECIDED} ORDER BY c.former DESC, c.since"))?;
    let mut rows = st.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let id: Option<Vec<u8>> = r.get(4)?;
        out.push(New {
            group: r.get(0)?,
            npub: exact(r.get(1)?)?,
            former: r.get(2)?,
            contact: r.get(3)?,
            invite_id: id.map(exact).transpose()?,
        });
    }
    Ok(out)
}

/// Contacts met in a group: they are the owner's from the beginning, and what
/// an agent had begun with them is over.
const MET_IN_A_GROUP: &str = "SELECT p.npub FROM peer_lane p WHERE p.invite_id IS NULL
       AND (NOT EXISTS (SELECT 1 FROM owners_contact o WHERE o.npub = p.npub)
            OR EXISTS (SELECT 1 FROM agent_asked a WHERE a.npub = p.npub))";

fn met_in_a_group(conn: &Connection) -> Result<Vec<Npub>> {
    let mut st = conn.prepare(MET_IN_A_GROUP)?;
    let mut rows = st.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(exact(r.get(0)?)?);
    }
    Ok(out)
}

/// `npub` is a contact, and whose is written down: what was under way with them
/// is over. An agent whose own they are not is told so.
fn over(
    tx: &Connection,
    now: u64,
    npub: &Npub,
    (agent, group): (Option<AgentId>, Option<&[u8]>),
    tells: &impl Fn(&UnderWay) -> Tells,
) -> Result<bool> {
    let mut told = false;
    let mut st = tx.prepare("SELECT agent, id, npub FROM agent_asked WHERE npub = ?1")?;
    let mut rows = st.query([&npub[..]])?;
    while let Some(r) = rows.next()? {
        let a = under_way(r)?;
        if agent != Some(a.agent) {
            let (kind, body) = tells(&a);
            events::write_about(tx, now, group, (kind, &body))?;
            told = true;
        }
    }
    tx.execute("DELETE FROM agent_asked WHERE npub = ?1", [&npub[..]])?;
    Ok(told)
}

/// Writes down whose the new conversation is.
fn decide(
    tx: &Connection,
    now: u64,
    n: New,
    tells: &impl Fn(&UnderWay) -> Tells,
    out: &mut Settled,
) -> Result<()> {
    // the lane, and what is under way, are about the conversation there is now
    let agent = if n.former { None } else { doing(tx, &n.npub)? };
    let invite_id = n.invite_id.filter(|_| !n.former);
    tx.execute(
        "INSERT INTO conversation_origin (group_id, agent, npub, invite_id, at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            n.group,
            agent.as_ref().map(|a| &a[..]),
            &n.npub[..],
            invite_id.as_ref().map(|i| &i[..]),
            (now / 1000) as i64
        ],
    )?;
    if n.former || !n.contact {
        return Ok(());
    }
    if agent.is_none() {
        owners(tx, &n.npub)?;
    }
    out.told |= over(tx, now, &n.npub, (agent, Some(&n.group)), tells)?;
    if let Some(agent) = agent {
        out.own.push(Own {
            agent,
            group: n.group,
            npub: n.npub,
            invite_id,
        });
    }
    Ok(())
}

fn owners(tx: &Connection, npub: &Npub) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO owners_contact (npub) VALUES (?1)",
        [&npub[..]],
    )?;
    Ok(())
}

/// Whether anything is under way at all.
fn any_under_way(conn: &Connection) -> Result<bool> {
    there_is(conn, "SELECT 1 FROM agent_asked", [])
}

/// Whether [`settle`] has something to write down. Mostly it has not, and then
/// nothing is written and no lock taken.
fn anything_new(conn: &Connection) -> Result<bool> {
    let mut sql = format!(
        "SELECT 1 FROM ({}) UNION ALL SELECT 1 FROM ({UNDECIDED})
         UNION ALL SELECT 1 FROM ({MET_IN_A_GROUP})",
        new_comers()
    );
    if any_under_way(conn)? {
        let ways = others_ways("a.npub", "a.agent", "a.at");
        sql += &format!(
            " UNION ALL SELECT 1 FROM agent_asked a WHERE a.shared = 0 AND EXISTS ({ways})"
        );
    }
    there_is(conn, &sql, [])
}

/// Looks at what the node has done: who has come by an agent's way, whose way
/// was open besides, and of whom the conversations came that are new; `now` in
/// Unix ms. `tells`: the event for an agent whose person has become a contact
/// that is not its own.
pub fn settle(conn: &Connection, now: u64, tells: impl Fn(&UnderWay) -> Tells) -> Result<Settled> {
    let mut out = Settled::default();
    if !anything_new(conn)? {
        return Ok(out);
    }
    let tx = conn.unchecked_transaction()?;
    look(&tx)?;
    for npub in met_in_a_group(&tx)? {
        owners(&tx, &npub)?;
        out.told |= over(&tx, now, &npub, (None, None), &tells)?;
    }
    for n in undecided(&tx)? {
        decide(&tx, now, n, &tells, &mut out)?;
    }
    tx.commit()?;
    Ok(out)
}

/// The conversations that came of agents.
pub fn all(conn: &Connection) -> Result<Vec<Own>> {
    let mut st = conn.prepare(
        "SELECT agent, group_id, npub, invite_id FROM conversation_origin WHERE agent IS NOT NULL",
    )?;
    let mut rows = st.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(Own {
            agent: id_of(r.get(0)?)?,
            group: r.get(1)?,
            npub: exact(r.get(2)?)?,
            invite_id: r.get::<_, Option<Vec<u8>>>(3)?.map(exact).transpose()?,
        });
    }
    Ok(out)
}

/// The owner has removed the contact: whose their next conversation is, is
/// decided by who brings them then.
pub fn removed(conn: &Connection, npub: &Npub) -> Result<()> {
    conn.execute("DELETE FROM owners_contact WHERE npub = ?1", [&npub[..]])?;
    Ok(())
}

/// Forgets a conversation that is deleted with all it holds, in the
/// transaction of the caller, who deletes the rest.
pub fn forget(conn: &Connection, group: &[u8]) -> Result<()> {
    conn.execute(
        "DELETE FROM conversation_origin WHERE group_id = ?1",
        [group],
    )?;
    Ok(())
}

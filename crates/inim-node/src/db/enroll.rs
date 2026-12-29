//! Migration 0004 (Phase 4 WP4 patch B1): local Destinations, contacts'
//! lanes and credentials, one-time invitations on both sides (ADR-025
//! "Persistence", ADR-005 "State machines"). Every write that changes what
//! the transport must apply goes through [`Db::tx`] together with the
//! version it bumps.

use inim_transport_api::{DestKeys, ENC_TYPE_X25519, LocalId, Role, SecretEncKey, Version};
use rusqlite::{Connection, OptionalExtension, params};
use zeroize::Zeroizing;

use super::{Db, arr32};
use crate::{Dest, NodeError, Npub, Result};

fn arr16(v: Vec<u8>) -> rusqlite::Result<[u8; 16]> {
    v.try_into().map_err(|_| {
        rusqlite::Error::InvalidColumnType(0, "16 bytes".into(), rusqlite::types::Type::Blob)
    })
}

fn opt16(v: Option<Vec<u8>>) -> rusqlite::Result<Option<[u8; 16]>> {
    v.map(arr16).transpose()
}

fn opt32(v: Option<Vec<u8>>) -> rusqlite::Result<Option<[u8; 32]>> {
    v.map(arr32).transpose()
}

/// One local Destination (`local_dest`).
#[derive(Clone)]
pub struct LocalDestRow {
    pub id: LocalId,
    pub role: Role,
    pub keys: DestKeys,
    pub hash: Dest,
    pub clients_version: Version,
    pub allowlist_version: Version,
    pub close_at: Option<u64>,
}

impl std::fmt::Debug for LocalDestRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "LocalDestRow {{ id: {}, role: {:?}, clients v{}, allowlist v{} }}",
            self.id, self.role, self.clients_version, self.allowlist_version
        )
    }
}

/// A contact's lane and keys (`peer_lane`).
#[derive(Clone)]
pub struct PeerLaneRow {
    pub npub: Npub,
    pub local_id: LocalId,
    pub card: Vec<u8>,
    pub client_key: [u8; 32],
    pub credential: Zeroizing<[u8; 32]>,
    pub bootstrap_until: Option<u64>,
    pub invite_id: Option<[u8; 16]>,
    pub inviter: Option<Npub>,
}

impl std::fmt::Debug for PeerLaneRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PeerLaneRow {{ local_id: {} }}", self.local_id)
    }
}

/// One of my one-time invitations (`invite_out`).
#[derive(Debug, Clone)]
pub struct InviteOutRow {
    pub id: [u8; 16],
    pub local_id: Option<LocalId>,
    pub ik_pub: [u8; 32],
    pub invitation: Option<Vec<u8>>,
    pub auto_accept: bool,
    pub expires_at: u64,
    pub state: String,
    pub consumed_by: Option<Npub>,
    pub settled_at: Option<u64>,
    /// When its inviter revoked it (migration 0009, patch D3); its `state`
    /// is then `expired`.
    pub revoked_at: Option<u64>,
    /// The person I look for with it (migration 0010, patch D10): it lies in
    /// that person's box, is no invitation to hand out, and nobody else may
    /// use it.
    pub sought: Option<Npub>,
}

/// A request for one of my one-time invitations (`invite_claim`) or, with
/// `link`, for one of my public links (`link_request`; `id` is the link id,
/// `claimant` the requester, state `pending` = queued).
#[derive(Debug, Clone)]
pub struct ClaimRow {
    pub link: bool,
    pub id: [u8; 16],
    pub claimant: Npub,
    pub request: Vec<u8>,
    pub state: String,
    pub response: Option<Vec<u8>>,
    pub resp_frame: Option<[u8; 16]>,
    pub lane_id: Option<LocalId>,
    pub wait_version: Option<Version>,
    pub group_id: Option<Vec<u8>>,
    pub received_at: u64,
}

/// An invitation I used (`invite_in`).
#[derive(Clone)]
pub struct InviteInRow {
    pub id: [u8; 16],
    pub inviter: Npub,
    pub invitation: Vec<u8>,
    pub local_id: LocalId,
    pub kab_pub: [u8; 32],
    pub kba_priv: Zeroizing<[u8; 32]>,
    pub kp_ref: [u8; 32],
    pub kp: Vec<u8>,
    pub request: Vec<u8>,
    pub req_frame: [u8; 16],
    pub state: String,
    pub until: u64,
    pub enroll_open: bool,
    pub updated_at: u64,
    /// The inviter was a contact, and I agreed that this may take the place
    /// of that (Phase 5 patch P5.5).
    pub again: bool,
}

impl std::fmt::Debug for InviteInRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "InviteInRow {{ local_id: {}, state: {} }}",
            self.local_id, self.state
        )
    }
}

fn role_of(role: &str, lane: Option<i64>, link: Option<Vec<u8>>) -> rusqlite::Result<Role> {
    match (role, lane, link) {
        ("lane", Some(n), None) => Ok(Role::Lane { n: n as u8 }),
        ("enrollment", None, None) => Ok(Role::Enrollment),
        ("link", None, Some(l)) => Ok(Role::Link { link_id: arr16(l)? }),
        _ => Err(rusqlite::Error::InvalidColumnType(
            1,
            "role".into(),
            rusqlite::types::Type::Text,
        )),
    }
}

/// Both tables of requests, the second with a flag.
const CLAIMS_UNION: &str = "SELECT id, claimant, request, state, response, resp_frame, lane_id, \
     wait_version, group_id, received_at, 0 AS link FROM invite_claim \
     UNION ALL SELECT link_id, requester, request, state, response, resp_frame, lane_id, \
     wait_version, group_id, received_at, 1 AS link FROM link_request";

/// The table, id column and claimant column of a request.
fn claim_table(link: bool) -> (&'static str, &'static str, &'static str) {
    if link {
        ("link_request", "link_id", "requester")
    } else {
        ("invite_claim", "id", "claimant")
    }
}

fn claim_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ClaimRow> {
    Ok(ClaimRow {
        link: r.get::<_, i64>(10)? != 0,
        id: arr16(r.get(0)?)?,
        claimant: arr32(r.get(1)?)?,
        request: r.get(2)?,
        state: r.get(3)?,
        response: r.get(4)?,
        resp_frame: opt16(r.get(5)?)?,
        lane_id: r.get::<_, Option<i64>>(6)?.map(|v| v as LocalId),
        wait_version: r.get::<_, Option<i64>>(7)?.map(|v| v as u64),
        group_id: r.get(8)?,
        received_at: r.get::<_, i64>(9)? as u64,
    })
}

const IN_COLS: &str = "id, inviter, invitation, local_id, kab_pub, kba_priv, kp_ref, kp, request, \
     req_frame, state, until, enroll_open, updated_at, again";

fn in_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<InviteInRow> {
    Ok(InviteInRow {
        id: arr16(r.get(0)?)?,
        inviter: arr32(r.get(1)?)?,
        invitation: r.get(2)?,
        local_id: r.get::<_, i64>(3)? as LocalId,
        kab_pub: arr32(r.get(4)?)?,
        kba_priv: Zeroizing::new(arr32(r.get(5)?)?),
        kp_ref: arr32(r.get(6)?)?,
        kp: r.get(7)?,
        request: r.get(8)?,
        req_frame: arr16(r.get(9)?)?,
        state: r.get(10)?,
        until: r.get::<_, i64>(11)? as u64,
        enroll_open: r.get::<_, i64>(12)? != 0,
        updated_at: r.get::<_, i64>(13)? as u64,
        again: r.get(14)?,
    })
}

const OUT_COLS: &str = "id, local_id, ik_pub, invitation, policy, expires_at, state, consumed_by, \
     settled_at, (SELECT revoked_at FROM invite_revoked v WHERE v.id = invite_out.id), \
     (SELECT npub FROM box_search b WHERE b.id = invite_out.id)";

fn out_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<InviteOutRow> {
    Ok(InviteOutRow {
        id: arr16(r.get(0)?)?,
        local_id: r.get::<_, Option<i64>>(1)?.map(|v| v as LocalId),
        ik_pub: arr32(r.get(2)?)?,
        invitation: r.get(3)?,
        auto_accept: r.get::<_, String>(4)? == "auto_accept",
        expires_at: r.get::<_, i64>(5)? as u64,
        state: r.get(6)?,
        consumed_by: opt32(r.get(7)?)?,
        settled_at: r.get::<_, Option<i64>>(8)?.map(|v| v as u64),
        revoked_at: r.get::<_, Option<i64>>(9)?.map(|v| v as u64),
        sought: opt32(r.get(10)?)?,
    })
}

impl Db {
    /// Runs `f` in one transaction (ADR-025 decision 1: a key and the state
    /// that needs it are written together).
    pub(crate) fn tx<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let tx = self.c().unchecked_transaction()?;
        let v = f(&tx)?;
        tx.commit()?;
        Ok(v)
    }

    // ---- local_dest ----

    pub fn local_dests(&self) -> Result<Vec<LocalDestRow>> {
        let mut st = self.c().prepare(
            "SELECT id, role, lane, link_id, seed, crypto, padding, ls_key, dest_hash,
                    clients_version, allowlist_version, close_at
             FROM local_dest ORDER BY id",
        )?;
        let rows = st.query_map([], |r| {
            Ok(LocalDestRow {
                id: r.get::<_, i64>(0)? as LocalId,
                role: role_of(&r.get::<_, String>(1)?, r.get(2)?, r.get(3)?)?,
                keys: DestKeys {
                    seed: Zeroizing::new(arr32(r.get(4)?)?),
                    crypto: Zeroizing::new(arr32(r.get(5)?)?),
                    padding: arr32(r.get(6)?)?,
                    ls_keys: vec![SecretEncKey {
                        enc_type: ENC_TYPE_X25519,
                        key: Zeroizing::new(arr32(r.get(7)?)?),
                    }],
                },
                hash: arr32(r.get(8)?)?,
                clients_version: r.get::<_, i64>(9)? as u64,
                allowlist_version: r.get::<_, i64>(10)? as u64,
                close_at: r.get::<_, Option<i64>>(11)?.map(|v| v as u64),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// A new local Destination with versions 1 (empty lists).
    pub(crate) fn insert_local_dest(
        c: &Connection,
        role: Role,
        keys: &DestKeys,
        hash: &Dest,
        now_secs: u64,
    ) -> Result<LocalId> {
        let (role_s, lane, link): (&str, Option<i64>, Option<Vec<u8>>) = match role {
            Role::Lane { n } => ("lane", Some(i64::from(n)), None),
            Role::Enrollment => ("enrollment", None, None),
            Role::Link { link_id } => ("link", None, Some(link_id.to_vec())),
        };
        let ls = keys.x25519_ls_key().ok_or(NodeError::Refused("ls_key"))?;
        c.execute(
            "INSERT INTO local_dest (role, lane, link_id, seed, crypto, padding, ls_key, dest_hash,
                 clients_version, allowlist_version, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, 1, ?9)",
            params![
                role_s,
                lane,
                link,
                &keys.seed[..],
                &keys.crypto[..],
                &keys.padding[..],
                &ls[..],
                &hash[..],
                now_secs as i64
            ],
        )?;
        Ok(c.last_insert_rowid() as LocalId)
    }

    /// The imported invitations of a lane that are settled (history): they
    /// go with the lane when it is retired (ADR-023 item 6).
    pub(crate) fn delete_settled_invite_ins(c: &Connection, lane: LocalId) -> Result<()> {
        c.execute(
            "DELETE FROM invite_in WHERE local_id = ?1 \
             AND state NOT IN ('requested', 'acknowledged', 'accepted')",
            params![lane],
        )?;
        Ok(())
    }

    pub(crate) fn delete_local_dest(c: &Connection, id: LocalId) -> Result<()> {
        c.execute("DELETE FROM local_dest WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub(crate) fn bump_clients(c: &Connection, id: LocalId) -> Result<()> {
        c.execute(
            "UPDATE local_dest SET clients_version = clients_version + 1 WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub(crate) fn bump_allowlist(c: &Connection, id: LocalId) -> Result<()> {
        c.execute(
            "UPDATE local_dest SET allowlist_version = allowlist_version + 1 WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub(crate) fn set_close_at(c: &Connection, id: LocalId, at: Option<u64>) -> Result<()> {
        c.execute(
            "UPDATE local_dest SET close_at = ?2 WHERE id = ?1",
            params![id, at.map(|v| v as i64)],
        )?;
        Ok(())
    }

    // ---- peer_lane ----

    pub fn peer_lanes(&self) -> Result<Vec<PeerLaneRow>> {
        let mut st = self.c().prepare(
            "SELECT npub, local_id, card, client_key, credential, bootstrap_until, invite_id,
                    inviter
             FROM peer_lane ORDER BY npub",
        )?;
        let rows = st.query_map([], |r| {
            Ok(PeerLaneRow {
                npub: arr32(r.get(0)?)?,
                local_id: r.get::<_, i64>(1)? as LocalId,
                card: r.get(2)?,
                client_key: arr32(r.get(3)?)?,
                credential: Zeroizing::new(arr32(r.get(4)?)?),
                bootstrap_until: r.get::<_, Option<i64>>(5)?.map(|v| v as u64),
                invite_id: opt16(r.get(6)?)?,
                inviter: opt32(r.get(7)?)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Places a contact: `peer_auth` (active, the lane's hash) and its
    /// `peer_lane` row.
    pub(crate) fn insert_contact(
        c: &Connection,
        row: &PeerLaneRow,
        dest: &Dest,
        now_secs: u64,
    ) -> Result<()> {
        c.execute(
            "INSERT INTO peer_auth (npub, dest_hash, state, added_at) VALUES (?1, ?2, 'active', ?3)
             ON CONFLICT (npub) DO UPDATE SET dest_hash = excluded.dest_hash, state = 'active'",
            params![&row.npub[..], &dest[..], now_secs as i64],
        )?;
        c.execute(
            "INSERT INTO peer_lane (npub, local_id, card, client_key, credential, bootstrap_until,
                 invite_id, inviter, placed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                &row.npub[..],
                row.local_id,
                &row.card,
                &row.client_key[..],
                &row.credential[..],
                row.bootstrap_until.map(|v| v as i64),
                row.invite_id.as_ref().map(|v| &v[..]),
                row.inviter.as_ref().map(|v| &v[..]),
                now_secs as i64
            ],
        )?;
        // whatever I agreed to for the contact before, this is it
        for t in [
            "invite_in SET again = 0 WHERE inviter",
            "box_search SET again = 0 WHERE npub",
        ] {
            c.execute(&format!("UPDATE {t} = ?1"), params![&row.npub[..]])?;
        }
        Ok(())
    }

    /// Removes a contact and everything issued to it.
    pub(crate) fn delete_contact(c: &Connection, npub: &Npub) -> Result<()> {
        c.execute("DELETE FROM peer_lane WHERE npub = ?1", params![&npub[..]])?;
        c.execute("DELETE FROM kp_issued WHERE peer = ?1", params![&npub[..]])?;
        c.execute("DELETE FROM peer_auth WHERE npub = ?1", params![&npub[..]])?;
        Db::forget_stream_key(c, npub)
    }

    pub fn is_active_peer(&self, npub: &Npub) -> Result<bool> {
        Ok(self
            .c()
            .query_row(
                "SELECT 1 FROM peer_auth WHERE npub = ?1 AND state = 'active'",
                params![&npub[..]],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    // ---- invite_out ----

    pub(crate) fn insert_invite_out(
        c: &Connection,
        row: &InviteOutRow,
        now_secs: u64,
    ) -> Result<()> {
        c.execute(
            "INSERT INTO invite_out (id, local_id, ik_pub, invitation, policy, expires_at, state,
                 created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'outstanding', ?7)",
            params![
                &row.id[..],
                row.local_id,
                &row.ik_pub[..],
                row.invitation,
                if row.auto_accept {
                    "auto_accept"
                } else {
                    "ask"
                },
                row.expires_at as i64,
                now_secs as i64
            ],
        )?;
        Ok(())
    }

    pub fn invite_outs(&self) -> Result<Vec<InviteOutRow>> {
        let mut st = self.c().prepare(&format!(
            "SELECT {OUT_COLS} FROM invite_out ORDER BY created_at, id"
        ))?;
        let rows = st.query_map([], out_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn invite_out(&self, id: &[u8; 16]) -> Result<Option<InviteOutRow>> {
        Ok(self
            .c()
            .query_row(
                &format!("SELECT {OUT_COLS} FROM invite_out WHERE id = ?1"),
                params![&id[..]],
                out_row,
            )
            .optional()?)
    }

    pub(crate) fn consume_invite(c: &Connection, id: &[u8; 16], by: &Npub) -> Result<()> {
        c.execute(
            "UPDATE invite_out SET state = 'consumed', consumed_by = ?2 WHERE id = ?1",
            params![&id[..], &by[..]],
        )?;
        Ok(())
    }

    /// Notes that the inviter revoked invitation `id` (patch D3); it is
    /// settled as expired with [`Db::settle_invite`] in the same transaction.
    pub(crate) fn revoke_invite(c: &Connection, id: &[u8; 16], now_secs: u64) -> Result<()> {
        c.execute(
            "INSERT OR IGNORE INTO invite_revoked (id, revoked_at) VALUES (?1, ?2)",
            params![&id[..], now_secs as i64],
        )?;
        Ok(())
    }

    /// An invitation in somebody's box is open again to the same person: its
    /// answer reached nobody, and a newer request of the person is here
    /// (patch D10).
    pub(crate) fn reopen_invite(c: &Connection, id: &[u8; 16]) -> Result<()> {
        c.execute(
            "UPDATE invite_out SET state = 'outstanding', consumed_by = NULL, settled_at = NULL
             WHERE id = ?1",
            params![&id[..]],
        )?;
        Ok(())
    }

    /// Settles an invitation: its secret Invitation is deleted, its `ik`
    /// leaves the list (`expired` when `expire`).
    pub(crate) fn settle_invite(
        c: &Connection,
        id: &[u8; 16],
        expire: bool,
        now_secs: u64,
    ) -> Result<()> {
        c.execute(
            "UPDATE invite_out SET invitation = NULL, settled_at = ?2,
                 state = CASE WHEN ?3 THEN 'expired' ELSE state END
             WHERE id = ?1",
            params![&id[..], now_secs as i64, expire],
        )?;
        Ok(())
    }

    // ---- invite_claim ----

    pub(crate) fn insert_claim(c: &Connection, row: &ClaimRow, now_secs: u64) -> Result<()> {
        let (t, i, k) = claim_table(row.link);
        c.execute(
            &format!(
                "INSERT INTO {t} ({i}, {k}, request, state, response, resp_frame,
                 lane_id, wait_version, group_id, received_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)"
            ),
            params![
                &row.id[..],
                &row.claimant[..],
                &row.request,
                &row.state,
                row.response,
                row.resp_frame.as_ref().map(|v| &v[..]),
                row.lane_id,
                row.wait_version.map(|v| v as i64),
                row.group_id,
                now_secs as i64
            ],
        )?;
        Ok(())
    }

    /// Writes every mutable field of a claim.
    pub(crate) fn update_claim(c: &Connection, row: &ClaimRow, now_secs: u64) -> Result<()> {
        let (t, i, k) = claim_table(row.link);
        c.execute(
            &format!(
                "UPDATE {t} SET request = ?3, state = ?4, response = ?5, resp_frame = ?6,
                 lane_id = ?7, wait_version = ?8, group_id = ?9, updated_at = ?10
             WHERE {i} = ?1 AND {k} = ?2"
            ),
            params![
                &row.id[..],
                &row.claimant[..],
                &row.request,
                &row.state,
                row.response,
                row.resp_frame.as_ref().map(|v| &v[..]),
                row.lane_id,
                row.wait_version.map(|v| v as i64),
                row.group_id,
                now_secs as i64
            ],
        )?;
        Ok(())
    }

    pub(crate) fn delete_claim(
        c: &Connection,
        link: bool,
        id: &[u8; 16],
        claimant: &Npub,
    ) -> Result<()> {
        let (t, i, k) = claim_table(link);
        c.execute(
            &format!("DELETE FROM {t} WHERE {i} = ?1 AND {k} = ?2"),
            params![&id[..], &claimant[..]],
        )?;
        Ok(())
    }

    /// Every request, of one-time invitations and of links.
    pub fn claims(&self) -> Result<Vec<ClaimRow>> {
        let mut st = self.c().prepare(&format!(
            "SELECT * FROM ({CLAIMS_UNION}) ORDER BY received_at, id, claimant"
        ))?;
        let rows = st.query_map([], claim_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The request of `claimant` for the invitation or link `id` (ids are
    /// random 16 bytes: one table holds it).
    pub fn claim(&self, id: &[u8; 16], claimant: &Npub) -> Result<Option<ClaimRow>> {
        Ok(self
            .c()
            .query_row(
                &format!("SELECT * FROM ({CLAIMS_UNION}) WHERE id = ?1 AND claimant = ?2"),
                params![&id[..], &claimant[..]],
                claim_row,
            )
            .optional()?)
    }

    // ---- invite_in ----

    pub(crate) fn insert_invite_in(c: &Connection, row: &InviteInRow, now_secs: u64) -> Result<()> {
        c.execute(
            "INSERT INTO invite_in (id, inviter, invitation, local_id, kab_pub, kba_priv, kp_ref,
                 kp, request, req_frame, state, until, enroll_open, created_at, updated_at, again)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14, ?15)",
            params![
                &row.id[..],
                &row.inviter[..],
                &row.invitation,
                row.local_id,
                &row.kab_pub[..],
                &row.kba_priv[..],
                &row.kp_ref[..],
                &row.kp,
                &row.request,
                &row.req_frame[..],
                &row.state,
                row.until as i64,
                i64::from(row.enroll_open),
                now_secs as i64,
                row.again
            ],
        )?;
        Ok(())
    }

    /// My ended request to a public link, before a new one (patch D4).
    pub(crate) fn delete_invite_in(c: &Connection, id: &[u8; 16], inviter: &Npub) -> Result<()> {
        c.execute(
            "DELETE FROM invite_in WHERE id = ?1 AND inviter = ?2",
            params![&id[..], &inviter[..]],
        )?;
        Ok(())
    }

    pub(crate) fn set_invite_in(
        c: &Connection,
        id: &[u8; 16],
        inviter: &Npub,
        state: &str,
        enroll_open: bool,
        now_secs: u64,
    ) -> Result<()> {
        c.execute(
            "UPDATE invite_in SET state = ?3, enroll_open = ?4, updated_at = ?5
             WHERE id = ?1 AND inviter = ?2",
            params![
                &id[..],
                &inviter[..],
                state,
                i64::from(enroll_open),
                now_secs as i64
            ],
        )?;
        Ok(())
    }

    /// My request for invitation `id` of `inviter` rebuilt (a lane
    /// migration names its new Destination, patch D3): it leaves again as a
    /// new frame.
    pub(crate) fn set_invite_in_request(
        c: &Connection,
        id: &[u8; 16],
        inviter: &Npub,
        request: &[u8],
        req_frame: &[u8; 16],
        state: &str,
        now_secs: u64,
    ) -> Result<()> {
        c.execute(
            "UPDATE invite_in SET request = ?3, req_frame = ?4, state = ?5, updated_at = ?6
             WHERE id = ?1 AND inviter = ?2",
            params![
                &id[..],
                &inviter[..],
                request,
                &req_frame[..],
                state,
                now_secs as i64
            ],
        )?;
        Ok(())
    }

    /// My request with a fresh KeyPackage in place of one about to expire
    /// (patch D10): it leaves again as a new frame.
    pub(crate) fn renew_invite_in(c: &Connection, row: &InviteInRow, now_secs: u64) -> Result<()> {
        c.execute(
            "UPDATE invite_in SET kp_ref = ?3, kp = ?4 WHERE id = ?1 AND inviter = ?2",
            params![&row.id[..], &row.inviter[..], &row.kp_ref[..], &row.kp],
        )?;
        Self::set_invite_in_request(
            c,
            &row.id,
            &row.inviter,
            &row.request,
            &row.req_frame,
            &row.state,
            now_secs,
        )
    }

    pub fn invite_ins(&self) -> Result<Vec<InviteInRow>> {
        let mut st = self.c().prepare(&format!(
            "SELECT {IN_COLS} FROM invite_in ORDER BY created_at, id, inviter"
        ))?;
        let rows = st.query_map([], in_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn invite_in(&self, id: &[u8; 16], inviter: &Npub) -> Result<Option<InviteInRow>> {
        Ok(self
            .c()
            .query_row(
                &format!("SELECT {IN_COLS} FROM invite_in WHERE id = ?1 AND inviter = ?2"),
                params![&id[..], &inviter[..]],
                in_row,
            )
            .optional()?)
    }

    /// Records an enrollment KeyPackage as issued to the inviter once it is
    /// a contact (consumed by its Welcome like any other, p3-binding §5).
    pub(crate) fn issue_enroll_kp(
        c: &Connection,
        inviter: &Npub,
        id: &[u8; 16],
        kp_ref: &[u8; 32],
        kp: &[u8],
        not_after: u64,
        now_secs: u64,
    ) -> Result<()> {
        c.execute(
            "INSERT OR IGNORE INTO kp_issued (peer, request_id, kp_ref, kp, not_after, issued_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                &inviter[..],
                &id[..],
                &kp_ref[..],
                kp,
                not_after as i64,
                now_secs as i64
            ],
        )?;
        Ok(())
    }
}

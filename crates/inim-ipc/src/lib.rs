//! Local IPC between the profile owner (`inimd`) and its clients (`inim`,
//! later Agent API / MCP): JSON-RPC 2.0, one JSON object per line, over the
//! Unix socket `<profile>/inimd.sock` (spec §3, §10.3).
//!
//! Access control, all three required:
//! 1. the profile directory is 0700 and the socket 0600 (filesystem);
//! 2. the daemon checks the peer's uid (`SO_PEERCRED`) equals its own and
//!    closes the connection without data otherwise;
//! 3. the first request must be `hello` with the owner token from
//!    `<profile>/ipc.token` (0600, new random value at every daemon start),
//!    or with the token of an agent ([`agents`], ADR-015), which may do what
//!    its rights say; "database unlocked" never implies any capability
//!    (§10.3).
//!
//! A second socket (`inimd --agent-socket`) takes agent tokens only, from
//! whoever the file system lets connect.
//!
//! No network listener exists. Errors carry a stable machine code in
//! `error.data.code` (§10.3 "structured errors"); mutating methods return
//! typed outcomes, never a bare "ok".

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::value::RawValue;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

/// Version of this local API. Bumped on any incompatible change (spec §12).
pub const API_VERSION: u32 = 1;
/// Maximum request or response line, newline included.
pub const MAX_LINE: usize = 1 << 20;

// ---- wire types ------------------------------------------------------------

/// A request as the daemon parses it. `params` stays raw so secret-bearing
/// parameters are deserialized once, straight into zeroizing structs.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IncomingRequest {
    pub jsonrpc: String,
    #[serde(default)]
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Option<Box<RawValue>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ErrorData {
    /// Stable machine code, e.g. `locked`, `bad_secret`, `rate_limited`.
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_s: Option<u64>,
    /// With `refused`: the node's own reason (`lanes_full`, `own_invitation`,
    /// `no_such_offer`, …), stable per reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// With `permission_denied`: the capability that is lacking, or `owner`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<String>,
    /// With `approval_required`: what waits for a yes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, thiserror::Error)]
#[error("{message} ({})", data.as_ref().map_or("-", |d| d.code.as_str()))]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Box<ErrorData>>,
}

impl RpcError {
    /// Application error with a stable machine code.
    pub fn app(code: &str, message: impl Into<String>) -> Self {
        RpcError {
            code: rpc_code(code),
            message: message.into(),
            data: Some(Box::new(ErrorData {
                code: code.to_owned(),
                retry_after_s: None,
                reason: None,
                needs: None,
                approval: None,
            })),
        }
    }

    /// `refused` with the node's reason.
    pub fn refused(reason: &str) -> Self {
        let mut e = RpcError::app("refused", format!("refused: {reason}"));
        if let Some(d) = e.data.as_mut() {
            d.reason = Some(reason.to_owned());
        }
        e
    }

    pub fn parse_error() -> Self {
        RpcError::app("parse_error", "parse error")
    }
    pub fn invalid_request(msg: impl Into<String>) -> Self {
        RpcError::app("invalid_request", msg)
    }
    pub fn method_not_found(m: &str) -> Self {
        RpcError::app("method_not_found", format!("unknown method {m:?}"))
    }
    pub fn invalid_params(msg: impl Into<String>) -> Self {
        RpcError::app("invalid_params", msg)
    }
    pub fn unauthorized() -> Self {
        RpcError::app("unauthorized", "send hello with a valid token first")
    }

    /// An agent's call without the right it needs. One text for a capability,
    /// whatever was asked for: it must not tell whether there is such a
    /// contact or conversation (ADR-015 §5).
    pub fn permission_denied(needs: &str) -> Self {
        let mut e = RpcError::app(
            "permission_denied",
            if needs == "owner" {
                "only the owner may do this".to_owned()
            } else {
                format!("this token lacks {needs} for this call")
            },
        );
        if let Some(d) = e.data.as_mut() {
            d.needs = Some(needs.to_owned());
        }
        e
    }

    /// A call whose result is not kept waits for a yes: make it again when
    /// `approval` is resolved.
    pub fn approval_required(approval: &str) -> Self {
        let mut e = RpcError::app(
            "approval_required",
            format!("this needs the owner's yes ({approval}); after it, call again"),
        );
        if let Some(d) = e.data.as_mut() {
            d.approval = Some(approval.to_owned());
        }
        e
    }

    /// Too much, too fast; or, with `locked`, come back later.
    pub fn retry_after(code: &str, message: impl Into<String>, seconds: u64) -> Self {
        let mut e = RpcError::app(code, message);
        if let Some(d) = e.data.as_mut() {
            d.retry_after_s = Some(seconds);
        }
        e
    }

    /// The stable machine code, if any.
    pub fn app_code(&self) -> Option<&str> {
        self.data.as_ref().map(|d| d.code.as_str())
    }
}

/// JSON-RPC numeric codes. `error.data.code` is the stable identifier. The
/// numbers of INIM's own codes lie outside -32768 … -32000: JSON-RPC keeps
/// that range for itself, and MCP gives meanings of its own to some of it
/// (-32002, -32020, -32021; ADR-015 §8).
pub fn rpc_code(app: &str) -> i64 {
    match app {
        "parse_error" => -32700,
        "invalid_request" => -32600,
        "method_not_found" => -32601,
        "invalid_params" => -32602,
        "internal" => -32603,
        "unauthorized" => -31001,
        "locked" => -31002,
        "not_initialized" => -31003,
        "already_initialized" => -31004,
        "bad_secret" => -31005,
        "rate_limited" => -31006,
        "identity_exists" => -31007,
        "no_identity" => -31008,
        "confirmation_required" => -31009,
        "wrong_unlock_method" => -31010,
        "keyfile_insecure" => -31011,
        "storage_integrity" | "schema_too_new" | "sqlcipher_unavailable" => -31012,
        "unsupported" => -31013,
        "no_router" => -31014,
        "refused" => -31015,
        "not_found" => -31016,
        "no_conversation" => -31017,
        "ambiguous_conversation" => -31018,
        "node_failed" => -31019,
        "access_revoked" => -31020,
        "engine" => -31021,
        "permission_denied" => -31022,
        "idempotency_conflict" => -31023,
        "approval_required" => -31024,
        _ => -31000,
    }
}

/// Every stable error code this API version can return.
pub const ERROR_CODES: &[&str] = &[
    "parse_error",
    "invalid_request",
    "method_not_found",
    "invalid_params",
    "internal",
    "unauthorized",
    "locked",
    "not_initialized",
    "already_initialized",
    "already_unlocked",
    "bad_secret",
    "rate_limited",
    "wrong_unlock_method",
    "keyfile_insecure",
    "identity_exists",
    "no_identity",
    "confirmation_required",
    "profile_header_invalid",
    "schema_too_new",
    "storage_integrity",
    "sqlcipher_unavailable",
    "unsupported",
    "storage",
    "io",
    "no_router",
    "refused",
    "not_found",
    "no_conversation",
    "ambiguous_conversation",
    "node_failed",
    "access_revoked",
    "engine",
    "permission_denied",
    "idempotency_conflict",
    "approval_required",
];

#[derive(Debug, Serialize)]
struct OkResponse<'a> {
    jsonrpc: &'static str,
    id: &'a Value,
    result: &'a Value,
}

#[derive(Debug, Serialize)]
struct ErrResponse<'a> {
    jsonrpc: &'static str,
    id: &'a Value,
    error: &'a RpcError,
}

/// Serialized response line (with the trailing newline).
pub fn response_line(id: &Value, result: Result<Value, RpcError>) -> Vec<u8> {
    let mut v = match &result {
        Ok(r) => serde_json::to_vec(&OkResponse {
            jsonrpc: "2.0",
            id,
            result: r,
        }),
        Err(e) => serde_json::to_vec(&ErrResponse {
            jsonrpc: "2.0",
            id,
            error: e,
        }),
    }
    .unwrap_or_else(|_| {
        br#"{"jsonrpc":"2.0","id":null,"error":{"code":-32603,"message":"internal","data":{"code":"internal"}}}"#
            .to_vec()
    });
    v.push(b'\n');
    v
}

// ---- methods ---------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize)]
pub struct MethodSpec {
    pub name: &'static str,
    pub mutating: bool,
    /// Parameters carry secrets: never logged, zeroized after use.
    pub secret_params: bool,
    pub summary: &'static str,
}

/// Phase 2 methods (names from spec §11 where it has them).
pub const METHODS: &[MethodSpec] = &[
    MethodSpec {
        name: "hello",
        mutating: false,
        secret_params: true,
        summary: "authenticate with the owner token or an agent's; returns API version and state",
    },
    MethodSpec {
        name: "describe",
        mutating: false,
        secret_params: false,
        summary: "methods and error codes of this API version",
    },
    MethodSpec {
        name: "info",
        mutating: false,
        secret_params: false,
        summary: "app, profile, unlock mode, identity, storage, transport, transit, groups",
    },
    MethodSpec {
        name: "initialize",
        mutating: true,
        secret_params: true,
        summary: "create the profile: unlock mode, database, header",
    },
    MethodSpec {
        name: "unlock",
        mutating: true,
        secret_params: true,
        summary: "open the database (passphrase, key material, or the header's key file)",
    },
    MethodSpec {
        name: "lock",
        mutating: true,
        secret_params: false,
        summary: "close the database and drop key material",
    },
    MethodSpec {
        name: "generate_identity",
        mutating: true,
        secret_params: false,
        summary: "create a new Nostr identity (once per profile)",
    },
    MethodSpec {
        name: "import_identity",
        mutating: true,
        secret_params: true,
        summary: "import an nsec (once per profile; npub becomes linkable)",
    },
    MethodSpec {
        name: "export_identity",
        mutating: false,
        secret_params: false,
        summary: "return the nsec; requires confirm=true; audited",
    },
    MethodSpec {
        name: "get_own_profile",
        mutating: false,
        secret_params: false,
        summary: "the profile's npub and origin",
    },
    MethodSpec {
        name: "list_audit_log",
        mutating: false,
        secret_params: false,
        summary: "recent security-relevant actions (no secrets)",
    },
    MethodSpec {
        name: "shutdown",
        mutating: true,
        secret_params: false,
        summary: "lock the profile and stop the daemon",
    },
    // Phase 4 WP5b: the node inside inimd (docs/plans/p4-node-host.md);
    // names after spec §10.2 / §10.3, frozen in Phase 6.
    m(
        "invite.create",
        true,
        "a one-time invitation: its id and inim://i/… URI",
    ),
    m(
        "invite.list",
        false,
        "my one-time invitations and their states",
    ),
    m(
        "invite.preview",
        false,
        "what an inim://i/… URI says (name unverified), before using it",
    ),
    m(
        "invite.accept",
        true,
        "use an invitation: the enrollment request goes to its inviter",
    ),
    m("invite.state", false, "the state of one of my invitations"),
    m(
        "invite.revoke",
        true,
        "revoke one of my one-time invitations before it is used",
    ),
    m(
        "enrollment.state",
        false,
        "the state of my request on someone's invitation",
    ),
    m(
        "enrollment.sas",
        false,
        "the six digits to compare by voice with a new contact",
    ),
    m(
        "requests.list",
        false,
        "requests waiting for my decision (ask invitations, link queues)",
    ),
    m("requests.accept", true, "accept a waiting request"),
    m(
        "requests.reject",
        true,
        "reject a waiting request (nothing is sent)",
    ),
    m(
        "link.create",
        true,
        "a public contact link (multi-use, revocable)",
    ),
    m("link.list", false, "my public links and their queues"),
    m("link.revoke", true, "revoke a public link"),
    m(
        "search.start",
        true,
        "look for a person by npub: leaves a request in that person's box",
    ),
    m(
        "search.list",
        false,
        "the people I look for, and where my request stands",
    ),
    m(
        "search.now",
        true,
        "both are online: my request goes out again, for half an hour also where it is seen at once",
    ),
    m("search.withdraw", true, "stop looking for a person"),
    m(
        "box.reading",
        true,
        "read or set whether my own box is read by itself (off, daily, hourly); off: nobody finds me by npub",
    ),
    m(
        "box.screen",
        true,
        "my npub or my requests are on the screen: my box is read at once and every two minutes, for a quarter of an hour",
    ),
    m(
        "box.npub_copied",
        true,
        "I copied my npub: my box is read every two minutes for half an hour",
    ),
    m(
        "blocklist.add",
        true,
        "block an npub (revokes it if it is a contact)",
    ),
    m("blocklist.remove", true, "unblock an npub"),
    m("blocklist.list", false, "blocked npubs"),
    m(
        "contacts.list",
        false,
        "contacts: npub, lane, petname, profile name (unverified)",
    ),
    m(
        "contacts.rename",
        true,
        "set a contact's petname (local only)",
    ),
    m(
        "contacts.revoke",
        true,
        "revoke a contact's access; typed result follows in events",
    ),
    m(
        "contacts.revocation",
        false,
        "the typed result of a contact's revocation",
    ),
    m(
        "send_message",
        true,
        "send a text to a contact or a group; with an idempotency_key once, however often it is called",
    ),
    m(
        "messages.list",
        false,
        "messages of a conversation (never consumed)",
    ),
    m(
        "messages.withdraw",
        true,
        "take back a message of mine: it goes to nobody any more; says who has it or may have it",
    ),
    m(
        "messages.read",
        true,
        "the user has read a conversation, up to a message; its authors are told if the user wants that",
    ),
    m(
        "receipts.policy",
        true,
        "read or set whether contacts are told what was read (on, off; for all or for one)",
    ),
    m(
        "wait_events",
        false,
        "events after a cursor, which outlives inimd; long-polls up to timeout_ms; last: where to begin",
    ),
    m(
        "offers.policy",
        true,
        "read or set the transport.offer policy (auto, ask, never)",
    ),
    m(
        "offers.list",
        false,
        "transport offers waiting for my decision (ask)",
    ),
    m("offers.accept", true, "accept a waiting transport offer"),
    m("offers.refuse", true, "refuse a waiting transport offer"),
    // Phase 6 patch P6.1 (ADR-015): agents, for the owner alone.
    m(
        "agents.create",
        true,
        "a token for a program, with its rights; the token is shown once",
    ),
    m(
        "agents.list",
        false,
        "agents: rights, ends, connections; never a token",
    ),
    m("agents.grant", true, "give an agent one more right"),
    m(
        "agents.revoke",
        true,
        "revoke one right of an agent, or its token: its connections end",
    ),
    m("agents.renew", true, "set a new end for an agent's token"),
    m(
        "agents.policy",
        true,
        "what agents of this profile may do at all: invitations that accept whoever uses them; without a parameter it only reads",
    ),
    // Phase 6 patch P6.3a (ADR-015 §9): what waits for a yes.
    m(
        "approvals.list",
        false,
        "what waits for a decision: requests, transport offers, calls of agents; an agent sees its own calls",
    ),
    m(
        "approvals.state",
        false,
        "what became of a call that had to wait",
    ),
    m(
        "approvals.resolve",
        true,
        "yes or no to a request, an offer or a call of an agent",
    ),
    m(
        "approvals.withdraw",
        true,
        "an agent takes back a call of its own that still waits",
    ),
];

const fn m(name: &'static str, mutating: bool, summary: &'static str) -> MethodSpec {
    MethodSpec {
        name,
        mutating,
        secret_params: false,
        summary,
    }
}

pub fn method_spec(name: &str) -> Option<&'static MethodSpec> {
    METHODS.iter().find(|m| m.name == name)
}

/// The methods as `describe` lists them: with who may call each
/// (`capabilities`: `["owner"]`, `[]` for every agent, or those of which one
/// is enough), and whether it waits for a yes when that right is one that asks
/// (`asks`).
pub fn methods_json() -> Vec<Value> {
    METHODS
        .iter()
        .map(|m| {
            serde_json::json!({
                "name": m.name,
                "mutating": m.mutating,
                "secret_params": m.secret_params,
                "summary": m.summary,
                "capabilities": agents::need(m.name).names(),
                "asks": agents::waits(m.name),
            })
        })
        .collect()
}

// ---- parameters --------------------------------------------------------------

#[derive(Debug, Default, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub struct HelloParams {
    pub token: String,
    #[serde(default)]
    pub client: String,
}

#[derive(Debug, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub struct InitializeParams {
    /// `passphrase` | `keyfile` | `fd`.
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passphrase: Option<String>,
    /// keyfile / fd: absolute path of the key file the daemon creates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyfile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_timeout_s: Option<u64>,
}

/// Exactly one of the fields, or none (= the header's key file).
#[derive(Debug, Default, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub struct UnlockParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passphrase: Option<String>,
    /// Key-file text (`INIM-KEK-V1:…`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_material: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub struct ImportIdentityParams {
    pub nsec: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportIdentityParams {
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditParams {
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoParams {}

pub mod agents;
mod node;
pub use node::*;

/// Parses `params` (absent = `{}`) into `T`.
pub fn parse_params<T: for<'de> Deserialize<'de>>(raw: Option<&RawValue>) -> Result<T, RpcError> {
    let s = raw.map_or("{}", RawValue::get);
    serde_json::from_str(s).map_err(|e| RpcError::invalid_params(e.to_string()))
}

// ---- owner token -----------------------------------------------------------------

/// Creates a new random owner token file (0600, replaces the previous one).
pub fn write_token(path: &Path) -> std::io::Result<Zeroizing<String>> {
    let mut raw = Zeroizing::new([0u8; 32]);
    getrandom::fill(raw.as_mut()).map_err(|e| std::io::Error::other(e.to_string()))?;
    let token = Zeroizing::new(hex::encode(raw.as_ref()));
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = dir.join(format!(".ipc.token.{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(token.as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(token)
}

/// Reads a token (the owner's, an agent's); refuses a file group/others can
/// read.
pub fn read_token(path: &Path) -> std::io::Result<Zeroizing<String>> {
    let md = std::fs::metadata(path)?;
    if md.permissions().mode() & 0o077 != 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the token file is readable by group/others",
        ));
    }
    let mut s = Zeroizing::new(String::new());
    std::fs::File::open(path)?
        .take(256)
        .read_to_string(&mut s)?;
    let t = Zeroizing::new(s.trim().to_owned());
    Ok(t)
}

/// Constant-time token comparison.
pub fn token_eq(a: &str, b: &str) -> bool {
    use subtle::ConstantTimeEq;
    a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

// ---- blocking client (CLI) ----------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("cannot reach the daemon: {0}")]
    Connect(std::io::Error),
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol: {0}")]
    Protocol(String),
    #[error(transparent)]
    Rpc(#[from] RpcError),
}

#[derive(Debug)]
pub struct Client {
    writer: UnixStream,
    reader: BufReader<UnixStream>,
    next_id: u64,
}

#[derive(Serialize)]
struct OutRequest<'a, P: Serialize> {
    jsonrpc: &'static str,
    id: u64,
    method: &'a str,
    params: &'a P,
}

#[derive(Deserialize)]
struct InResponse {
    #[allow(dead_code)]
    jsonrpc: String,
    id: Value,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<RpcError>,
}

impl Client {
    pub fn connect(socket: &Path, timeout: Duration) -> Result<Self, ClientError> {
        let s = UnixStream::connect(socket).map_err(ClientError::Connect)?;
        s.set_read_timeout(Some(timeout))?;
        s.set_write_timeout(Some(timeout))?;
        let r = s.try_clone()?;
        Ok(Client {
            writer: s,
            reader: BufReader::new(r),
            next_id: 1,
        })
    }

    /// Sends one request and waits for its response.
    pub fn call<P: Serialize>(&mut self, method: &str, params: &P) -> Result<Value, ClientError> {
        let id = self.next_id;
        self.next_id += 1;
        let mut line = Zeroizing::new(
            serde_json::to_vec(&OutRequest {
                jsonrpc: "2.0",
                id,
                method,
                params,
            })
            .map_err(|e| ClientError::Protocol(e.to_string()))?,
        );
        line.push(b'\n');
        if line.len() > MAX_LINE {
            return Err(ClientError::Protocol("request too large".into()));
        }
        self.writer.write_all(&line)?;
        let mut buf = Vec::new();
        let n = (&mut self.reader)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut buf)?;
        if n == 0 {
            return Err(ClientError::Protocol("daemon closed the connection".into()));
        }
        if buf.len() > MAX_LINE || buf.last() != Some(&b'\n') {
            return Err(ClientError::Protocol(
                "response line too long or cut".into(),
            ));
        }
        let resp: InResponse =
            serde_json::from_slice(&buf).map_err(|e| ClientError::Protocol(e.to_string()))?;
        if resp.id.as_u64() != Some(id) {
            return Err(ClientError::Protocol("response id mismatch".into()));
        }
        match (resp.result, resp.error) {
            (_, Some(e)) => Err(ClientError::Rpc(e)),
            (Some(r), None) => Ok(r),
            (None, None) => Err(ClientError::Protocol("response without result".into())),
        }
    }

    pub fn hello(&mut self, token: &str, client: &str) -> Result<Value, ClientError> {
        let p = HelloParams {
            token: token.to_owned(),
            client: client.to_owned(),
        };
        self.call("hello", &p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn method_table_unique_and_codes_mapped() {
        let mut names: Vec<_> = METHODS.iter().map(|m| m.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), METHODS.len());
        for c in ["locked", "bad_secret", "unauthorized", "invalid_params"] {
            assert!(ERROR_CODES.contains(&c));
            assert_ne!(rpc_code(c), -31000);
        }
    }

    /// AG20: the names of the errors are what they were, and those of Phase 6
    /// after them; the numbers of INIM's own lie outside the range JSON-RPC
    /// and MCP keep for themselves.
    #[test]
    fn ag20_error_numbers() {
        const NAMES: &str = "parse_error invalid_request method_not_found invalid_params internal
            unauthorized locked not_initialized already_initialized already_unlocked bad_secret
            rate_limited wrong_unlock_method keyfile_insecure identity_exists no_identity
            confirmation_required profile_header_invalid schema_too_new storage_integrity
            sqlcipher_unavailable unsupported storage io no_router refused not_found
            no_conversation ambiguous_conversation node_failed access_revoked engine
            permission_denied idempotency_conflict approval_required";
        assert_eq!(ERROR_CODES, NAMES.split_whitespace().collect::<Vec<_>>());
        let standard = [-32700, -32600, -32601, -32602, -32603];
        for (c, want) in ERROR_CODES.iter().zip(standard) {
            assert_eq!(rpc_code(c), want, "{c}");
        }
        for c in &ERROR_CODES[standard.len()..] {
            let n = rpc_code(c);
            assert!(!(-32768..=-32000).contains(&n), "{c}: {n}");
        }
        for (c, n) in [
            ("locked", -31002),
            ("access_revoked", -31020),
            ("permission_denied", -31022),
            ("idempotency_conflict", -31023),
            ("approval_required", -31024),
        ] {
            assert_eq!(rpc_code(c), n, "{c}");
        }
    }

    #[test]
    fn response_shapes() {
        let ok = response_line(&Value::from(1), Ok(serde_json::json!({"state":"locked"})));
        assert_eq!(
            std::str::from_utf8(&ok).expect("utf8"),
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"state\":\"locked\"}}\n"
        );
        let e = response_line(
            &Value::Null,
            Err(RpcError::app("locked", "the profile is locked")),
        );
        let v: Value = serde_json::from_slice(&e).expect("json");
        assert_eq!(v["error"]["code"], -31002);
        assert_eq!(v["error"]["data"]["code"], "locked");
    }

    #[test]
    fn params_are_strict() {
        let raw = RawValue::from_string(r#"{"passphrase":"x","extra":1}"#.into()).expect("raw");
        assert!(parse_params::<UnlockParams>(Some(&raw)).is_err());
        let p: UnlockParams = parse_params(None).expect("empty");
        assert!(p.passphrase.is_none() && p.key_material.is_none());
    }

    #[test]
    fn request_rejects_unknown_fields() {
        let r: Result<IncomingRequest, _> =
            serde_json::from_str(r#"{"jsonrpc":"2.0","id":1,"method":"info","x":1}"#);
        assert!(r.is_err());
    }

    #[test]
    fn token_file() {
        let d = tempfile::tempdir().expect("tmp");
        let p = d.path().join("ipc.token");
        let t = write_token(&p).expect("write");
        assert_eq!(t.len(), 64);
        assert!(token_eq(&read_token(&p).expect("read"), &t));
        assert!(!token_eq(&t, &"0".repeat(64)));
        assert!(!token_eq(&t, "short"));
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        assert!(read_token(&p).is_err());
    }
}

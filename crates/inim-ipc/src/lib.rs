//! Local IPC between the profile owner (`inimd`) and its clients (`inim`,
//! later Agent API / MCP): JSON-RPC 2.0, one JSON object per line, over the
//! Unix socket `<profile>/inimd.sock` (spec §3, §10.3).
//!
//! Access control, all three required:
//! 1. the profile directory is 0700 and the socket 0600 (filesystem);
//! 2. the daemon checks the peer's uid (`SO_PEERCRED`) equals its own and
//!    closes the connection without data otherwise;
//! 3. the first request must be `hello` with the owner token from
//!    `<profile>/ipc.token` (0600, new random value at every daemon start).
//!    Phase 6 adds agent tokens with capabilities; "database unlocked" never
//!    implies any capability (§10.3).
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
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, thiserror::Error)]
#[error("{message} ({})", data.as_ref().map_or("-", |d| d.code.as_str()))]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<ErrorData>,
}

impl RpcError {
    /// Application error with a stable machine code.
    pub fn app(code: &str, message: impl Into<String>) -> Self {
        RpcError {
            code: rpc_code(code),
            message: message.into(),
            data: Some(ErrorData {
                code: code.to_owned(),
                retry_after_s: None,
                reason: None,
            }),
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
        RpcError::app("unauthorized", "send hello with the owner token first")
    }

    /// The stable machine code, if any.
    pub fn app_code(&self) -> Option<&str> {
        self.data.as_ref().map(|d| d.code.as_str())
    }
}

/// JSON-RPC numeric codes. `error.data.code` is the stable identifier;
/// the number only follows JSON-RPC conventions.
pub fn rpc_code(app: &str) -> i64 {
    match app {
        "parse_error" => -32700,
        "invalid_request" => -32600,
        "method_not_found" => -32601,
        "invalid_params" => -32602,
        "internal" => -32603,
        "unauthorized" => -32001,
        "locked" => -32002,
        "not_initialized" => -32003,
        "already_initialized" => -32004,
        "bad_secret" => -32005,
        "rate_limited" => -32006,
        "identity_exists" => -32007,
        "no_identity" => -32008,
        "confirmation_required" => -32009,
        "wrong_unlock_method" => -32010,
        "keyfile_insecure" => -32011,
        "storage_integrity" | "schema_too_new" | "sqlcipher_unavailable" => -32012,
        "unsupported" => -32013,
        "no_router" => -32014,
        "refused" => -32015,
        "not_found" => -32016,
        "no_conversation" => -32017,
        "ambiguous_conversation" => -32018,
        "node_failed" => -32019,
        "access_revoked" => -32020,
        "engine" => -32021,
        _ => -32000,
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
        summary: "authenticate with the owner token; returns API version and state",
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
        "send a text to a contact or a group; returns what happened",
    ),
    m(
        "messages.list",
        false,
        "messages of a conversation (never consumed)",
    ),
    m(
        "wait_events",
        false,
        "events after a cursor; long-polls up to timeout_ms",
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

/// Reads the owner token; refuses a file group/others can read.
pub fn read_token(path: &Path) -> std::io::Result<Zeroizing<String>> {
    let md = std::fs::metadata(path)?;
    if md.permissions().mode() & 0o077 != 0 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "ipc.token is readable by group/others",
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
            assert_ne!(rpc_code(c), -32000);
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
        assert_eq!(v["error"]["code"], -32002);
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

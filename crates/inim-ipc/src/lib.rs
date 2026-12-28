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
struct IncomingRequest {
    jsonrpc: String,
    /// `None`: there is none. One that is null is there.
    #[serde(default, deserialize_with = "there")]
    id: Option<Box<RawValue>>,
    method: String,
    #[serde(default)]
    params: Option<Box<RawValue>>,
}

fn there<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Box<RawValue>>, D::Error> {
    Box::<RawValue>::deserialize(d).map(Some)
}

/// A call. Its `id` goes back as it came, to the last digit.
#[derive(Debug)]
pub struct Request {
    pub id: Box<RawValue>,
    pub method: String,
    pub params: Option<Box<RawValue>>,
}

/// A line that is no call.
#[derive(Debug)]
pub enum NoCall {
    /// What to answer, and to which `id`: null if none can be read.
    Wrong(Box<RawValue>, RpcError),
    /// Without an `id` it is a notification, here of what method, and JSON-RPC
    /// allows no answer to one. INIM does nothing that nobody would hear of.
    Notification(String),
}

impl Request {
    /// Reads a line as JSON-RPC 2.0 has it.
    pub fn read(line: &[u8]) -> Result<Request, NoCall> {
        /// For the answer to what is JSON and no call.
        #[derive(Deserialize)]
        struct OnlyId<'a> {
            #[serde(borrow, default)]
            id: Option<&'a RawValue>,
        }
        let not = |id: Option<&RawValue>, why: String| {
            let id = id.filter(|id| is_id(id)).unwrap_or(RawValue::NULL);
            Err(NoCall::Wrong(id.to_owned(), RpcError::invalid_request(why)))
        };
        let why = match serde_json::from_slice::<IncomingRequest>(line) {
            Ok(r) if r.jsonrpc != "2.0" => {
                return not(r.id.as_deref(), "jsonrpc has to be \"2.0\"".into());
            }
            Ok(r) => {
                return match r.id {
                    None => Err(NoCall::Notification(r.method)),
                    Some(id) if is_id(&id) => Ok(Request {
                        id,
                        method: r.method,
                        params: r.params,
                    }),
                    Some(_) => not(
                        None,
                        format!("id has to be a string or a number of at most {MAX_ID} bytes"),
                    ),
                };
            }
            Err(e) => e,
        };
        let text = std::str::from_utf8(line).ok();
        if text.is_none_or(|t| serde_json::from_str::<serde::de::IgnoredAny>(t).is_err()) {
            let id = RawValue::NULL.to_owned();
            return Err(NoCall::Wrong(id, RpcError::parse_error()));
        }
        if line.trim_ascii_start().starts_with(b"[") {
            return not(None, "one call a line; there are no batches".into());
        }
        let id = serde_json::from_slice::<OnlyId>(line).ok();
        not(id.and_then(|i| i.id), format!("this is no call: {why}"))
    }
}

/// The longest `id`: it goes back with every answer.
pub const MAX_ID: usize = 256;

/// An `id` is a string or a number.
fn is_id(id: &RawValue) -> bool {
    let id = id.get().as_bytes();
    id.len() <= MAX_ID && matches!(id.first(), Some(b'"' | b'-' | b'0'..=b'9'))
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

/// The longest `message`, in bytes: some of them repeat what they are about.
const MAX_SAID: usize = 1_000;

impl RpcError {
    /// Application error with a stable machine code.
    pub fn app(code: &str, message: impl Into<String>) -> Self {
        let mut message = message.into();
        if message.len() > MAX_SAID {
            let whole = |n: &usize| message.is_char_boundary(*n);
            message.truncate((0..=MAX_SAID).rfind(whole).unwrap_or(0));
            message.push('…');
        }
        RpcError {
            code: rpc_code(code),
            message,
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

    /// What `inim agent` answers when inimd does not: `not_sent`, or
    /// `connection_lost` if nobody can say whether the call was carried out.
    pub fn unavailable(reason: &str, message: impl Into<String>, retry_after_s: u64) -> Self {
        let mut e = RpcError::retry_after("unavailable", message, retry_after_s);
        if let Some(d) = e.data.as_mut() {
            d.reason = Some(reason.to_owned());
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
        "unavailable" => -31025,
        _ => -31000,
    }
}

#[derive(Debug, Serialize)]
struct OkResponse<'a> {
    jsonrpc: &'static str,
    id: &'a RawValue,
    result: &'a Value,
}

#[derive(Debug, Serialize)]
struct ErrResponse<'a> {
    jsonrpc: &'static str,
    id: &'a RawValue,
    error: &'a RpcError,
}

/// Serialized response line (with the trailing newline).
pub fn response_line(id: &RawValue, result: Result<Value, RpcError>) -> Vec<u8> {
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

pub mod api;
pub mod schema;
pub use api::METHODS;
pub use schema::{MethodSpec, method_spec};

// ---- parameters --------------------------------------------------------------

#[derive(Debug, Default, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub struct HelloParams {
    pub token: String,
    #[serde(default)]
    pub client: String,
    /// The version the caller was written for.
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub api_version: Option<u32>,
}

/// `describe`: these methods alone.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DescribeParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub methods: Option<Vec<String>>,
}

/// What every list takes, besides what it takes itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageParams {
    /// `next` of the last answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub limit: Option<u32>,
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
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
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
pub struct NoParams {}

pub mod agents;
mod node;
pub mod number;
pub mod program;
pub mod unseen;
pub use node::*;

/// Parses `params` (absent = `{}`) into `T`.
pub fn parse_params<T: for<'de> Deserialize<'de>>(raw: Option<&RawValue>) -> Result<T, RpcError> {
    let s = raw.map_or("{}", RawValue::get);
    if !s.starts_with('{') {
        // serde would take a list by the order of the fields, which nobody
        // has promised
        return Err(RpcError::invalid_params(
            "params is an object: parameters go by their names",
        ));
    }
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

/// A call as a line. It may hold a secret.
fn request_line<P: Serialize>(
    id: u64,
    method: &str,
    params: &P,
) -> Result<Zeroizing<Vec<u8>>, ClientError> {
    let r = OutRequest {
        jsonrpc: "2.0",
        id,
        method,
        params,
    };
    let line = serde_json::to_vec(&r).map_err(|e| ClientError::Protocol(e.to_string()))?;
    let mut line = Zeroizing::new(line);
    line.push(b'\n');
    if line.len() > MAX_LINE {
        return Err(ClientError::Protocol("request too large".into()));
    }
    Ok(line)
}

/// What the answer to call `id` says.
fn read_answer(line: &[u8], id: u64) -> Result<Value, ClientError> {
    let r: InResponse =
        serde_json::from_slice(line).map_err(|e| ClientError::Protocol(e.to_string()))?;
    if r.id.as_u64() != Some(id) {
        return Err(ClientError::Protocol("response id mismatch".into()));
    }
    match (r.result, r.error) {
        (_, Some(e)) => Err(ClientError::Rpc(e)),
        (Some(r), None) => Ok(r),
        (None, None) => Err(ClientError::Protocol("response without result".into())),
    }
}

/// The rows of an answer that is a list ([`PageParams`]).
pub fn list_of(answer: &Value) -> &[Value] {
    let lists = answer.as_object().into_iter().flatten();
    let mut lists = lists.filter_map(|(_, v)| v.as_array());
    lists.next().map_or(&[], Vec::as_slice)
}

fn list_mut(answer: &mut Value) -> Option<&mut Vec<Value>> {
    let o = answer.as_object_mut()?;
    o.values_mut().find_map(Value::as_array_mut)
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

    /// Sends a line as it is. If it fails, inimd has not got it whole, and does
    /// nothing: so it is with a connection inimd has closed.
    pub fn send_line(&mut self, line: &[u8]) -> std::io::Result<()> {
        self.writer.write_all(line)
    }

    /// The next line of inimd, as it is.
    pub fn next_line(&mut self) -> Result<Vec<u8>, ClientError> {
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
        Ok(buf)
    }

    /// Sends one request and waits for its response.
    pub fn call<P: Serialize>(&mut self, method: &str, params: &P) -> Result<Value, ClientError> {
        let id = self.next_id;
        self.next_id += 1;
        self.send_line(&request_line(id, method, params)?)?;
        read_answer(&self.next_line()?, id)
    }

    /// A list from its beginning, page after page, up to `most` rows: the
    /// answer one page with all of them would be.
    pub fn list<P: Serialize>(
        &mut self,
        method: &str,
        params: &P,
        most: usize,
    ) -> Result<Value, ClientError> {
        let broken = |e: String| ClientError::Protocol(e);
        let mut p = serde_json::to_value(params).map_err(|e| broken(e.to_string()))?;
        let mut whole = Value::Null;
        loop {
            if most < usize::MAX {
                p["limit"] = Value::from(most - list_of(&whole).len());
            }
            let mut v = self.call(method, &p)?;
            let next = v["next"].clone();
            if let Some(whole) = list_mut(&mut whole) {
                let page = list_mut(&mut v).ok_or_else(|| broken("no list".into()))?;
                whole.append(page);
            } else {
                whole = v;
            }
            whole["next"] = next.clone();
            if next.is_null() || list_of(&whole).len() >= most {
                return Ok(whole);
            }
            p["after"] = next;
        }
    }

    pub fn hello(&mut self, token: &str, client: &str) -> Result<Value, ClientError> {
        let p = HelloParams {
            token: token.to_owned(),
            client: client.to_owned(),
            api_version: Some(API_VERSION),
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
            assert!(api::ERRORS.iter().any(|e| e.code == c));
            assert_ne!(rpc_code(c), -31000);
        }
    }

    /// AG20: the names of the errors are what they were, and those of Phase 6
    /// after them; the numbers of INIM's own lie outside the range JSON-RPC
    /// and MCP keep for themselves.
    #[test]
    fn ag20_error_numbers() {
        const NAMES: &str = "parse_error invalid_request method_not_found invalid_params internal
            unauthorized locked not_initialized already_initialized bad_secret
            rate_limited wrong_unlock_method keyfile_insecure identity_exists no_identity
            confirmation_required profile_header_invalid schema_too_new storage_integrity
            sqlcipher_unavailable unsupported storage io no_router refused not_found
            no_conversation ambiguous_conversation node_failed access_revoked engine
            permission_denied idempotency_conflict approval_required unavailable";
        let codes: Vec<&str> = api::ERRORS.iter().map(|e| e.code).collect();
        assert_eq!(codes, NAMES.split_whitespace().collect::<Vec<_>>());
        let standard = [-32700, -32600, -32601, -32602, -32603];
        for (c, want) in codes.iter().zip(standard) {
            assert_eq!(rpc_code(c), want, "{c}");
        }
        for c in &codes[standard.len()..] {
            let n = rpc_code(c);
            assert!(!(-32768..=-32000).contains(&n), "{c}: {n}");
        }
        for (c, n) in [
            ("locked", -31002),
            ("access_revoked", -31020),
            ("permission_denied", -31022),
            ("idempotency_conflict", -31023),
            ("approval_required", -31024),
            ("unavailable", -31025),
        ] {
            assert_eq!(rpc_code(c), n, "{c}");
        }
    }

    #[test]
    fn response_shapes() {
        let one = RawValue::from_string("1".into()).expect("raw");
        let ok = response_line(&one, Ok(serde_json::json!({"state":"locked"})));
        assert_eq!(
            std::str::from_utf8(&ok).expect("utf8"),
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"state\":\"locked\"}}\n"
        );
        let e = response_line(
            RawValue::NULL,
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
        let r = Request::read(br#"{"jsonrpc":"2.0","id":1,"method":"info","x":1}"#);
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

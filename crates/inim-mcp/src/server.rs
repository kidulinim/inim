//! The server: it hands a call of a tool to inimd and the answer back, as
//! inimd wrote it (ADR-015 §13). It knows nothing of its own but how long an
//! answer may be.
//!
//! Every kind of call has its connection: one for all that are answered at
//! once, one for each that waits, so that a wait can be ended by itself, one
//! that waits for all that is told without being asked ([`crate::events`]), and
//! one for a moment when the tools are listed, which may not wait for anything.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use inim_ipc::api::ERRORS;
use inim_ipc::program::{Again, End, Program};
use inim_ipc::{API_VERSION, RpcError};
use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, CustomRequest,
    CustomResult, DiscoverResult, ErrorCode, ExtensionCapabilities, Implementation, JsonObject,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{Value, json};
use tokio::sync::{Semaphore, oneshot};
use tokio_util::sync::CancellationToken;

use crate::events::{EXTENSION, Events};
use crate::shape;
use crate::tools::{self, FROM, Much, ToolSpec};

const NAME: &str = "inim-mcp";
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// So many waits of the tool at a time. A token has eight connections in all.
const MAX_WAITS: usize = 4;
/// How long one more waits for a place among them.
const MAKES_ROOM: Duration = Duration::from_secs(1);
/// How long a wait lasts if nothing is said, and how long at most: programs
/// give a call up after 60 s.
const WAIT_MS: u64 = 25_000;
const MAX_WAIT_MS: u64 = 50_000;
/// How long the list of tools waits for inimd: a program may show its user a
/// list within a second, and starts without the server after ten.
pub const LIST_WAIT: Duration = Duration::from_millis(500);
/// How long a program may keep that list.
const LIST_TTL_MS: u64 = 60_000;
/// When to try again, if there are too many waits or it was not the call's turn.
const RETRY_S: u64 = 5;

pub struct Inim {
    /// Never connected: the others are made of it.
    program: Program,
    /// All calls but those that wait, one after the other.
    calls: Arc<Mutex<Program>>,
    waits: Arc<Semaphore>,
    events: Events,
    /// The program at the other end has gone.
    gone: CancellationToken,
}

impl Inim {
    pub fn new(token: PathBuf, socket: PathBuf, gone: CancellationToken) -> Inim {
        let name = Arc::new(Mutex::new(format!("{NAME}/{VERSION}")));
        let program = Program::new(&token, &socket, &name);
        let calls = Arc::new(Mutex::new(program.another()));
        Inim {
            events: Events::new(calls.clone(), program.another(), gone.clone()),
            program,
            calls,
            waits: Arc::new(Semaphore::new(MAX_WAITS)),
            gone,
        }
    }

    /// What the token is for, if inimd says so soon.
    async fn rights(&self) -> Option<Vec<String>> {
        let mut p = self.program.another();
        let hello = tokio::task::spawn_blocking(move || p.connect(API_VERSION));
        let answer = tokio::time::timeout(LIST_WAIT, hello)
            .await
            .ok()?
            .ok()?
            .ok()?;
        let rights = answer["agent"]["rights"].as_array()?;
        let names = rights.iter().filter_map(|r| r["capability"].as_str());
        Some(names.map(str::to_owned).collect())
    }

    async fn call(
        &self,
        tool: &'static ToolSpec,
        args: JsonObject,
        ended: CancellationToken,
    ) -> Result<Value, RpcError> {
        let args = tool.check(args)?;
        if tool.method == "wait_events" {
            return self.wait(tool, args, ended).await;
        }
        let calls = self.calls.clone();
        blocking(move || {
            let mut p = calls.lock().unwrap_or_else(PoisonError::into_inner);
            if ended.is_cancelled() {
                // Whoever gave it up believes that nothing was done.
                let said = "given up before it was its turn";
                return Err(RpcError::unavailable("not_sent", said, RETRY_S));
            }
            answer(&mut p, tool, args, tool.again())
        })
        .await
    }

    /// Waits on a connection of its own. Whoever gives the wait up, or leaves,
    /// ends that connection, and inimd waits for nobody.
    async fn wait(
        &self,
        tool: &'static ToolSpec,
        mut args: JsonObject,
        ended: CancellationToken,
    ) -> Result<Value, RpcError> {
        // one that was given up a moment ago is about to make room
        let one = tokio::time::timeout(MAKES_ROOM, self.waits.acquire()).await;
        let Ok(Ok(_one)) = one else {
            let said = format!("{MAX_WAITS} waits run already: let one of them end");
            return Err(RpcError::retry_after("rate_limited", said, RETRY_S));
        };
        if !args.contains_key("last") {
            let ms = args.get("timeout_ms").map_or(Some(WAIT_MS), Value::as_u64);
            // what is no number inimd refuses
            if let Some(ms) = ms {
                args.insert("timeout_ms".into(), json!(ms.min(MAX_WAIT_MS)));
            }
        }
        let mut p = self.program.another();
        until_ended(
            move |say| {
                // nobody may be left to hear it
                let _ = say.send(p.end()?);
                answer(&mut p, tool, args, Again::Never)
            },
            either(&ended, &self.gone),
        )
        .await
    }
}

/// Runs what waits at inimd until it has an answer, or until `ended`: then the
/// connection ends whose end it has said, and with it the wait at inimd.
pub async fn until_ended(
    wait: impl FnOnce(oneshot::Sender<End>) -> Result<Value, RpcError> + Send + 'static,
    ended: impl Future<Output = ()>,
) -> Result<Value, RpcError> {
    let (say, said) = oneshot::channel();
    let job = blocking(move || wait(say));
    tokio::pin!(job);
    tokio::select! {
        a = &mut job => a,
        () = ended => {
            if let Ok(end) = said.await {
                end.now();
            }
            job.await
        }
    }
}

pub async fn either(a: &CancellationToken, b: &CancellationToken) {
    tokio::select! {
        () = a.cancelled() => {}
        () = b.cancelled() => {}
    }
}

/// Runs what waits for a socket beside everything else.
pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, RpcError> + Send + 'static,
) -> Result<T, RpcError> {
    let done = tokio::task::spawn_blocking(f).await;
    done.unwrap_or_else(|e| Err(RpcError::app("internal", e.to_string())))
}

/// The answer to a call, no longer than it may be.
fn answer(
    p: &mut Program,
    tool: &ToolSpec,
    mut args: JsonObject,
    again: Again,
) -> Result<Value, RpcError> {
    let from = args.remove(FROM).map_or(Some(0), |v| v.as_u64());
    let from = from.and_then(|n| usize::try_from(n).ok());
    loop {
        let params = Value::Object(args);
        let mut v = p.call(tool.method, &params, again)?;
        match tool.much {
            Much::Rights => shape::cut_rights(&mut v),
            Much::Text => from
                .and_then(|from| shape::cut_message(&mut v, from).ok())
                .ok_or_else(|| RpcError::invalid_params("the text has no such place: `from`"))?,
            Much::Rows(..) | Much::Nothing => shape::cut_all(&mut v),
        }
        let Value::Object(back) = params else {
            unreachable!("made of an object")
        };
        args = back;
        // not all of it fits: fewer rows, and the rest with the next call
        let rows = inim_ipc::list_of(&v).len();
        if shape::long(&v) <= shape::MAX_RESULT || rows < 2 || !tool.fewer(&mut args, rows / 2) {
            return Ok(v);
        }
    }
}

/// An error as a model reads it: INIM's words and what to do. Its numbers stay
/// here, since MCP gives some of them another meaning.
pub fn error_json(e: &RpcError) -> Value {
    let data = e.data.as_deref();
    let code = data.map_or("internal", |d| d.code.as_str());
    let mut o = json!({ "code": code, "message": e.message });
    if let Some(d) = data {
        for (name, value) in [("reason", &d.reason), ("needs", &d.needs)] {
            if let Some(v) = value {
                o[name] = json!(v);
            }
        }
        if let Some(s) = d.retry_after_s {
            o["retry_after_s"] = json!(s);
        }
    }
    if let Some(e) = ERRORS.iter().find(|e| e.code == code) {
        o["then"] = json!(e.then);
    }
    json!({ "error": o })
}

/// The answer twice: programs show their model the one or the other.
fn result(answer: Result<Value, RpcError>) -> CallToolResult {
    match answer {
        Ok(v) => CallToolResult::structured(v),
        Err(e) => CallToolResult::structured_error(error_json(&e)),
    }
}

impl ServerHandler for Inim {
    fn get_info(&self) -> ServerConfig {
        let tools = ServerCapabilities::builder().enable_tools().build();
        ServerConfig::new(tools)
            .with_server_info(Implementation::new(NAME, VERSION).with_title("INIM"))
            .with_instructions(tools::INSTRUCTIONS)
    }

    /// For whoever asks as since 2026-07-28, which is when there came to be
    /// extensions as this one needs them.
    async fn discover(
        &self,
        _context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, ErrorData> {
        let mut info = self.get_info();
        let events = ExtensionCapabilities::from([(EXTENSION.to_owned(), JsonObject::new())]);
        info.capabilities.extensions = Some(events);
        let versions = self.supported_protocol_versions().into_owned();
        Ok(DiscoverResult::from_server_info(versions, info))
    }

    async fn on_custom_request(
        &self,
        request: CustomRequest,
        context: RequestContext<RoleServer>,
    ) -> Result<CustomResult, ErrorData> {
        let method = request.method.clone();
        let none = || ErrorData::new(ErrorCode::METHOD_NOT_FOUND, method, None);
        let answer = self.events.answer(request, &context).await;
        answer.unwrap_or_else(|| Err(none()))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let rights = self.rights().await;
        let shown = tools::TOOLS.iter().filter(|t| t.is_for(rights.as_deref()));
        Ok(
            ListToolsResult::with_all_items(shown.map(ToolSpec::as_tool).collect())
                .with_ttl_ms(LIST_TTL_MS)
                .with_cache_scope(CacheScope::Private),
        )
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let Some(tool) = tools::by_name(&request.name) else {
            let name: String = request.name.chars().take(64).collect();
            return Err(ErrorData::invalid_params(
                format!("Unknown tool: {name}"),
                None,
            ));
        };
        let args = request.arguments.unwrap_or_default();
        Ok(result(self.call(tool, args, context.ct).await).into())
    }
}

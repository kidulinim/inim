//! The connection of a program that has a token of its own (ADR-015 §12,
//! §13). It is made when it is needed, and anew after a restart of inimd, with
//! the token that is then in the file. `inim agent` and `inim-mcp` have it; the
//! commands of `inim` with `--token-file` open one and say `hello` like them.

use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;

use crate::{Client, ClientError, HelloParams, RpcError, agents, read_answer, read_token};

/// When to try again, if there is no inimd.
const RETRY_S: u64 = 5;
/// How long a call may take. The longest are those that wait for events.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(120);

/// Why there is no connection.
#[derive(Debug, thiserror::Error)]
pub enum NoWay {
    /// The file with the token, or what is in it.
    #[error("{0}")]
    Token(String),
    #[error("{0}")]
    NotRunning(String),
    #[error(transparent)]
    Hello(#[from] ClientError),
}

/// The socket of the profile in `dir`, or of the one `inim` takes if nothing
/// is said. `None`: this user has no home.
pub fn socket_of(dir: Option<PathBuf>) -> Option<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let data = || match set("XDG_DATA_HOME") {
        Some(d) => Some(PathBuf::from(d)),
        None => set("HOME").map(|h| PathBuf::from(h).join(".local/share")),
    };
    let dir = dir.or_else(|| data().map(|d| d.join("inim/profiles/default")))?;
    Some(dir.join("inimd.sock"))
}

/// The token in `file`, if it has the form of an agent's: the owner's is not
/// used by mistake.
pub fn token_in(file: &Path) -> Result<zeroize::Zeroizing<String>, NoWay> {
    let no = |why: String| NoWay::Token(format!("{}: {why}", file.display()));
    let t = read_token(file).map_err(|e| no(e.to_string()))?;
    if !agents::is_token(&t) {
        return Err(no("this is not an agent's token".into()));
    }
    Ok(t)
}

/// Connects with the token in the file and says `hello`: the connection, and
/// what inimd answered.
pub fn connect(
    token: &Path,
    socket: &Path,
    mut hello: HelloParams,
) -> Result<(Client, Value), NoWay> {
    hello.token.push_str(&token_in(token)?);
    let mut c = Client::connect(socket, CALL_TIMEOUT)
        .map_err(|e| NoWay::NotRunning(format!("no inimd at {} ({e})", socket.display())))?;
    let answer = c.call("hello", &hello)?;
    Ok((c, answer))
}

/// When a call is made once more after its connection has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Again {
    /// Not at all: the connection may have been ended from here ([`End`]).
    Never,
    /// If it had not left.
    Unsent,
    /// Also if only its answer is missing: it does no harm twice.
    Unanswered,
}

/// One connection of a program.
#[derive(Debug)]
pub struct Program {
    token: PathBuf,
    socket: PathBuf,
    /// What the program calls itself.
    name: Arc<Mutex<String>>,
    client: Option<Client>,
}

impl Program {
    pub fn new(token: &Path, socket: &Path, name: &Arc<Mutex<String>>) -> Program {
        Program {
            token: token.to_owned(),
            socket: socket.to_owned(),
            name: name.clone(),
            client: None,
        }
    }

    /// One more connection of the same program.
    pub fn another(&self) -> Program {
        Program::new(&self.token, &self.socket, &self.name)
    }

    /// Connects anew. An error is the answer to the call that needed it: the
    /// one inimd gave (`unauthorized`, `locked`), or that there is none.
    pub fn connect(&mut self, version: u32) -> Result<Value, RpcError> {
        self.client = None;
        let name = self.name.lock().unwrap_or_else(PoisonError::into_inner);
        let hello = HelloParams {
            token: String::new(),
            client: name.clone(),
            api_version: Some(version),
        };
        drop(name);
        match connect(&self.token, &self.socket, hello) {
            Ok((c, answer)) => {
                self.client = Some(c);
                Ok(answer)
            }
            Err(NoWay::Hello(ClientError::Rpc(e))) => Err(e),
            Err(e) => Err(RpcError::unavailable("not_sent", e.to_string(), RETRY_S)),
        }
    }

    /// The answer to the call in `line`, as inimd wrote it. Of a call that had
    /// left when the connection ended nobody can say whether it was carried
    /// out, unless it may be made `again`.
    pub fn pass(&mut self, line: &[u8], again: Again) -> Result<Vec<u8>, RpcError> {
        let mut first = true;
        loop {
            if self.client.is_none() {
                self.connect(crate::API_VERSION)?;
            }
            let Some(c) = &mut self.client else {
                return Err(RpcError::unavailable("not_sent", "no connection", RETRY_S));
            };
            let (e, sent) = match c.send_line(line) {
                Err(e) => (ClientError::Io(e), false),
                Ok(()) => match c.next_line() {
                    Ok(answer) => return Ok(answer),
                    Err(e) => (e, true),
                },
            };
            self.client = None;
            let once_more = match again {
                Again::Never => false,
                Again::Unsent => !sent,
                Again::Unanswered => true,
            };
            if !first || !once_more {
                let reason = if sent { "connection_lost" } else { "not_sent" };
                return Err(RpcError::unavailable(reason, e.to_string(), RETRY_S));
            }
            first = false;
        }
    }

    /// Makes a call and reads its answer.
    pub fn call(&mut self, method: &str, params: &Value, again: Again) -> Result<Value, RpcError> {
        let line = crate::request_line(1, method, params)
            .map_err(|e| RpcError::invalid_params(e.to_string()))?;
        let line = self.pass(&line, again)?;
        read_answer(&line, 1).map_err(|e| match e {
            ClientError::Rpc(e) => e,
            e => RpcError::unavailable("connection_lost", e.to_string(), RETRY_S),
        })
    }

    /// Connects, if there is no connection, and gives what ends it from
    /// elsewhere.
    pub fn end(&mut self) -> Result<End, RpcError> {
        if self.client.is_none() {
            self.connect(crate::API_VERSION)?;
        }
        let s = self.client.as_ref().map(|c| c.writer.try_clone());
        match s {
            Some(Ok(s)) => Ok(End(s)),
            _ => Err(RpcError::unavailable("not_sent", "no connection", RETRY_S)),
        }
    }
}

/// Ends a connection: whoever waits for an answer on it hears so at once.
#[derive(Debug)]
pub struct End(UnixStream);

impl End {
    pub fn now(&self) {
        // one that has ended already has nobody waiting on it
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

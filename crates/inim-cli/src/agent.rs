//! `inim agent`: the API over standard input and output, for a program that
//! has a token of its own and does not want to deal with sockets (ADR-015
//! §12). A line in is a call, a line out an answer, as at the socket.
//!
//! There are two connections to inimd: one for `wait_events`, which waits up
//! to a minute, one for everything else. So answers may come in another order
//! than the calls; the `id` says which is which. The program needs no `hello`:
//! this one knows the token, and connects again after a restart of inimd.

use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Mutex, PoisonError};

use inim_ipc::{
    API_VERSION, Client, ClientError, HelloParams, MAX_LINE, NoCall, Request, RpcError,
    method_spec, parse_params, response_line,
};
use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::{Fail, connect_agent, token_in};

/// Calls that wait here while inimd is busy with another; a program that
/// writes more waits itself.
const WAITING: usize = 16;
/// When to try again, if there is no inimd.
const RETRY_S: u64 = 5;

/// What a program calls itself, until it says `hello`.
const NAME: &str = concat!("inim-agent/", env!("CARGO_PKG_VERSION"));

/// `hello`, as it is said here.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Greeting {
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    client: Option<String>,
    #[serde(default)]
    api_version: Option<u32>,
}

/// One connection to inimd, made when it is needed.
struct Way<'a> {
    token: &'a Path,
    socket: &'a Path,
    /// What the program calls itself.
    name: &'a Mutex<String>,
    client: Option<Client>,
}

impl Way<'_> {
    /// Connects anew. An error is the answer to the call that needed it: the
    /// one inimd gave (`unauthorized`, `locked`), or that there is none.
    fn connect(&mut self, version: u32) -> Result<Value, RpcError> {
        self.client = None;
        let name = self.name.lock().unwrap_or_else(PoisonError::into_inner);
        let hello = HelloParams {
            token: String::new(),
            client: name.clone(),
            api_version: Some(version),
        };
        drop(name);
        match connect_agent(self.token, self.socket, hello) {
            Ok((c, answer)) => {
                self.client = Some(c);
                Ok(answer)
            }
            Err(Fail::Rpc(e)) => Err(e),
            Err(e) => Err(RpcError::unavailable("not_sent", e.said(), RETRY_S)),
        }
    }

    /// The answer to a call, as inimd wrote it.
    fn pass(&mut self, call: &Call) -> Result<Vec<u8>, RpcError> {
        // what changes nothing can be asked for twice
        let harmless = method_spec(&call.request.method).is_none_or(|m| !m.mutating);
        let mut again = true;
        loop {
            if self.client.is_none() {
                self.connect(API_VERSION)?;
            }
            let Some(c) = &mut self.client else {
                return Err(RpcError::unavailable("not_sent", "no connection", RETRY_S));
            };
            let (e, sent) = match c.send_line(&call.line) {
                Err(e) => (ClientError::Io(e), false),
                Ok(()) => match c.next_line() {
                    Ok(answer) => return Ok(answer),
                    Err(e) => (e, true),
                },
            };
            self.client = None;
            if !again || (sent && !harmless) {
                let reason = if sent { "connection_lost" } else { "not_sent" };
                return Err(RpcError::unavailable(reason, e.to_string(), RETRY_S));
            }
            again = false;
        }
    }

    /// `hello` over this program: a new connection, with the token it has.
    fn hello(&mut self, r: &Request) -> Result<Value, RpcError> {
        let g: Greeting = parse_params(r.params.as_deref())?;
        if g.token.is_some() {
            return Err(RpcError::invalid_params(
                "inim agent has its token: hello without one",
            ));
        }
        if let Some(name) = g.client {
            *self.name.lock().unwrap_or_else(PoisonError::into_inner) = name;
        }
        self.connect(g.api_version.unwrap_or(API_VERSION))
    }

    /// Answers one call after another, until there are no more.
    fn serve(mut self, calls: &Receiver<Call>, out: &Mutex<impl Write>) {
        for call in calls {
            let id = &call.request.id;
            let line = if call.request.method == "hello" {
                response_line(id, self.hello(&call.request))
            } else {
                self.pass(&call)
                    .unwrap_or_else(|e| response_line(id, Err(e)))
            };
            say(out, &line);
        }
    }
}

struct Call {
    request: Request,
    line: Vec<u8>,
}

/// Writes a line. Without a reader there is nothing left to do here.
fn say(out: &Mutex<impl Write>, line: &[u8]) {
    let mut out = out.lock().unwrap_or_else(PoisonError::into_inner);
    if out.write_all(line).and_then(|()| out.flush()).is_err() {
        std::process::exit(1);
    }
}

/// The next line with its end, or what is wrong with it; `None`: that was all.
fn next(input: &mut impl BufRead) -> std::io::Result<Option<Result<Vec<u8>, RpcError>>> {
    let mut line = Vec::new();
    let n = input
        .by_ref()
        .take(MAX_LINE as u64)
        .read_until(b'\n', &mut line)?;
    if n == 0 {
        return Ok(None);
    }
    if line.last() == Some(&b'\n') {
        return Ok(Some(Ok(line)));
    }
    if n < MAX_LINE {
        // the last one, without its end
        line.push(b'\n');
        return Ok(Some(Ok(line)));
    }
    // the rest of it is nobody's call
    while !input.fill_buf()?.is_empty() {
        let rest = input.fill_buf()?;
        let end = rest.iter().position(|b| *b == b'\n');
        let n = end.map_or(rest.len(), |i| i + 1);
        input.consume(n);
        if end.is_some() {
            break;
        }
    }
    Ok(Some(Err(RpcError::invalid_request(format!(
        "a call is a line of at most {MAX_LINE} bytes"
    )))))
}

/// Serves the program at `input` and `out` until it says no more and all its
/// calls are answered.
pub fn run(
    token: &Path,
    socket: &Path,
    mut input: impl BufRead,
    out: impl Write + Send,
) -> Result<(), Fail> {
    let (name, out) = (Mutex::new(NAME.to_owned()), Mutex::new(out));
    let way = || Way {
        token,
        socket,
        name: &name,
        client: None,
    };
    // a token that is none is said once, and not with every call
    token_in(token)?;
    let mut first = way();
    if let Err(e) = first.connect(API_VERSION)
        && e.app_code() == Some("unauthorized")
    {
        return Err(Fail::Rpc(e));
    }
    let out = &out;
    std::thread::scope(|s| {
        let (calls, taken) = sync_channel(WAITING);
        s.spawn(move || first.serve(&taken, out));
        let (waits, taken) = sync_channel(WAITING);
        let second = way();
        s.spawn(move || second.serve(&taken, out));
        while let Some(line) = next(&mut input)? {
            let read = line
                .map_err(|e| NoCall::Wrong(RawValue::NULL.to_owned(), e))
                .and_then(|line| Request::read(&line).map(|request| Call { request, line }));
            match read {
                Ok(c) if c.request.method == "wait_events" => waits.send(c),
                Ok(c) => calls.send(c),
                Err(NoCall::Wrong(id, e)) => {
                    say(out, &response_line(&id, Err(e)));
                    Ok(())
                }
                Err(NoCall::Notification(_)) => {
                    eprintln!("inim: a call without an id has no answer, and nothing was done");
                    Ok(())
                }
            }
            // it takes them as long as they are given to it
            .map_err(|_| std::io::Error::other("nobody takes the calls"))?;
        }
        Ok(())
    })
    .map_err(|e: std::io::Error| Fail::Other(format!("standard input: {e}")))
}

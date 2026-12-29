//! inim-mcp: INIM for programs that speak MCP (spec §10.4, ADR-015 §13). One
//! server on standard input and output, for one token. It is a client of
//! inimd's socket like any other, so it can do what its token may do and
//! nothing else, and it opens nothing to the network.

mod events;
mod server;
mod shape;
mod tools;

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::ExitCode;
use std::task::{Context, Poll};

use clap::Parser;
use inim_ipc::{MAX_LINE, program};
use rmcp::ServiceExt;
use rmcp::service::ServerInitializeError;
use rmcp::transport::async_rw::AsyncRwTransport;
use tokio::io::{AsyncRead, ReadBuf, Stdin};
use tokio_util::sync::CancellationToken;

/// What a program may write in a line: the longest call of INIM's with every
/// character of its text escaped.
const MAX_INPUT: usize = 2 * MAX_LINE;

#[derive(Debug, Parser)]
#[command(
    name = "inim-mcp",
    version,
    about = "INIM as tools of an AI program: an MCP server on standard input and output"
)]
struct Args {
    /// The file with the agent's token (inim agents create … --token-file).
    #[arg(long, env = "INIM_TOKEN_FILE", value_name = "FILE")]
    token_file: PathBuf,
    /// The agent socket (inimd --agent-socket) instead of the profile's own.
    #[arg(long, env = "INIM_SOCKET", value_name = "PATH")]
    socket: Option<PathBuf>,
    /// Profile directory (default: $XDG_DATA_HOME/inim/profiles/default).
    #[arg(long, env = "INIM_PROFILE", value_name = "DIR")]
    profile: Option<PathBuf>,
}

/// Standard input, which says when it ends: nobody waits for an answer then.
struct Input {
    from: Stdin,
    gone: CancellationToken,
}

impl AsyncRead for Input {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let read = Pin::new(&mut self.from).poll_read(cx, buf);
        let goes_on = match &read {
            Poll::Pending => true,
            Poll::Ready(r) => r.is_ok() && buf.filled().len() > before,
        };
        if !goes_on {
            self.gone.cancel();
        }
        read
    }
}

/// Whether the owner's own token lies open to this program: then so it does to
/// whatever runs beside it as the same user, and the rights of an agent's
/// token hold none of that back (ADR-015 §1).
fn is_beside_the_owners(socket: &Path) -> bool {
    std::fs::File::open(socket.with_file_name("ipc.token")).is_ok()
}

async fn serve(token: PathBuf, socket: PathBuf) -> Result<(), String> {
    let gone = CancellationToken::new();
    let input = Input {
        from: tokio::io::stdin(),
        gone: gone.clone(),
    };
    let transport =
        AsyncRwTransport::new(input, tokio::io::stdout()).with_max_line_length(MAX_INPUT);
    let inim = server::Inim::new(token, socket, gone);
    match inim.serve(transport).await {
        Ok(running) => running.waiting().await.map(drop).map_err(|e| e.to_string()),
        // it left before it said anything
        Err(ServerInitializeError::ConnectionClosed(_)) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

fn run(args: Args) -> Result<(), String> {
    let socket = args.socket.or_else(|| program::socket_of(args.profile));
    let socket = socket.ok_or("no --socket, no --profile and no $HOME or $XDG_DATA_HOME")?;
    // said once and at once, and not with every call
    program::token_in(&args.token_file).map_err(|e| e.to_string())?;
    if is_beside_the_owners(&socket) {
        eprintln!(
            "inim-mcp: this user can read the owner's token too. A program with a shell or file \
             tools is not held back by the rights of its own: see \"Where it runs\" in \
             docs/agent-guide.md"
        );
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let end = runtime.block_on(serve(args.token_file, socket));
    // a call that inimd has not answered yet is not waited for
    runtime.shutdown_background();
    end
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("inim-mcp: {e}");
            ExitCode::from(2)
        }
    }
}

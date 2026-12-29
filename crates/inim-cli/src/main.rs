//! `inim` — thin client of the owner daemon (spec §10.2; AC-P2-D02).
//!
//! The CLI never opens the database (§3): it reads the owner token, talks
//! JSON-RPC to `inimd` over the profile's socket and prints the result.
//! Secrets are read from the terminal (hidden) or, for scripts and agents,
//! from stdin; never from the command line (argv is visible to other users
//! of the host).
//!
//! With `--token-file` the CLI is an agent's (ADR-015): it uses that token,
//! may do what the token may, and never touches the owner's.
//!
//! Exit status: 0 ok · 1 error reported by the daemon · 2 usage ·
//! 3 daemon not running / unreachable · 4 confirmation not given.

mod agent;
mod agents;
mod approvals;
mod describe;
mod transit;

use std::io::{BufRead, IsTerminal, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand, ValueEnum};
use inim_ipc::program::{CALL_TIMEOUT, NoWay};
use inim_ipc::unseen::unseen;
use inim_ipc::{
    API_VERSION, BoxReadingParams, BoxScreenParams, Client, ClientError, DescribeParams,
    EnrollmentParams, ExportIdentityParams, HelloParams, IdParams, ImportIdentityParams,
    InitializeParams, InviteAcceptParams, InviteCreateParams, LinkCreateParams, MAX_EVENTS,
    MAX_WAIT_MS, MessageParams, MessagesParams, NoParams, NpubParams, OfferPolicyParams,
    ReadParams, ReceiptsPolicyParams, RejectParams, RenameParams, RequestParams, SearchStartParams,
    SendParams, UnlockParams, UriParams, WaitEventsParams, list_of,
};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::agents::AgentsCmd;
use crate::approvals::ApprovalsCmd;
use crate::transit::TransitCmd;

/// Every row of a list.
const ALL: usize = usize::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    Text,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Mode {
    Passphrase,
    Keyfile,
    Fd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Platform {
    Headless,
    Desktop,
}

#[derive(Debug, Parser)]
#[command(
    name = "inim",
    version,
    about = "INIM command-line client (talks to inimd)"
)]
struct Cli {
    /// Profile directory (default: $XDG_DATA_HOME/inim/profiles/default).
    #[arg(long, env = "INIM_PROFILE", global = true)]
    profile: Option<PathBuf>,
    /// Output format.
    #[arg(long, value_enum, default_value_t = Format::Text, global = true)]
    format: Format,
    /// Be the agent whose token is in this file. With `agents create`: write
    /// the new token there.
    #[arg(long, env = "INIM_TOKEN_FILE", value_name = "FILE", global = true)]
    token_file: Option<PathBuf>,
    /// The agent socket (inimd --agent-socket) instead of the profile's own;
    /// with --token-file.
    #[arg(long, env = "INIM_SOCKET", value_name = "PATH", global = true)]
    socket: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Start, stop or query the owner daemon.
    Daemon {
        #[command(subcommand)]
        action: DaemonCmd,
    },
    /// Create the profile (database, header, unlock mode).
    Init {
        /// Unlock mode (spec §9.3). keyfile/fd are for headless and agent profiles.
        #[arg(long, value_enum, default_value_t = Mode::Passphrase)]
        unlock: Mode,
        /// keyfile/fd: absolute path of the key file to create (mode 0600).
        #[arg(long)]
        keyfile: Option<PathBuf>,
        /// Idle auto-lock in seconds (0 = never). Default: 900 for passphrase, 0 otherwise.
        #[arg(long)]
        lock_timeout: Option<u64>,
        /// Read the passphrase from the first line of stdin instead of the terminal.
        #[arg(long)]
        passphrase_stdin: bool,
    },
    /// Unlock the profile.
    Unlock {
        /// Read the passphrase from the first line of stdin.
        #[arg(long)]
        passphrase_stdin: bool,
        /// Send the content of this key file (fd mode, or keyfile mode after a lock).
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Lock the profile (close the database, drop key material).
    Lock,
    /// App, profile, unlock mode, identity, storage, transport, transit, groups.
    Info,
    /// Identity: show, generate, import (nsec), export (confirmed).
    Identity {
        #[command(subcommand)]
        action: IdentityCmd,
    },
    /// Recent security-relevant actions (no secrets).
    Audit {
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// The API for a program with a token: JSON-RPC 2.0, a call a line, over
    /// standard input and output. It says `hello` itself, and connects again
    /// after a restart of inimd (docs/agent-guide.md).
    Agent,
    /// What programs can call: all methods, or how to call those named. With
    /// `--format json` the document programs read (OpenRPC).
    Describe { methods: Vec<String> },
    /// One-time invitations: create, list, preview, accept, status.
    Invite {
        #[command(subcommand)]
        action: InviteCmd,
    },
    /// Requests waiting for my decision (ask invitations, link queues, my box).
    Requests {
        #[command(subcommand)]
        action: RequestsCmd,
    },
    /// Public contact links (multi-use, revocable).
    Link {
        #[command(subcommand)]
        action: LinkCmd,
    },
    /// Look for a person by npub: leaves a contact request in that person's box.
    Search {
        #[command(subcommand)]
        action: SearchCmd,
    },
    /// My own box: whoever knows my npub can leave a contact request there.
    Box {
        #[command(subcommand)]
        action: BoxCmd,
    },
    /// Contacts: list, rename, revoke, SAS, block.
    Contacts {
        #[command(subcommand)]
        action: ContactsCmd,
    },
    /// Send a text to a contact (npub) or a group (id).
    Send {
        /// A contact's npub1… (its 1:1 conversation) or a group id (hex).
        #[arg(long)]
        to: String,
        /// The text (or --stdin).
        #[arg(long, conflicts_with = "stdin")]
        text: Option<String>,
        /// Read the text from stdin (up to 256 KiB).
        #[arg(long)]
        stdin: bool,
        /// Your own name for this text (1 … 128 characters): the same command
        /// again within seven days sends nothing and shows where the message
        /// stands. Without it, every command is a new message.
        #[arg(long, value_name = "KEY")]
        idempotency_key: Option<String>,
        /// The text it answers, by its id: one of the same conversation
        /// (`inim messages --ids`).
        #[arg(long, value_name = "MESSAGE")]
        reply_to: Option<String>,
    },
    /// Take back a message of mine: it goes to nobody any more. Whoever has
    /// it keeps it.
    Withdraw {
        /// The conversation (npub or group id).
        conv: String,
        /// The message's id: `inim send` shows it, and `inim messages --ids`.
        message: String,
    },
    /// Send a message of mine that failed once more, to whom it failed at.
    Resend {
        /// The conversation (npub or group id).
        conv: String,
        /// The message's id: `inim send` shows it, and `inim messages --ids`.
        message: String,
    },
    /// Messages of a conversation (npub or group id), oldest first: the last
    /// ones, or those before or after a place in it.
    Messages {
        conv: String,
        /// At most 200.
        #[arg(long, default_value_t = 50)]
        limit: u32,
        /// Those before this place; what is above them says where to go on.
        #[arg(long, value_name = "PLACE", conflicts_with = "after")]
        before: Option<u64>,
        /// Those after this place.
        #[arg(long, value_name = "PLACE")]
        after: Option<u64>,
        /// Show the id of each message.
        #[arg(long)]
        ids: bool,
    },
    /// I have read a conversation, up to a message or to its end.
    Read {
        conv: String,
        /// The last one I read: its id (`inim messages --ids`).
        message: Option<String>,
    },
    /// Whether contacts are told what I have read: `on` or `off` (as it is
    /// until you say otherwise). Off, I am not told what they read either.
    Receipts {
        receipts: Option<String>,
        /// For this contact alone; `default`: as for all.
        #[arg(long, value_name = "NPUB", requires = "receipts")]
        contact: Option<String>,
    },
    /// What happened: the last events, those after a number, or each as it
    /// comes.
    Events {
        /// The last so many: 0 … 1000 (default 50).
        #[arg(long, value_name = "N", conflicts_with = "since",
              value_parser = clap::value_parser!(u32).range(..=i64::from(MAX_EVENTS)))]
        last: Option<u32>,
        /// Those after this number.
        #[arg(long, value_name = "N")]
        since: Option<u64>,
        /// Which log the number is from: `run` in the JSON output.
        #[arg(long, value_name = "ID", requires = "since")]
        run: Option<String>,
        /// When there is none, wait so long for one; without --since for the
        /// next one that comes.
        #[arg(long, value_name = "SECONDS", conflicts_with = "last")]
        wait: Option<u64>,
        /// Print each as it comes, one per line, until interrupted; goes on
        /// after the profile was locked or inimd started again.
        #[arg(long, conflicts_with = "wait")]
        follow: bool,
    },
    /// Transport offers (Destination migration): policy, list, accept, refuse.
    Offers {
        #[command(subcommand)]
        action: OffersCmd,
    },
    /// Programs with a token and rights of their own: create, list, grant,
    /// revoke, renew.
    Agents {
        #[command(subcommand)]
        action: AgentsCmd,
    },
    /// What waits for a yes: contact requests, transport offers, and calls of
    /// agents whose rights ask.
    Approvals {
        #[command(subcommand)]
        action: ApprovalsCmd,
    },
    /// Whether my router relays other people's traffic, and how much of it.
    Transit {
        #[command(subcommand)]
        action: TransitCmd,
    },
}

#[derive(Debug, Subcommand)]
enum InviteCmd {
    /// A one-time invitation; prints its inim://i/… URI.
    Create {
        /// Lifetime: 600, 10m, 24h, 7d (default 10m; at most 7d).
        #[arg(long, value_parser = parse_ttl)]
        ttl: Option<u64>,
        /// Accept the first request without asking (off by default).
        #[arg(long)]
        auto_accept: bool,
        /// A name hint the invitee sees (unverified).
        #[arg(long)]
        name: Option<String>,
    },
    /// My one-time invitations.
    List,
    /// What an invitation URI says, before using it.
    Preview { uri: String },
    /// Use an invitation: the request goes to its inviter.
    Accept {
        uri: String,
        /// My name as the inviter will see it (unverified).
        #[arg(long)]
        name: Option<String>,
        /// A short note to the inviter (unverified).
        #[arg(long)]
        note: Option<String>,
        /// The inviter is a contact already and has me no more: when it
        /// accepts, it takes the place of the contact I have, and our
        /// conversation until now is only read.
        #[arg(long)]
        again: bool,
    },
    /// Revoke one of my one-time invitations before it is used.
    Revoke { id: String },
    /// The state of my invitation <id>, or with --inviter of my request on theirs.
    Status {
        id: String,
        #[arg(long)]
        inviter: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum RequestsCmd {
    /// Requests waiting for my decision.
    List,
    /// Accept a request.
    Accept { id: String, npub: String },
    /// Reject a request (nothing is sent to its sender).
    Reject { id: String, npub: String },
    /// Reject a request and block its sender.
    Block { id: String, npub: String },
}

#[derive(Debug, Subcommand)]
enum LinkCmd {
    /// A public link; prints its inim://i/… URI.
    Create {
        /// Lifetime (600, 10m, 24h, 7d); default: until revoked.
        #[arg(long, value_parser = parse_ttl)]
        ttl: Option<u64>,
        #[arg(long)]
        name: Option<String>,
    },
    /// My public links and their queues.
    List,
    /// Revoke a link.
    Revoke { id: String },
}

#[derive(Debug, Subcommand)]
enum SearchCmd {
    /// Leave a request; it stays until it is answered, withdrawn or over.
    Start {
        npub: String,
        /// Lifetime: 24h, 7d, 30d (default 30d; at most 365d).
        #[arg(long, value_parser = parse_ttl)]
        ttl: Option<u64>,
        /// My name as that person will see it (unverified).
        #[arg(long)]
        name: Option<String>,
        /// A few words to that person (unverified).
        #[arg(long)]
        note: Option<String>,
        /// That person is a contact already and has me no more: when it
        /// answers, it takes the place of the contact I have, and our
        /// conversation until now is only read.
        #[arg(long)]
        again: bool,
    },
    /// The people I look for.
    List,
    /// That person is online now as well: my request goes out again at once.
    Now { id: String },
    /// Stop looking for a person.
    Withdraw { id: String },
}

#[derive(Debug, Subcommand)]
enum BoxCmd {
    /// Show or set whether the box is read by itself: off (nobody finds me by
    /// npub), daily, or hourly (only for a node that runs around the clock).
    Reading { reading: Option<String> },
    /// Somebody is leaving me a request now: read the box at once and every
    /// two minutes for a quarter of an hour (see `inim requests list`).
    Watch {
        /// Stop it.
        #[arg(long)]
        stop: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ContactsCmd {
    /// My contacts.
    List,
    /// Set a contact's petname (local only).
    Rename { npub: String, petname: String },
    /// Revoke a contact's access; the typed result follows (`revocation`).
    Revoke { npub: String },
    /// The typed result of a revocation.
    Revocation { npub: String },
    /// The six digits to compare by voice with a new contact.
    Sas { npub: String },
    /// Block an npub (a contact is revoked too).
    Block { npub: String },
    /// Unblock an npub.
    Unblock { npub: String },
    /// Blocked npubs.
    Blocked,
}

#[derive(Debug, Subcommand)]
enum OffersCmd {
    /// Show or set the policy (auto, ask, never).
    Policy { policy: Option<String> },
    /// Offers waiting for my decision.
    List,
    /// Accept an offer.
    Accept { npub: String },
    /// Refuse an offer.
    Refuse { npub: String },
}

/// `600`, `10m`, `24h`, `7d` → seconds.
fn parse_ttl(s: &str) -> Result<u64, String> {
    let s = s.trim();
    let (num, mul) = match s.char_indices().last() {
        Some((i, 's')) => (&s[..i], 1),
        Some((i, 'm')) => (&s[..i], 60),
        Some((i, 'h')) => (&s[..i], 3600),
        Some((i, 'd')) => (&s[..i], 86_400),
        _ => (s, 1),
    };
    let n: u64 = num
        .parse()
        .map_err(|_| format!("{s:?}: a number with s, m, h or d"))?;
    n.checked_mul(mul)
        .filter(|v| *v > 0)
        .ok_or_else(|| format!("{s:?}: out of range"))
}

/// Largest text `inim send --stdin` reads (the node's payload limit).
const MAX_TEXT: u64 = 256 * 1024;

#[derive(Debug, Subcommand)]
enum DaemonCmd {
    /// Start inimd for this profile in the background (log: <profile>/inimd.log).
    Start {
        #[arg(long, value_enum, default_value_t = Platform::Headless)]
        platform: Platform,
        #[command(flatten)]
        router: RouterFlags,
        /// A second socket, for agents under another user or in a container:
        /// an absolute path in a directory of yours that nobody else can
        /// write to.
        #[arg(long, value_name = "PATH")]
        agent_socket: Option<PathBuf>,
        /// Who may connect there besides you: a group, by name or number.
        #[arg(long, value_name = "GROUP")]
        agent_socket_group: Option<String>,
    },
    /// Lock the profile and stop inimd.
    Stop,
    /// Is inimd running for this profile, and in which state?
    Status,
}

/// Router options handed to inimd (see `inimd --help`).
#[derive(Debug, Clone, Default, clap::Args)]
struct RouterFlags {
    /// The INIM fork's i2pd binary; inimd runs it once the profile is initialized.
    #[arg(long, value_name = "PATH")]
    router: Option<PathBuf>,
    /// The router's certificates directory (default: certificates/ next to it).
    #[arg(long, value_name = "DIR")]
    router_certs: Option<PathBuf>,
    /// First peers from a local bundle (.su3 or .zip) instead of the reseed servers.
    #[arg(long, value_name = "FILE")]
    reseed_file: Option<PathBuf>,
    /// Reach the reseed servers through http://host:port or socks://host:port.
    #[arg(long, value_name = "URL")]
    reseed_proxy: Option<String>,
    /// Use a router inimd does not run: its I2CP socket (with --router-control).
    #[arg(long, value_name = "PATH")]
    router_i2cp: Option<PathBuf>,
    /// That router's control socket (with --router-i2cp).
    #[arg(long, value_name = "PATH")]
    router_control: Option<PathBuf>,
}

impl RouterFlags {
    fn args(&self) -> Vec<std::ffi::OsString> {
        let mut v = Vec::new();
        let mut push = |flag: &str, val: Option<std::ffi::OsString>| {
            if let Some(val) = val {
                v.push(flag.into());
                v.push(val);
            }
        };
        push("--router", self.router.clone().map(Into::into));
        push("--router-certs", self.router_certs.clone().map(Into::into));
        push("--reseed-file", self.reseed_file.clone().map(Into::into));
        push("--reseed-proxy", self.reseed_proxy.clone().map(Into::into));
        push("--router-i2cp", self.router_i2cp.clone().map(Into::into));
        push(
            "--router-control",
            self.router_control.clone().map(Into::into),
        );
        v
    }
}

#[derive(Debug, Subcommand)]
enum IdentityCmd {
    /// Show the npub.
    Show,
    /// Create a new identity (once per profile).
    Generate,
    /// Import an existing nsec (once per profile). Read from the terminal, or stdin with --stdin.
    Import {
        #[arg(long)]
        stdin: bool,
    },
    /// Print the nsec. Needs --confirm, or typing EXPORT at the terminal.
    Export {
        #[arg(long)]
        confirm: bool,
    },
}

#[derive(Debug)]
enum Fail {
    Usage(String),
    NotRunning(String),
    Rpc(inim_ipc::RpcError),
    NotConfirmed,
    /// The connection ended before the answer.
    Lost(String),
    Other(String),
}

impl Fail {
    fn said(&self) -> String {
        match self {
            Fail::Rpc(r) => r.to_string(),
            Fail::NotConfirmed => "export not confirmed (use --confirm or type EXPORT)".to_owned(),
            Fail::Usage(m) | Fail::NotRunning(m) | Fail::Lost(m) | Fail::Other(m) => m.clone(),
        }
    }
}

impl From<ClientError> for Fail {
    fn from(e: ClientError) -> Self {
        match e {
            ClientError::Connect(e) => Fail::NotRunning(e.to_string()),
            ClientError::Rpc(r) => Fail::Rpc(r),
            other => Fail::Lost(other.to_string()),
        }
    }
}

impl From<NoWay> for Fail {
    fn from(e: NoWay) -> Self {
        match e {
            NoWay::Token(e) => Fail::Other(e),
            NoWay::NotRunning(e) => Fail::NotRunning(e),
            NoWay::Hello(e) => e.into(),
        }
    }
}

const CLIENT_NAME: &str = concat!("inim-cli/", env!("CARGO_PKG_VERSION"));

fn profile_dir(cli: &Cli) -> Result<PathBuf, Fail> {
    cli.profile
        .clone()
        .or_else(inim_core::profile::default_profile_dir)
        .ok_or_else(|| Fail::Usage("no --profile and no $HOME / $XDG_DATA_HOME".into()))
}

/// Who this client is: the owner of a profile, or an agent.
enum Access {
    Owner(PathBuf),
    Agent { token: PathBuf, socket: PathBuf },
}

impl Access {
    fn of(cli: &Cli) -> Result<Access, Fail> {
        // `agents create` writes its token there
        let creates = matches!(
            cli.cmd,
            Cmd::Agents {
                action: AgentsCmd::Create { .. }
            }
        );
        let owners = matches!(cli.cmd, Cmd::Agents { .. } | Cmd::Daemon { .. });
        match (&cli.token_file, &cli.socket) {
            (Some(_), None) if creates => Ok(Access::Owner(profile_dir(cli)?)),
            (None, None) => Ok(Access::Owner(profile_dir(cli)?)),
            _ if owners => Err(Fail::Usage(
                "only the owner starts inimd and makes agents: without --token-file and --socket"
                    .into(),
            )),
            // the owner's token goes to no other socket than its own
            (None, Some(_)) => Err(Fail::Usage("--socket needs --token-file".into())),
            (Some(token), Some(socket)) => Ok(Access::Agent {
                token: token.clone(),
                socket: socket.clone(),
            }),
            (Some(token), None) => Ok(Access::Agent {
                token: token.clone(),
                socket: inim_core::ProfilePaths::new(profile_dir(cli)?).socket(),
            }),
        }
    }

    fn connect(&self) -> Result<Client, Fail> {
        match self {
            Access::Owner(dir) => connect(dir),
            Access::Agent { token, socket } => {
                let hello = HelloParams {
                    token: String::new(),
                    client: CLIENT_NAME.to_owned(),
                    api_version: Some(API_VERSION),
                };
                Ok(inim_ipc::program::connect(token, socket, hello)?.0)
            }
        }
    }
}

fn connect(dir: &Path) -> Result<Client, Fail> {
    let paths = inim_core::ProfilePaths::new(dir);
    let token = inim_ipc::read_token(&paths.token()).map_err(|e| {
        Fail::NotRunning(format!(
            "no daemon token for {} ({e}); start it with `inim daemon start`",
            dir.display()
        ))
    })?;
    let mut c = Client::connect(&paths.socket(), CALL_TIMEOUT).map_err(|e| {
        Fail::NotRunning(format!(
            "inimd is not reachable for {} ({e}); start it with `inim daemon start`",
            dir.display()
        ))
    })?;
    c.hello(&token, CLIENT_NAME)?;
    Ok(c)
}

fn read_secret_line_stdin() -> Result<Zeroizing<String>, Fail> {
    let mut s = Zeroizing::new(String::new());
    std::io::stdin()
        .lock()
        .read_line(&mut s)
        .map_err(|e| Fail::Other(format!("stdin: {e}")))?;
    let t = Zeroizing::new(s.trim_end_matches(['\n', '\r']).to_owned());
    if t.is_empty() {
        return Err(Fail::Usage("empty input on stdin".into()));
    }
    Ok(t)
}

fn prompt_hidden(prompt: &str) -> Result<Zeroizing<String>, Fail> {
    rpassword::prompt_password(prompt)
        .map(Zeroizing::new)
        .map_err(|e| {
            Fail::Usage(format!(
                "cannot read from the terminal ({e}); use --passphrase-stdin / --stdin"
            ))
        })
}

fn new_passphrase(from_stdin: bool) -> Result<Zeroizing<String>, Fail> {
    if from_stdin {
        return read_secret_line_stdin();
    }
    let a = prompt_hidden("New passphrase: ")?;
    let b = prompt_hidden("Repeat passphrase: ")?;
    if a.as_str() != b.as_str() {
        return Err(Fail::Usage("passphrases differ".into()));
    }
    if a.is_empty() {
        return Err(Fail::Usage("empty passphrase".into()));
    }
    Ok(a)
}

fn find_inimd() -> PathBuf {
    if let Some(p) = std::env::var_os("INIMD").filter(|v| !v.is_empty()) {
        return PathBuf::from(p);
    }
    if let Ok(exe) = std::env::current_exe() {
        let sibling = exe.with_file_name("inimd");
        if sibling.exists() {
            return sibling;
        }
    }
    PathBuf::from("inimd")
}

fn log_tail(path: &Path) -> String {
    let mut s = String::new();
    if let Ok(mut f) = std::fs::File::open(path) {
        let _ = f.read_to_string(&mut s);
    }
    s.lines()
        .rev()
        .take(5)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n")
}

fn daemon_start(
    dir: &Path,
    platform: Platform,
    more: &[std::ffi::OsString],
) -> Result<Value, Fail> {
    if let Ok(mut c) = connect(dir) {
        let v = c.call("info", &NoParams {})?;
        return Ok(
            serde_json::json!({ "started": false, "already_running": true, "state": v["state"] }),
        );
    }
    inim_core::profile::ensure_private_dir(dir).map_err(|e| Fail::Other(e.to_string()))?;
    let log_path = inim_core::ProfilePaths::new(dir).log();
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&log_path)
        .map_err(|e| Fail::Other(format!("{}: {e}", log_path.display())))?;
    let log2 = log.try_clone().map_err(|e| Fail::Other(e.to_string()))?;
    let mut child = Command::new(find_inimd())
        .arg("--profile")
        .arg(dir)
        .arg("--platform")
        .arg(match platform {
            Platform::Headless => "headless",
            Platform::Desktop => "desktop",
        })
        .args(more)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(log2)
        .process_group(0)
        .spawn()
        .map_err(|e| {
            Fail::Other(format!(
                "cannot start inimd ({e}); set INIMD=/path/to/inimd"
            ))
        })?;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(Fail::Other(format!(
                "inimd exited ({status}); last log lines:\n{}",
                log_tail(&log_path)
            )));
        }
        if let Ok(mut c) = connect(dir) {
            let v = c.call("info", &NoParams {})?;
            return Ok(serde_json::json!({
                "started": true,
                "pid": child.id(),
                "state": v["state"],
                "log": log_path,
            }));
        }
        if Instant::now() > deadline {
            return Err(Fail::Other(format!(
                "inimd did not become ready in 15 s; last log lines:\n{}",
                log_tail(&log_path)
            )));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Stops inimd and returns once it has let go of the profile. Not when its
/// socket is gone: inimd removes that a moment earlier, and a
/// `daemon start` in between would find the profile still owned.
fn daemon_stop(dir: &Path) -> Result<Value, Fail> {
    let mut c = connect(dir)?;
    c.call("shutdown", &NoParams {})?;
    let paths = inim_core::ProfilePaths::new(dir);
    // inimd stops its router first (SIGTERM, SIGKILL after 10 s)
    let deadline = Instant::now() + Duration::from_secs(40);
    while paths
        .is_owned()
        .map_err(|e| Fail::Other(format!("{}: {e}", paths.lock().display())))?
    {
        if Instant::now() > deadline {
            return Err(Fail::Other("inimd did not stop within 40 s".into()));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(serde_json::json!({ "stopped": true }))
}

fn run(cli: &Cli) -> Result<Value, Fail> {
    let access = Access::of(cli)?;
    match &cli.cmd {
        Cmd::Daemon { action } => match action {
            DaemonCmd::Start {
                platform,
                router,
                agent_socket,
                agent_socket_group,
            } => {
                let mut more = router.args();
                if let Some(p) = agent_socket {
                    more.extend(["--agent-socket".into(), p.into()]);
                }
                if let Some(g) = agent_socket_group {
                    more.extend(["--agent-socket-group".into(), g.into()]);
                }
                daemon_start(&profile_dir(cli)?, *platform, &more)
            }
            DaemonCmd::Stop => daemon_stop(&profile_dir(cli)?),
            DaemonCmd::Status => {
                let mut c = access.connect()?;
                let v = c.call("info", &NoParams {})?;
                Ok(
                    serde_json::json!({ "running": true, "state": v["state"], "profile": v["profile"] }),
                )
            }
        },
        Cmd::Init {
            unlock,
            keyfile,
            lock_timeout,
            passphrase_stdin,
        } => {
            let mut c = access.connect()?;
            let p = match unlock {
                Mode::Passphrase => {
                    let pw = new_passphrase(*passphrase_stdin)?;
                    InitializeParams {
                        mode: "passphrase".into(),
                        passphrase: Some(pw.to_string()),
                        keyfile: None,
                        lock_timeout_s: *lock_timeout,
                    }
                }
                Mode::Keyfile | Mode::Fd => {
                    let kf = keyfile.as_ref().ok_or_else(|| {
                        Fail::Usage("--keyfile PATH is required for this mode".into())
                    })?;
                    let kf = std::path::absolute(kf).map_err(|e| Fail::Usage(e.to_string()))?;
                    InitializeParams {
                        mode: if *unlock == Mode::Keyfile {
                            "keyfile"
                        } else {
                            "fd"
                        }
                        .into(),
                        passphrase: None,
                        keyfile: Some(kf.to_string_lossy().into_owned()),
                        lock_timeout_s: *lock_timeout,
                    }
                }
            };
            Ok(c.call("initialize", &p)?)
        }
        Cmd::Unlock {
            passphrase_stdin,
            key_file,
        } => {
            let mut c = access.connect()?;
            let p = if let Some(kf) = key_file {
                let kek = inim_core::keystore::read_kek_file(kf)
                    .map_err(|e| Fail::Other(e.to_string()))?;
                UnlockParams {
                    passphrase: None,
                    key_material: Some(inim_core::keystore::format_kek(&kek).to_string()),
                }
            } else {
                let info = c.call("info", &NoParams {})?;
                let mode = info["unlock"]["mode"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                match mode.as_str() {
                    "passphrase" => {
                        let pw = if *passphrase_stdin {
                            read_secret_line_stdin()?
                        } else {
                            prompt_hidden("Passphrase: ")?
                        };
                        UnlockParams {
                            passphrase: Some(pw.to_string()),
                            key_material: None,
                        }
                    }
                    _ => UnlockParams::default(),
                }
            };
            Ok(c.call("unlock", &p)?)
        }
        Cmd::Lock => Ok(access.connect()?.call("lock", &NoParams {})?),
        Cmd::Info => Ok(access.connect()?.call("info", &NoParams {})?),
        Cmd::Agent => {
            let Access::Agent { token, socket } = &access else {
                return Err(Fail::Usage(
                    "for a program with a token of its own: --token-file FILE (inim agents create)"
                        .into(),
                ));
            };
            let (input, out) = (std::io::stdin().lock(), std::io::stdout());
            agent::run(token, socket, input, out).map(|()| Value::Null)
        }
        Cmd::Describe { methods } => Ok(access.connect()?.call(
            "describe",
            &DescribeParams {
                methods: (!methods.is_empty()).then(|| methods.clone()),
            },
        )?),
        Cmd::Audit { limit } => {
            Ok(access
                .connect()?
                .list("list_audit_log", &NoParams {}, *limit as usize)?)
        }
        Cmd::Invite { action } => {
            let mut c = access.connect()?;
            Ok(match action {
                InviteCmd::Create {
                    ttl,
                    auto_accept,
                    name,
                } => c.call(
                    "invite.create",
                    &InviteCreateParams {
                        ttl_s: *ttl,
                        auto_accept: *auto_accept,
                        name: name.clone(),
                    },
                )?,
                InviteCmd::List => c.list("invite.list", &NoParams {}, ALL)?,
                InviteCmd::Preview { uri } => {
                    c.call("invite.preview", &UriParams { uri: uri.clone() })?
                }
                InviteCmd::Accept {
                    uri,
                    name,
                    note,
                    again,
                } => c.call(
                    "invite.accept",
                    &InviteAcceptParams {
                        uri: uri.clone(),
                        name: name.clone(),
                        note: note.clone(),
                        again: *again,
                    },
                )?,
                InviteCmd::Revoke { id } => {
                    c.call("invite.revoke", &IdParams { id: id.clone() })?
                }
                InviteCmd::Status { id, inviter: None } => {
                    c.call("invite.state", &IdParams { id: id.clone() })?
                }
                InviteCmd::Status {
                    id,
                    inviter: Some(inv),
                } => c.call(
                    "enrollment.state",
                    &EnrollmentParams {
                        id: id.clone(),
                        inviter: inv.clone(),
                    },
                )?,
            })
        }
        Cmd::Requests { action } => {
            let mut c = access.connect()?;
            Ok(match action {
                RequestsCmd::List => c.list("requests.list", &NoParams {}, ALL)?,
                RequestsCmd::Accept { id, npub } => c.call(
                    "requests.accept",
                    &RequestParams {
                        id: id.clone(),
                        npub: npub.clone(),
                    },
                )?,
                RequestsCmd::Reject { id, npub } | RequestsCmd::Block { id, npub } => c.call(
                    "requests.reject",
                    &RejectParams {
                        id: id.clone(),
                        npub: npub.clone(),
                        block: matches!(action, RequestsCmd::Block { .. }),
                    },
                )?,
            })
        }
        Cmd::Link { action } => {
            let mut c = access.connect()?;
            Ok(match action {
                LinkCmd::Create { ttl, name } => c.call(
                    "link.create",
                    &LinkCreateParams {
                        ttl_s: *ttl,
                        name: name.clone(),
                    },
                )?,
                LinkCmd::List => c.list("link.list", &NoParams {}, ALL)?,
                LinkCmd::Revoke { id } => c.call("link.revoke", &IdParams { id: id.clone() })?,
            })
        }
        Cmd::Search { action } => {
            let mut c = access.connect()?;
            Ok(match action {
                SearchCmd::Start {
                    npub,
                    ttl,
                    name,
                    note,
                    again,
                } => c.call(
                    "search.start",
                    &SearchStartParams {
                        npub: npub.clone(),
                        ttl_s: *ttl,
                        name: name.clone(),
                        note: note.clone(),
                        again: *again,
                    },
                )?,
                SearchCmd::List => c.list("search.list", &NoParams {}, ALL)?,
                SearchCmd::Now { id } => c.call("search.now", &IdParams { id: id.clone() })?,
                SearchCmd::Withdraw { id } => {
                    c.call("search.withdraw", &IdParams { id: id.clone() })?
                }
            })
        }
        Cmd::Box { action } => {
            let mut c = access.connect()?;
            Ok(match action {
                BoxCmd::Reading { reading } => c.call(
                    "box.reading",
                    &BoxReadingParams {
                        reading: reading.clone(),
                    },
                )?,
                BoxCmd::Watch { stop } => {
                    c.call("box.screen", &BoxScreenParams { shown: !stop })?
                }
            })
        }
        Cmd::Contacts { action } => {
            let mut c = access.connect()?;
            let np = |n: &String| NpubParams { npub: n.clone() };
            Ok(match action {
                ContactsCmd::List => c.list("contacts.list", &NoParams {}, ALL)?,
                ContactsCmd::Rename { npub, petname } => c.call(
                    "contacts.rename",
                    &RenameParams {
                        npub: npub.clone(),
                        petname: petname.clone(),
                    },
                )?,
                ContactsCmd::Revoke { npub } => c.call("contacts.revoke", &np(npub))?,
                ContactsCmd::Revocation { npub } => c.call("contacts.revocation", &np(npub))?,
                ContactsCmd::Sas { npub } => c.call("enrollment.sas", &np(npub))?,
                ContactsCmd::Block { npub } => c.call("blocklist.add", &np(npub))?,
                ContactsCmd::Unblock { npub } => c.call("blocklist.remove", &np(npub))?,
                ContactsCmd::Blocked => c.list("blocklist.list", &NoParams {}, ALL)?,
            })
        }
        Cmd::Send {
            to,
            text,
            stdin,
            idempotency_key,
            reply_to,
        } => {
            let text = match (text, stdin) {
                (Some(t), false) => t.clone(),
                (None, true) => {
                    let mut t = String::new();
                    std::io::stdin()
                        .lock()
                        .take(MAX_TEXT + 1)
                        .read_to_string(&mut t)
                        .map_err(|e| Fail::Other(format!("stdin: {e}")))?;
                    if t.len() as u64 > MAX_TEXT {
                        return Err(Fail::Usage(format!("text over {MAX_TEXT} bytes")));
                    }
                    t
                }
                _ => return Err(Fail::Usage("give --text \"…\" or --stdin".into())),
            };
            let key = match idempotency_key {
                Some(k) => k.clone(),
                None => inim_ipc::new_idempotency_key().map_err(|e| Fail::Other(e.to_string()))?,
            };
            let p = SendParams {
                to: to.clone(),
                text,
                idempotency_key: Some(key.clone()),
                reply_to: reply_to.clone(),
            };
            access.connect()?.call("send_message", &p).map_err(|e| {
                if may_have_gone(&e) {
                    eprintln!(
                        "inim: the text may be on its way, or not. The same command with \
                         --idempotency-key {key} finds out, and does not send it twice"
                    );
                }
                e.into()
            })
        }
        Cmd::Withdraw { conv, message } => Ok(access.connect()?.call(
            "messages.withdraw",
            &MessageParams {
                conv: conv.clone(),
                app_event_id: message.clone(),
            },
        )?),
        Cmd::Resend { conv, message } => Ok(access.connect()?.call(
            "messages.send_again",
            &MessageParams {
                conv: conv.clone(),
                app_event_id: message.clone(),
            },
        )?),
        Cmd::Read { conv, message } => Ok(access.connect()?.call(
            "messages.read",
            &ReadParams {
                conv: conv.clone(),
                app_event_id: message.clone(),
            },
        )?),
        Cmd::Receipts { receipts, contact } => Ok(access.connect()?.call(
            "receipts.policy",
            &ReceiptsPolicyParams {
                receipts: receipts.clone(),
                npub: contact.clone(),
            },
        )?),
        Cmd::Messages {
            conv,
            limit,
            before,
            after,
            ..
        } => {
            let mut c = access.connect()?;
            let mut v = c.call(
                "messages.list",
                &MessagesParams {
                    conv: conv.clone(),
                    limit: Some(*limit),
                    before: *before,
                    after: *after,
                    service: None,
                },
            )?;
            if cli.format == Format::Text {
                if !v["next"].is_null() {
                    let way = if after.is_some() { "after" } else { "before" };
                    eprintln!("inim: there are more: --{way} {}", v["next"]);
                }
                let conv = v["group"].clone();
                for m in v["messages"].as_array_mut().into_iter().flatten() {
                    look_up(&mut c, &conv, m);
                }
            }
            Ok(v)
        }
        Cmd::Events {
            last,
            since,
            run,
            wait,
            follow,
        } => {
            let mut c = access.connect()?;
            let shown = wait.map_or(50, |_| 0);
            let from = WaitEventsParams {
                since: since.unwrap_or(0),
                run: run.clone(),
                last: since.map_or(Some(last.unwrap_or(shown)), |_| None),
                limit: since.map(|_| MAX_EVENTS),
                ..Default::default()
            };
            if *follow {
                return follow_events(&access, c, from, cli.format);
            }
            let v = match wait {
                None => c.call("wait_events", &from)?,
                Some(s) => wait_for_events(&mut c, from, Duration::from_secs(*s))?,
            };
            if cli.format == Format::Text {
                say_missed(&v);
                let n = v["events"].as_array().map_or(0, Vec::len);
                if since.is_some() && n == MAX_EVENTS as usize {
                    eprintln!("inim: there may be more: --since {}", v["next"]);
                }
            }
            Ok(v)
        }
        Cmd::Offers { action } => {
            let mut c = access.connect()?;
            Ok(match action {
                OffersCmd::Policy { policy } => c.call(
                    "offers.policy",
                    &OfferPolicyParams {
                        policy: policy.clone(),
                    },
                )?,
                OffersCmd::List => c.list("offers.list", &NoParams {}, ALL)?,
                OffersCmd::Accept { npub } => {
                    c.call("offers.accept", &NpubParams { npub: npub.clone() })?
                }
                OffersCmd::Refuse { npub } => {
                    c.call("offers.refuse", &NpubParams { npub: npub.clone() })?
                }
            })
        }
        Cmd::Agents { action } => {
            let mut c = access.connect()?;
            agents::run(action, &mut c, cli.token_file.as_deref())
        }
        Cmd::Approvals { action } => {
            let mut c = access.connect()?;
            let mut v = approvals::run(action, &mut c)?;
            if cli.format == Format::Text {
                approvals::look_up_all(&mut c, &mut v);
            }
            Ok(v)
        }
        Cmd::Transit { action } => transit::run(action, &mut access.connect()?),
        Cmd::Identity { action } => {
            let mut c = access.connect()?;
            match action {
                IdentityCmd::Show => Ok(c.call("get_own_profile", &NoParams {})?),
                IdentityCmd::Generate => Ok(c.call("generate_identity", &NoParams {})?),
                IdentityCmd::Import { stdin } => {
                    let nsec = if *stdin {
                        read_secret_line_stdin()?
                    } else {
                        eprintln!(
                            "warning: {}",
                            inim_core::identity::IMPORT_LINKABILITY_WARNING
                        );
                        prompt_hidden("nsec: ")?
                    };
                    Ok(c.call(
                        "import_identity",
                        &ImportIdentityParams {
                            nsec: nsec.to_string(),
                        },
                    )?)
                }
                IdentityCmd::Export { confirm } => {
                    let mut ok = *confirm;
                    if !ok && std::io::stdin().is_terminal() {
                        eprint!(
                            "Your nsec controls this identity everywhere it is used. Type EXPORT to print it: "
                        );
                        let _ = std::io::stderr().flush();
                        let mut s = String::new();
                        let _ = std::io::stdin().lock().read_line(&mut s);
                        ok = s.trim() == "EXPORT";
                    }
                    match c.call("export_identity", &ExportIdentityParams { confirm: ok }) {
                        Err(ClientError::Rpc(r))
                            if r.app_code() == Some("confirmation_required") =>
                        {
                            Err(Fail::NotConfirmed)
                        }
                        other => Ok(other?),
                    }
                }
            }
        }
    }
}

/// Whether a text may have gone out although this was the answer, or none
/// came. Every other error says what is the matter with the call.
fn may_have_gone(e: &ClientError) -> bool {
    match e {
        ClientError::Connect(_) => false,
        ClientError::Io(_) | ClientError::Protocol(_) => true,
        ClientError::Rpc(r) => matches!(
            r.app_code(),
            Some("internal" | "storage" | "storage_integrity" | "io" | "node_failed" | "engine")
        ),
    }
}

/// Where the answer `v` ends, to go on from there for up to `wait`.
fn after(v: &Value, wait: Duration) -> WaitEventsParams {
    WaitEventsParams {
        since: v["next"].as_u64().unwrap_or(0),
        run: v["run"].as_str().map(str::to_owned),
        timeout_ms: Some((wait.as_millis() as u64).min(MAX_WAIT_MS)),
        ..Default::default()
    }
}

/// The first events after `from`, or what is to be said of the place, for up
/// to `wait`.
fn wait_for_events(c: &mut Client, from: WaitEventsParams, wait: Duration) -> Result<Value, Fail> {
    let deadline = Instant::now() + wait;
    let mut v = c.call("wait_events", &from)?;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let none = v["events"].as_array().is_none_or(Vec::is_empty);
        if !none || v["reset"] == true || v["gap"] == true || left.is_zero() {
            return Ok(v);
        }
        v = c.call("wait_events", &after(&v, left))?;
    }
}

/// `inim events --follow`: prints each event as it comes, until interrupted.
/// It keeps its place while the profile is locked and while no inimd runs.
fn follow_events(
    access: &Access,
    c: Client,
    mut from: WaitEventsParams,
    format: Format,
) -> Result<Value, Fail> {
    let mut client = Some(c);
    let (mut said, mut tries) = ("", 0);
    // the owner's token as the file had it after one was refused
    let mut refused = None;
    loop {
        let r = match &mut client {
            Some(c) => c.call("wait_events", &from).map_err(Fail::from),
            None => access.connect().map(|c| {
                client = Some(c);
                Value::Null
            }),
        };
        let v = match r {
            Ok(Value::Null) => continue,
            Ok(v) => v,
            Err(e) => {
                let code = match &e {
                    Fail::Rpc(r) => r.app_code(),
                    _ => None,
                };
                // It may have been read just before a new inimd wrote its own.
                // Only one that is refused while the file has it is wrong.
                let old = match access {
                    Access::Owner(dir) if code == Some("unauthorized") => {
                        let file = inim_core::ProfilePaths::new(dir).token();
                        let now = inim_ipc::read_token(&file).ok();
                        let before = std::mem::replace(&mut refused, now);
                        before.is_none() || before != refused
                    }
                    _ => false,
                };
                let what = match (&e, code) {
                    (_, Some("locked")) => "the profile is locked",
                    (_, Some("rate_limited")) => "too many calls",
                    (Fail::NotRunning(_) | Fail::Lost(_), _) => "no inimd runs",
                    (_, Some("unauthorized")) if old => "no inimd runs",
                    _ => return Err(e),
                };
                if code.is_none() || code == Some("unauthorized") {
                    client = None;
                }
                if said != what {
                    eprintln!("inim: {what}: waiting");
                    said = what;
                }
                tries += 1;
                std::thread::sleep(Duration::from_secs(tries.min(5)));
                continue;
            }
        };
        (said, tries, refused) = ("", 0, None);
        say_missed(&v);
        for e in v["events"].as_array().into_iter().flatten() {
            match format {
                Format::Json => println!("{e}"),
                Format::Text => println!("{}", event_line(e)),
            }
        }
        let _ = std::io::stdout().flush();
        from = after(&v, Duration::from_millis(MAX_WAIT_MS));
    }
}

/// What an answer of `wait_events` says of the place it was asked for.
fn say_missed(v: &Value) {
    if v["reset"] == true {
        eprintln!("inim: this is another log: its events from the beginning");
    }
    if v["gap"] == true {
        eprintln!("inim: events before these are gone (they are kept for 30 days)");
    }
}

// ---- text output -----------------------------------------------------------------

/// Text from others (and anything shown in a terminal): control and
/// bidirectional-override characters, which could rewrite the screen, and
/// those nobody would see are written out. Whoever says yes to a text sees all
/// that goes.
fn clean(t: &str) -> String {
    let mut unseen = unseen(t).into_iter().map(|(i, _)| i).peekable();
    let mut out = String::with_capacity(t.len());
    for (i, c) in t.char_indices() {
        let turns = matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        if unseen.next_if_eq(&i).is_some() || c.is_control() || turns {
            out.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// An untrusted text field (`{text, untrusted}`) as shown.
fn shown(v: &Value) -> String {
    match v["text"].as_str() {
        Some(t) => format!("\"{}\" (unverified)", clean(t)),
        None => "-".into(),
    }
}

fn event_line(e: &Value) -> String {
    let mut rest: Vec<String> = Vec::new();
    if let Some(o) = e.as_object() {
        for (k, v) in o {
            if matches!(k.as_str(), "id" | "at" | "type") {
                continue;
            }
            rest.push(format!("{k}={}", clean(&s(v))));
        }
    }
    format!(
        "{:>6} {} {:<24} {}",
        s(&e["id"]),
        e["at"].as_u64().unwrap_or(0) / 1000,
        s(&e["type"]),
        rest.join(" ")
    )
}

fn render_messages(v: &Value, ids: bool) -> String {
    let mut out = vec![format!("conversation {}", s(&v["group"]))];
    for m in v["messages"].as_array().into_iter().flatten() {
        let text = match m["text"].as_str() {
            Some(t) => clean(t),
            None => format!("(kind {})", s(&m["kind"])),
        };
        let id = match ids {
            true => format!("{} ", s(&m["app_event_id"])),
            false => String::new(),
        };
        out.push(format!(
            "{}{id}{} {:<9} {}: {}",
            if m["read"] == false { "* " } else { "" },
            s(&m["created_at"]),
            s(&m["state"]),
            whose(m),
            text
        ));
        if m["reply_to"].is_string() {
            out.push(answers(m));
        }
    }
    out.join("\n")
}

fn whose(m: &Value) -> String {
    if m["direction"] == "out" {
        "me".to_owned()
    } else {
        s(&m["author"])
    }
}

/// So many characters say which message it is that is answered.
const ANSWERED: usize = 60;

/// Which message is answered, of something with `reply_to` ([`look_up`]).
fn answers(v: &Value) -> String {
    let m = &v["answered"];
    let Some(t) = m["text"].as_str() else {
        return format!(
            "    answers a message that cannot be shown: {}",
            s(&v["reply_to"])
        );
    };
    let mut said: String = t.chars().take(ANSWERED).collect();
    if said.len() < t.len() {
        said.push('…');
    }
    format!("    answers {}: {}", whose(m), clean(&said))
}

/// For the text output alone: puts the message that `v` answers beside its
/// `reply_to`, as this profile has it and as far as the caller may read it. An
/// answer has none of its words (ADR-003).
fn look_up(c: &mut Client, conv: &Value, v: &mut Value) {
    if let (Some(conv), Some(id)) = (conv.as_str(), v["reply_to"].as_str()) {
        let p = MessageParams {
            conv: conv.to_owned(),
            app_event_id: id.to_owned(),
        };
        let m = c.call("messages.get", &p).ok();
        v["answered"] = m.map_or(Value::Null, |mut m| m["message"].take());
    }
}

/// What `inim withdraw` did.
fn render_withdrawn(v: &Value) -> String {
    if v["gone"] == true {
        return "taken back: nobody has it, and nobody will".into();
    }
    let who = |k: &str| {
        let l: Vec<String> = v[k].as_array().into_iter().flatten().map(s).collect();
        (!l.is_empty()).then(|| l.join(", "))
    };
    let mut out = vec!["it goes to nobody any more".to_owned()];
    out.extend(who("maybe").map(|l| format!("may have it: {l}")));
    out.extend(who("has").map(|l| format!("has it: {l}")));
    out.join("\n")
}

fn render_contacts(v: &Value) -> String {
    let rows: Vec<String> = list_of(v)
        .iter()
        .map(|c| {
            let label = match c["petname"].as_str() {
                Some(p) => clean(p),
                None => shown(&c["name"]),
            };
            let mut line = format!("{}  lane {}  {}", s(&c["npub"]), s(&c["lane"]), label);
            if let Some(n) = c["unread"].as_u64().filter(|n| *n > 0) {
                line += &format!("  {n} unread");
            }
            line += match c["conversation_state"].as_str() {
                Some("recovering") => "\n  the conversation is being repaired: texts wait",
                Some("forked") => {
                    "\n  the conversation cannot be used: no texts until your copy of it is replaced, \
                     or one of you adds the other again"
                }
                Some("damaged") => {
                    "\n  what this device has of the conversation is damaged: no texts until one of \
                     you adds the other again"
                }
                _ => "",
            };
            if c["protocol"].is_object() {
                line += "\n  speaks another version of INIM: one of you has to update";
            }
            for g in c["former"].as_array().into_iter().flatten() {
                line += &format!("\n  before it was added again, only read: {}", s(g));
            }
            line
        })
        .collect();
    if rows.is_empty() {
        "no contacts".into()
    } else {
        rows.join("\n")
    }
}

fn s(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Null => "-".into(),
        other => other.to_string(),
    }
}

fn render_info(v: &Value) -> String {
    let mut out = Vec::new();
    out.push(format!(
        "INIM core {} (spec {})",
        s(&v["app"]["core_version"]),
        s(&v["app"]["spec"])
    ));
    out.push(format!(
        "profile    {} (id {}, {})",
        s(&v["profile"]["path"]),
        s(&v["profile"]["id"]),
        s(&v["profile"]["platform"])
    ));
    out.push(format!("state      {}", s(&v["state"])));
    let u = &v["unlock"];
    if u.is_object() {
        let mut line = format!("unlock     {}", s(&u["mode"]));
        if u["kdf"].is_object() {
            line += &format!(
                " (Argon2id m={} KiB t={} p={})",
                s(&u["kdf"]["m_kib"]),
                s(&u["kdf"]["t"]),
                s(&u["kdf"]["p"])
            );
        }
        if u["keyfile"].is_string() {
            line += &format!(", key file {}", s(&u["keyfile"]));
        }
        match u["lock_timeout_s"].as_u64() {
            Some(0) | None => line += ", no auto-lock",
            Some(t) => {
                line += &format!(", auto-lock after {t} s");
                if let Some(left) = u["idle_lock_in_s"].as_u64() {
                    line += &format!(" (in {left} s)");
                }
            }
        }
        out.push(line);
        if let Some(why) = u["failed"]["detail"].as_str() {
            out.push(format!("           it does not open: {}", clean(why)));
        }
    }
    let id = &v["identity"];
    out.push(match id["status"].as_str() {
        Some("present") => format!("identity   {} ({})", s(&id["npub"]), s(&id["origin"])),
        Some(other) => format!("identity   {other}"),
        None => "identity   -".into(),
    });
    let st = &v["storage"];
    out.push(format!(
        "storage    SQLCipher {}, schema {}/{}, {} bytes",
        s(&st["cipher_version"]),
        s(&st["schema_version"]),
        s(&st["schema_supported"]),
        s(&st["db_bytes"])
    ));
    out.push(format!(
        "transport  {} — {}",
        s(&v["transport"]["status"]),
        s(&v["transport"]["detail"])
    ));
    let t = &v["transit"];
    let mut line = format!("transit    {}", transit::line(t));
    if t["applied"] == false {
        line += "; no running router has it so";
    }
    out.push(line);
    out.push(format!(
        "groups     {} — {}",
        s(&v["groups"]["count"]),
        s(&v["groups"]["detail"])
    ));
    let n = &v["node"];
    if n.is_object() {
        let mut line = format!("node       {}", s(&n["state"]));
        if let Some(r) = n["router"].as_str() {
            line += &format!(" (router {r})");
        }
        if let Some(d) = n["detail"].as_str() {
            line += &format!(" — {}", clean(d));
        }
        out.push(line);
    }
    let a = &v["agents"];
    if a.is_object() {
        let mut line = format!(
            "agents     {} tokens, {} connections",
            s(&a["tokens"]),
            s(&a["connections"])
        );
        if let Some(p) = a["socket"].as_str() {
            line += &format!(", socket {p}");
            if let Some(g) = a["group"].as_u64() {
                line += &format!(" (group {g})");
            }
        }
        out.push(line);
    }
    out.join("\n")
}

/// One search: what a person has to know about its state.
fn search_line(v: &Value) -> String {
    let state = s(&v["state"]);
    let more = match state.as_str() {
        "placing" => " (the request is on its way into the box)",
        "today_only" => " (seen only on days this device is online)",
        "blocked" => {
            " (nothing stays in this person's box; be online together and use `inim search now`)"
        }
        "accepted" => " (that person had asked already)",
        _ => "",
    };
    // what an agent hears of somebody it asked for
    let whose = match v["own"].as_bool() {
        Some(false) => "  the conversation is the owner's",
        _ => "",
    };
    match v["id"].as_str() {
        Some(id) => format!(
            "{id}  {}  {state}{more}  until {}{whose}",
            s(&v["npub"]),
            s(&v["expires_at"])
        ),
        None => format!("{}  {state}{more}{whose}", s(&v["npub"])),
    }
}

fn render_box(action: &BoxCmd, v: &Value) -> String {
    let reading = s(&v["reading"]);
    if reading == "off" {
        return "off: nobody finds me by npub (inim box reading daily)".into();
    }
    match action {
        BoxCmd::Watch { stop: false } => {
            "reading the box now and every two minutes for 15 minutes; see `inim requests list`"
                .into()
        }
        _ => format!(
            "{reading}, last read {}",
            v["read_at"]
                .as_u64()
                .map_or_else(|| "never".into(), |t| t.to_string())
        ),
    }
}

fn render_text(cmd: &Cmd, v: &Value) -> String {
    if let Some(t) = approvals::waits(v) {
        return t;
    }
    match cmd {
        Cmd::Info if v["agent"].is_object() => agents::render_info(v),
        Cmd::Info => render_info(v),
        Cmd::Agents { action } => agents::render(action, v),
        Cmd::Approvals { action } => approvals::render(action, v),
        Cmd::Transit { .. } => transit::render(v),
        Cmd::Invite {
            action: InviteCmd::Create { .. },
        }
        | Cmd::Link {
            action: LinkCmd::Create { .. },
        } => format!("{}\nid {}", s(&v["uri"]), s(&v["id"])),
        Cmd::Invite {
            action: InviteCmd::Preview { .. },
        } => format!(
            "inviter {}\nname    {}\nexpires {}\n{}{}",
            s(&v["inviter"]),
            shown(&v["name"]),
            s(&v["expires_at"]),
            if v["link"] == true {
                "a public link"
            } else {
                "a one-time invitation"
            },
            if v["contact"] == true {
                "\na contact already: --again, if it has you no more"
            } else {
                ""
            }
        ),
        Cmd::Invite {
            action: InviteCmd::Accept { .. },
        } => format!(
            "request {} sent to {} ({})",
            s(&v["id"]),
            s(&v["inviter"]),
            s(&v["state"])
        ),
        Cmd::Invite {
            action: InviteCmd::Revoke { .. },
        } => format!("{} {}", s(&v["id"]), s(&v["state"])),
        Cmd::Search {
            action: SearchCmd::List,
        } => match list_of(v) {
            [] => "nobody (inim search start <npub>)".into(),
            l => l.iter().map(search_line).collect::<Vec<_>>().join("\n"),
        },
        Cmd::Search { .. } => search_line(v),
        Cmd::Box { action } => render_box(action, v),
        Cmd::Describe { methods } => describe::render(v, !methods.is_empty()),
        Cmd::Send { .. } | Cmd::Resend { .. } => {
            let before = if v["repeated"] == true {
                "sent before, "
            } else {
                ""
            };
            format!("{} ({before}{})", s(&v["app_event_id"]), s(&v["state"]))
        }
        Cmd::Withdraw { .. } => render_withdrawn(v),
        Cmd::Messages { ids, .. } => render_messages(v, *ids),
        Cmd::Read { .. } => format!("{} read, {} unread", s(&v["read"]), s(&v["unread"])),
        Cmd::Receipts { .. } => {
            let mut out = vec![s(&v["receipts"])];
            for c in v["contacts"].as_array().into_iter().flatten() {
                out.push(format!("{}  {}", s(&c["npub"]), s(&c["receipts"])));
            }
            out.join("\n")
        }
        Cmd::Contacts {
            action: ContactsCmd::List,
        } => render_contacts(v),
        Cmd::Contacts {
            action: ContactsCmd::Sas { .. },
        } => s(&v["sas"]),
        Cmd::Events { .. } => match v["events"].as_array() {
            Some(a) if !a.is_empty() => a.iter().map(event_line).collect::<Vec<_>>().join("\n"),
            _ => "no events".into(),
        },
        Cmd::Identity {
            action: IdentityCmd::Export { .. },
        } => s(&v["nsec"]),
        Cmd::Identity { action } => {
            let id = if v["identity"]["npub"].is_string() {
                &v["identity"]
            } else {
                v
            };
            let mut out = match (action, id["npub"].as_str()) {
                (_, Some(npub)) => format!("{npub} ({})", s(&id["origin"])),
                (IdentityCmd::Show, None) => {
                    "no identity yet (inim identity generate | import)".into()
                }
                _ => serde_json::to_string_pretty(v).unwrap_or_default(),
            };
            if let Some(w) = v["warning"].as_str() {
                out += &format!("\nwarning: {w}");
            }
            out
        }
        Cmd::Audit { .. } => list_of(v)
            .iter()
            .map(|e| {
                format!(
                    "{}  {:<22} {:<20} {:<8} {}",
                    s(&e["at"]),
                    s(&e["actor"]),
                    s(&e["action"]),
                    s(&e["outcome"]),
                    e["detail"].as_str().unwrap_or("")
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => serde_json::to_string_pretty(v).unwrap_or_default(),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        // it has said all it had to say
        Ok(_) if matches!(cli.cmd, Cmd::Agent) => ExitCode::SUCCESS,
        Ok(v) => {
            let text = match cli.format {
                Format::Json => serde_json::to_string_pretty(&v).unwrap_or_default(),
                Format::Text => render_text(&cli.cmd, &v),
            };
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(f) => {
            let msg = f.said();
            let (code, name) = match &f {
                Fail::Usage(_) => (2, "usage"),
                Fail::NotRunning(_) => (3, "daemon_not_running"),
                Fail::NotConfirmed => (4, "confirmation_required"),
                Fail::Rpc(_) | Fail::Lost(_) | Fail::Other(_) => (1, "client"),
            };
            let json = match &f {
                Fail::Rpc(r) => serde_json::to_value(r).unwrap_or(Value::Null),
                _ => serde_json::json!({ "code": name, "message": msg }),
            };
            if cli.format == Format::Json {
                println!("{}", serde_json::json!({ "error": json }));
            }
            eprintln!("inim: {msg}");
            ExitCode::from(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// OW13: an agent that asked for somebody reads that it is not its own.
    #[test]
    fn ow13_whose_the_conversation_is() {
        let mut v = serde_json::json!({
            "id": "0a", "npub": "npub1b", "state": "found", "expires_at": 9, "own": true,
        });
        assert_eq!(search_line(&v), "0a  npub1b  found  until 9");
        v["own"] = false.into();
        let line = "0a  npub1b  found  until 9  the conversation is the owner's";
        assert_eq!(search_line(&v), line);
        let v =
            serde_json::json!({"id": null, "npub": "npub1b", "state": "accepted", "own": false});
        assert!(search_line(&v).ends_with("the conversation is the owner's"));
    }

    /// NU7: lifetimes and what a terminal is shown of others' texts.
    #[test]
    fn cli_ttl_and_clean() {
        assert_eq!(parse_ttl("600"), Ok(600));
        assert_eq!(parse_ttl("10m"), Ok(600));
        assert_eq!(parse_ttl("24h"), Ok(86_400));
        assert_eq!(parse_ttl("7d"), Ok(604_800));
        assert_eq!(parse_ttl("30s"), Ok(30));
        for bad in [
            "",
            "0",
            "0m",
            "m",
            "10x",
            "-5",
            "1.5h",
            "99999999999999999999d",
        ] {
            assert!(parse_ttl(bad).is_err(), "{bad}");
        }
        assert_eq!(clean("plain текст"), "plain текст");
        assert_eq!(clean("a\u{1b}[2Jb"), "a\\u{1b}[2Jb");
        assert_eq!(clean("x\ny\r"), "x\\u{a}y\\u{d}");
        assert_eq!(clean("\u{202e}evil"), "\\u{202e}evil");
        assert_eq!(clean("\u{2066}i\u{2069}"), "\\u{2066}i\\u{2069}");
    }

    /// MC14: what nobody would see is written out, and nothing else.
    #[test]
    fn mc14_shown() {
        let family = "👩\u{200d}👧 ❤\u{fe0f} می\u{200c}خواهم";
        assert_eq!(clean(family), family);
        assert_eq!(
            clean("ok\u{e006e}\u{e006f} wo\u{200b}rd"),
            "ok\\u{e006e}\\u{e006f} wo\\u{200b}rd"
        );
    }

    /// What `inim-mcp` knows without the core is what the core knows.
    #[test]
    fn mc10_the_same_places() {
        let core = inim_core::profile::default_profile_dir().expect("a home");
        let core = inim_core::ProfilePaths::new(core);
        assert_eq!(inim_ipc::program::socket_of(None), Some(core.socket()));
        let dir = PathBuf::from("/a/b");
        let core = inim_core::ProfilePaths::new(&dir);
        assert_eq!(inim_ipc::program::socket_of(Some(dir)), Some(core.socket()));
        assert_eq!(core.token(), core.socket().with_file_name("ipc.token"));
        let good = format!("inim-agent-v1.{}.{}", "0a".repeat(8), "9f".repeat(32));
        for (t, is) in [
            (good.as_str(), true),
            (&good[..good.len() - 1], false),
            (&good.to_uppercase(), false),
            (&good.replacen('.', "", 1), false),
            (&good.replace('9', "g"), false),
            (&format!("{good}0"), false),
            (&"ab".repeat(32), false),
            ("", false),
        ] {
            assert_eq!(inim_core::agents::is_token(t), is, "{t}");
            assert_eq!(inim_ipc::agents::is_token(t), is, "{t}");
        }
        let e = serde_json::json!({ "id": 3, "at": 1, "type": "message", "group": "ab",
                                    "note": "x\u{1b}y" });
        let line = event_line(&e);
        assert!(line.contains("message") && line.contains("group=ab"));
        assert!(!line.contains('\u{1b}'), "{line}");
    }

    /// ON14: where the conversation from before a contact was added again is.
    #[test]
    fn on14_contacts_list() {
        let c = |former: Value| {
            let bob = serde_json::json!({ "npub": "npub1b", "lane": 3, "petname": "Bob", "former": former });
            serde_json::json!({ "contacts": [bob], "next": null })
        };
        assert_eq!(
            render_contacts(&c(serde_json::json!([]))),
            "npub1b  lane 3  Bob"
        );
        assert_eq!(
            render_contacts(&c(serde_json::json!(["5f0c"]))),
            "npub1b  lane 3  Bob\n  before it was added again, only read: 5f0c"
        );
    }

    /// GF4: what is the matter with a contact is in the list.
    #[test]
    fn gf4_contacts_list() {
        let c = |state: Value, protocol: Value| {
            let bob = serde_json::json!({ "npub": "npub1b", "lane": 3, "petname": "Bob",
                "former": [], "conversation_state": state, "protocol": protocol });
            render_contacts(&serde_json::json!({ "contacts": [bob], "next": null }))
        };
        let version = serde_json::json!({ "theirs": [3], "needs": [] });
        for well in ["ok".into(), Value::Null] {
            assert_eq!(c(well, Value::Null), "npub1b  lane 3  Bob");
        }
        for (state, word) in [
            ("recovering", "is being repaired"),
            ("forked", "cannot be used"),
            ("damaged", "is damaged"),
        ] {
            let line = c(state.into(), version.clone());
            assert!(line.contains(word), "{line}");
            assert!(line.contains("speaks another version of INIM"), "{line}");
        }
    }
}

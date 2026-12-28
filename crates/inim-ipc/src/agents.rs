//! Agents at the protocol (ADR-015 §4; Phase 6 patch P6.1): the capabilities,
//! which method needs which, the parameters of the owner's `agents.*`, and the
//! file an agent keeps its token in.
//!
//! **A method that is not in [`need`] is the owner's.** Whoever adds a method
//! adds it there if agents are to have it.

use std::fs::File;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// What an agent may be given (spec §10.3 and `search`, ADR-024).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Capability {
    /// Read a conversation, or all.
    Read,
    /// Write to a conversation, or to all.
    Send,
    ContactsManage,
    InviteCreate,
    InviteAccept,
    Search,
    ApprovalsResolve,
    Admin,
    /// The `nsec` itself: only in the form *ask*, and the owner alone decides.
    IdentityExport,
}

/// Every capability that can be given.
pub const CAPABILITIES: &[Capability] = &[
    Capability::Read,
    Capability::Send,
    Capability::ContactsManage,
    Capability::InviteCreate,
    Capability::InviteAccept,
    Capability::Search,
    Capability::ApprovalsResolve,
    Capability::Admin,
    Capability::IdentityExport,
];

/// Named in spec §10.3, not to be had yet: groups come with Phase 8, transit
/// is the owner's alone so far.
pub const CAPABILITIES_LATER: &[&str] = &["group.manage", "transit.configure"];

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::Read => "read",
            Capability::Send => "send",
            Capability::ContactsManage => "contacts.manage",
            Capability::InviteCreate => "invite.create",
            Capability::InviteAccept => "invite.accept",
            Capability::Search => "search",
            Capability::ApprovalsResolve => "approvals.resolve",
            Capability::Admin => "admin",
            Capability::IdentityExport => "identity.export",
        }
    }

    pub fn parse(s: &str) -> Option<Capability> {
        CAPABILITIES.iter().copied().find(|c| c.as_str() == s)
    }

    /// Whether it is given for a conversation or for all.
    pub fn is_scoped(self) -> bool {
        matches!(self, Capability::Read | Capability::Send)
    }

    /// In which form it is given (ADR-015 §9).
    pub fn form(self) -> Form {
        match self {
            // reading changes nothing; and one who decides is not asked
            // whether he may
            Capability::Read | Capability::ApprovalsResolve => Form::Outright,
            Capability::IdentityExport => Form::Ask,
            _ => Form::Either,
        }
    }
}

/// How a right may be given: outright, or so that whatever changes something
/// waits for a yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Outright,
    Ask,
    Either,
}

/// What every token of an agent begins with.
pub const TOKEN_PREFIX: &str = "inim-agent-v1.";

/// Whether `s` has the form of an agent's token: the prefix, 8 and 32 bytes in
/// hex. The core makes them, and it alone knows whether one is good.
pub fn is_token(s: &str) -> bool {
    let hex = |s: &str, n: usize| {
        s.len() == 2 * n && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    let parts = s.strip_prefix(TOKEN_PREFIX).and_then(|s| s.split_once('.'));
    parts.is_some_and(|(id, secret)| hex(id, 8) && hex(secret, 32))
}

/// Who may call a method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// The owner alone.
    Owner,
    /// Every agent.
    Any,
    /// An agent with one of these. A refusal names the first.
    Of(&'static [Capability]),
}

impl Need {
    /// The word a refusal names.
    pub fn name(self) -> &'static str {
        match self {
            Need::Owner => "owner",
            Need::Any => "",
            Need::Of(c) => c.first().map_or("owner", |c| c.as_str()),
        }
    }

    /// As `describe` shows it: `["owner"]`, `[]` for every agent, or the
    /// capabilities of which one is enough.
    pub fn names(self) -> Vec<&'static str> {
        match self {
            Need::Owner => vec!["owner"],
            Need::Any => vec![],
            Need::Of(c) => c.iter().map(|c| c.as_str()).collect(),
        }
    }
}

/// Who may call `method` (the table of ADR-015 §4).
pub fn need(method: &str) -> Need {
    use Capability::*;
    match method {
        "hello" | "describe" | "info" | "wait_events" => Need::Any,
        "messages.list" | "messages.get" => Need::Of(&[Read]),
        // taking back and sending again: its own texts
        "send_message" | "messages.withdraw" | "messages.send_again" => Need::Of(&[Send]),
        // cut to the agent's conversations without `contacts.manage`
        "contacts.list" => Need::Of(&[Read, ContactsManage]),
        "contacts.rename"
        | "contacts.revoke"
        | "contacts.revocation"
        | "enrollment.sas"
        | "blocklist.add"
        | "blocklist.remove"
        | "blocklist.list" => Need::Of(&[ContactsManage]),
        "invite.create" | "invite.state" | "invite.revoke" => Need::Of(&[InviteCreate]),
        // its own without `contacts.manage`
        "invite.list" => Need::Of(&[InviteCreate, ContactsManage]),
        "invite.preview" | "invite.accept" | "enrollment.state" => Need::Of(&[InviteAccept]),
        "search.start" | "search.now" | "search.withdraw" => Need::Of(&[Search]),
        "search.list" => Need::Of(&[Search, ContactsManage]),
        "requests.list" | "requests.accept" | "requests.reject" | "offers.list"
        | "offers.accept" | "offers.refuse" | "approvals.resolve" => Need::Of(&[ApprovalsResolve]),
        // its own calls without `approvals.resolve`
        "approvals.list" | "approvals.state" | "approvals.withdraw" => Need::Any,
        "export_identity" => Need::Of(&[IdentityExport]),
        "lock" | "link.create" | "link.list" | "link.revoke" | "box.reading" | "offers.policy"
        | "list_audit_log" => Need::Of(&[Admin]),
        _ => Need::Owner,
    }
}

/// Whether `method` waits for a yes when the agent's right for it is one that
/// asks: whatever changes something, but for taking back what the agent made
/// itself, sending once more what it had sent, looking once more for whom it
/// looks already, and the lock.
pub fn waits(method: &str) -> bool {
    let at_once = matches!(
        method,
        "messages.withdraw"
            | "messages.send_again"
            | "invite.revoke"
            | "search.withdraw"
            | "search.now"
            | "lock"
    );
    let mine = matches!(need(method), Need::Of(c) if c.iter().all(|c| c.form() != Form::Outright));
    mine && !at_once
        && (method == "export_identity" || crate::method_spec(method).is_some_and(|m| m.mutating))
}

// ---- parameters ------------------------------------------------------------------

/// One capability to give: for `read` and `send` with `conv`, an `npub1…`
/// (the contact's present 1:1 conversation), a group id (hex), `own` (those
/// that come of the agent itself) or `all`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GiveCapability {
    pub capability: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conv: Option<String>,
    /// Whatever changes something waits for a yes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask: bool,
    /// Seconds; absent: as long as the token.
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub ttl_s: Option<u64>,
}

/// `agents.create`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCreateParams {
    pub name: String,
    #[serde(default)]
    pub capabilities: Vec<GiveCapability>,
    /// Seconds the token lives (default 90 days, at most 366).
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub ttl_s: Option<u64>,
    /// Texts a minute over all conversations (default 20, at most 600).
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub sends_per_min: Option<u32>,
}

/// `agents.grant`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentGrantParams {
    pub id: String,
    pub capability: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conv: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask: bool,
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub ttl_s: Option<u64>,
}

/// `agents.revoke`: the right with this number, or the whole token.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRevokeParams {
    pub id: String,
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub right: Option<i64>,
}

/// `agents.renew`: the token ends `ttl_s` seconds from now.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRenewParams {
    pub id: String,
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub ttl_s: Option<u64>,
}

/// `agents.policy`: without a parameter it only reads.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPolicyParams {
    /// Whether an agent with `invite.create` may make an invitation that
    /// accepts whoever uses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_accept: Option<bool>,
}

/// `approvals.list`: with `settled` also those that are decided or over.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalsParams {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub settled: bool,
}

/// `approvals.state` and `approvals.withdraw`: an id as `approvals.list`, an
/// event or the answer to the call named it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalParams {
    pub id: String,
}

/// `approvals.resolve`: yes or no.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolveParams {
    pub id: String,
    pub approve: bool,
}

// ---- token file --------------------------------------------------------------------

/// A new file for an agent's token (0600); an existing one is refused.
pub fn new_token_file(path: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

pub fn write_agent_token(mut f: File, token: &str) -> std::io::Result<()> {
    f.write_all(token.as_bytes())?;
    f.write_all(b"\n")?;
    f.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::METHODS;

    #[test]
    fn capabilities_have_one_name() {
        for c in CAPABILITIES {
            assert_eq!(Capability::parse(c.as_str()), Some(*c));
            assert!(!CAPABILITIES_LATER.contains(&c.as_str()));
        }
        for bad in ["", "Read", "owner", "all", "group.manage"] {
            assert_eq!(Capability::parse(bad), None, "{bad}");
        }
    }

    /// The table of ADR-015 §4, written once more. AG4 runs it against a
    /// daemon; here: every method is in it, and nothing else is.
    #[test]
    fn ag4_method_table() {
        const TABLE: &[(&str, &[&str])] = &[
            ("hello", &[]),
            ("describe", &[]),
            ("info", &[]),
            ("wait_events", &[]),
            ("messages.list", &["read"]),
            ("messages.get", &["read"]),
            ("send_message", &["send"]),
            ("messages.withdraw", &["send"]),
            ("messages.send_again", &["send"]),
            ("contacts.list", &["read", "contacts.manage"]),
            ("contacts.rename", &["contacts.manage"]),
            ("contacts.revoke", &["contacts.manage"]),
            ("contacts.revocation", &["contacts.manage"]),
            ("enrollment.sas", &["contacts.manage"]),
            ("blocklist.add", &["contacts.manage"]),
            ("blocklist.remove", &["contacts.manage"]),
            ("blocklist.list", &["contacts.manage"]),
            ("invite.create", &["invite.create"]),
            ("invite.list", &["invite.create", "contacts.manage"]),
            ("invite.state", &["invite.create"]),
            ("invite.revoke", &["invite.create"]),
            ("invite.preview", &["invite.accept"]),
            ("invite.accept", &["invite.accept"]),
            ("enrollment.state", &["invite.accept"]),
            ("search.start", &["search"]),
            ("search.list", &["search", "contacts.manage"]),
            ("search.now", &["search"]),
            ("search.withdraw", &["search"]),
            ("requests.list", &["approvals.resolve"]),
            ("requests.accept", &["approvals.resolve"]),
            ("requests.reject", &["approvals.resolve"]),
            ("offers.list", &["approvals.resolve"]),
            ("offers.accept", &["approvals.resolve"]),
            ("offers.refuse", &["approvals.resolve"]),
            ("approvals.resolve", &["approvals.resolve"]),
            ("approvals.list", &[]),
            ("approvals.state", &[]),
            ("approvals.withdraw", &[]),
            ("lock", &["admin"]),
            ("link.create", &["admin"]),
            ("link.list", &["admin"]),
            ("link.revoke", &["admin"]),
            ("box.reading", &["admin"]),
            ("offers.policy", &["admin"]),
            ("list_audit_log", &["admin"]),
            ("initialize", &["owner"]),
            ("unlock", &["owner"]),
            ("generate_identity", &["owner"]),
            ("import_identity", &["owner"]),
            ("export_identity", &["identity.export"]),
            ("get_own_profile", &["owner"]),
            ("shutdown", &["owner"]),
            ("box.screen", &["owner"]),
            ("box.npub_copied", &["owner"]),
            ("messages.read", &["owner"]),
            ("receipts.policy", &["owner"]),
            ("transit.get", &["owner"]),
            ("transit.set", &["owner"]),
            ("agents.create", &["owner"]),
            ("agents.list", &["owner"]),
            ("agents.grant", &["owner"]),
            ("agents.revoke", &["owner"]),
            ("agents.renew", &["owner"]),
        ];
        for (m, want) in TABLE {
            assert_eq!(need(m).names(), *want, "{m}");
        }
        for m in METHODS {
            assert!(
                TABLE.iter().any(|(n, _)| *n == m.name) || need(m.name) == Need::Owner,
                "{} is open to agents and not in the table",
                m.name
            );
        }
        assert_eq!(need("a.method.of.tomorrow"), Need::Owner);
    }

    /// AP1: what waits when the right asks, written once more. Every other
    /// method does not: it only reads, takes back, or is not for agents.
    #[test]
    fn ap1_what_waits() {
        const WAITS: &[&str] = &[
            "send_message",
            "contacts.rename",
            "contacts.revoke",
            "blocklist.add",
            "blocklist.remove",
            "invite.create",
            "invite.accept",
            "search.start",
            "link.create",
            "link.revoke",
            "box.reading",
            "offers.policy",
            "export_identity",
        ];
        for m in METHODS {
            assert_eq!(waits(m.name), WAITS.contains(&m.name), "{}", m.name);
        }
        assert!(!waits("a.method.of.tomorrow"));
        for c in CAPABILITIES {
            let want = match c.as_str() {
                "read" | "approvals.resolve" => Form::Outright,
                "identity.export" => Form::Ask,
                _ => Form::Either,
            };
            assert_eq!(c.form(), want, "{}", c.as_str());
        }
    }

    #[test]
    fn a_token_file_is_new_and_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().expect("tmp");
        let p = d.path().join("helper.token");
        let f = new_token_file(&p).expect("new");
        write_agent_token(f, "inim-agent-v1.x").expect("write");
        let md = std::fs::metadata(&p).expect("file");
        assert_eq!(md.permissions().mode() & 0o777, 0o600);
        assert_eq!(
            crate::read_token(&p).expect("read").as_str(),
            "inim-agent-v1.x"
        );
        assert!(new_token_file(&p).is_err(), "not overwritten");
        assert_eq!(
            crate::read_token(&p).expect("read").as_str(),
            "inim-agent-v1.x"
        );
    }
}

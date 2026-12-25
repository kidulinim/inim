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
];

/// Named in spec §10.3, not to be had yet: groups come with Phase 8, transit
/// has no method, an export waits for approvals (P6.3).
pub const CAPABILITIES_LATER: &[&str] = &["group.manage", "transit.configure", "identity.export"];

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
        }
    }

    pub fn parse(s: &str) -> Option<Capability> {
        CAPABILITIES.iter().copied().find(|c| c.as_str() == s)
    }

    /// Whether it is given for a conversation or for all.
    pub fn is_scoped(self) -> bool {
        matches!(self, Capability::Read | Capability::Send)
    }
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
        "messages.list" => Need::Of(&[Read]),
        // taking back: its own texts
        "send_message" | "messages.withdraw" => Need::Of(&[Send]),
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
        | "offers.accept" | "offers.refuse" => Need::Of(&[ApprovalsResolve]),
        "lock" | "link.create" | "link.list" | "link.revoke" | "box.reading" | "offers.policy"
        | "list_audit_log" => Need::Of(&[Admin]),
        _ => Need::Owner,
    }
}

// ---- parameters ------------------------------------------------------------------

/// One capability to give: for `read` and `send` with `conv`, an `npub1…`
/// (the contact's present 1:1 conversation), a group id (hex) or `all`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GiveCapability {
    pub capability: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conv: Option<String>,
    /// Seconds; absent: as long as the token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_s: Option<u64>,
    /// Texts a minute over all conversations (default 20, at most 600).
    #[serde(default, skip_serializing_if = "Option::is_none")]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_s: Option<u64>,
}

/// `agents.revoke`: the right with this number, or the whole token.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRevokeParams {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<i64>,
}

/// `agents.renew`: the token ends `ttl_s` seconds from now.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRenewParams {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_s: Option<u64>,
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
        for bad in ["", "Read", "owner", "all", "identity.export"] {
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
            ("send_message", &["send"]),
            ("messages.withdraw", &["send"]),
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
            ("export_identity", &["owner"]),
            ("get_own_profile", &["owner"]),
            ("shutdown", &["owner"]),
            ("box.screen", &["owner"]),
            ("box.npub_copied", &["owner"]),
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

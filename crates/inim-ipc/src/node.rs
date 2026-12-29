//! Parameters of the node methods (Phase 4 WP5b; design:
//! `docs/plans/p4-node-host.md`). Ids are lowercase hex (16 bytes:
//! invitations, links, requests; groups as stored), keys are `npub1…`
//! (NIP-19). Names follow spec §10.2 / §10.3; they are frozen with the Agent
//! API in Phase 6 (patch P6.4).

use serde::{Deserialize, Serialize};

/// `invite.create`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InviteCreateParams {
    /// Seconds until it expires (default 600: in person; 86 400: remote;
    /// at most 7 days).
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub ttl_s: Option<u64>,
    /// Accept the first request without asking (off by default, §10.5).
    #[serde(default)]
    pub auto_accept: bool,
    /// A name hint the invitee sees, unverified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// `invite.preview`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UriParams {
    pub uri: String,
}

/// `invite.accept`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InviteAcceptParams {
    pub uri: String,
    /// My name as the inviter will see it, unverified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// A short note to the inviter, unverified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The inviter is a contact already, and has me no more: when it says yes,
    /// it takes the place of the contact I have, and our conversation until
    /// now is only read (Phase 5 patch P5.5). Without it: `already_contact`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub again: bool,
}

/// `invite.state`, `invite.revoke`, `link.revoke`, `search.now`,
/// `search.withdraw`: one id.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdParams {
    pub id: String,
}

/// `enrollment.state`: my request `id` on `inviter`'s invitation.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentParams {
    pub id: String,
    pub inviter: String,
}

/// One npub: `enrollment.sas`, `blocklist.add`, `blocklist.remove`,
/// `contacts.revoke`, `contacts.revocation`, `offers.accept`,
/// `offers.refuse`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NpubParams {
    pub npub: String,
}

/// `requests.accept`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestParams {
    pub id: String,
    pub npub: String,
}

/// `requests.reject`: with `block`, the npub is blocked as well.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RejectParams {
    pub id: String,
    pub npub: String,
    #[serde(default)]
    pub block: bool,
}

/// `link.create`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkCreateParams {
    /// Seconds until it expires; absent: until revoked.
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub ttl_s: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// `search.start`: a request in the box of `npub` (ADR-024).
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchStartParams {
    pub npub: String,
    /// Seconds until the request ends (default 30 days, at most 365).
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub ttl_s: Option<u64>,
    /// My name as that person will see it, unverified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// A few words to that person, unverified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// That person is a contact already, and has me no more: when it says yes,
    /// it takes the place of the contact I have, and our conversation until
    /// now is only read (Phase 5 patch P5.5). Without it: `already_contact`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub again: bool,
}

/// `box.reading`: without `reading` it only reads the setting.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoxReadingParams {
    /// `off`, `daily` or `hourly`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
}

/// `box.screen`: my npub or my requests are on the screen, or no more.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoxScreenParams {
    pub shown: bool,
}

/// `contacts.rename`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenameParams {
    pub npub: String,
    pub petname: String,
}

/// `send_message`: `to` is a contact's npub (its 1:1 conversation) or a
/// group id (hex).
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendParams {
    pub to: String,
    pub text: String,
    /// The caller's own name for this text, 1 … 128 characters: the same call
    /// again within seven days sends nothing and answers with the message
    /// there is (ADR-015 §11). [`new_idempotency_key`] makes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    /// The `app_event_id` of the text it answers, in the same conversation
    /// (ADR-003).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
}

/// One message (`messages.get`, `messages.withdraw`, `messages.send_again`):
/// `conv` as `send_message`'s `to`, and the message's `app_event_id`.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageParams {
    pub conv: String,
    pub app_event_id: String,
}

/// A key nobody has used: 32 random hex digits.
pub fn new_idempotency_key() -> std::io::Result<String> {
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw).map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(hex::encode(raw))
}

/// `messages.list`: `conv` as `send_message`'s `to`; the last `limit`
/// messages (default 50, at most 200), oldest first, or those before or after
/// a `place`. `service: false`: without those INIM's nodes write each other
/// (kind 30078: profiles, new addresses); an agent never gets them.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessagesParams {
    pub conv: String,
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub limit: Option<u32>,
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub before: Option<u64>,
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub after: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<bool>,
}

/// `messages.read`: the user has read the conversation up to this message (its
/// `app_event_id`, of whoever), and with it all that came before. Without one:
/// up to the last there is.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadParams {
    pub conv: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_event_id: Option<String>,
}

/// `receipts.policy`: whether contacts are told what was read, and with it
/// whether what they say of it is taken; it holds for what is read from then
/// on. `receipts`: `on` or `off` (as it is until somebody says otherwise), for
/// all, or with `npub` for one contact, where `default` is as for all. Without
/// `receipts` it only reads.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiptsPolicyParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipts: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npub: Option<String>,
}

/// `transit.set`: whether the router relays other people's traffic, up to
/// which share of its bandwidth (0 … 100; with 0 it relays nothing) and how
/// many tunnels at most (2 … 100 000). What is not given stays as it is; one
/// of them is.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransitSetParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub share_percent: Option<u64>,
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_tunnels: Option<u64>,
}

/// `wait_events`: events with a number above `since`, waiting up to
/// `timeout_ms` (at most 60 000) for the first one. `since` and `run` are
/// `next` and `run` of the last answer, whenever that was; of another log the
/// answer starts over (`reset: true`). `last` instead of them: the last so
/// many events, at once; 0: only where the log ends.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitEventsParams {
    #[serde(default, deserialize_with = "crate::number::place")]
    pub since: u64,
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub timeout_ms: Option<u64>,
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub limit: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::number::maybe",
        skip_serializing_if = "Option::is_none"
    )]
    pub last: Option<u32>,
}

/// `offers.policy`: without `policy` it only reads.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfferPolicyParams {
    /// `auto`, `ask` or `never`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
}

/// The longest wait `wait_events` allows.
pub const MAX_WAIT_MS: u64 = 60_000;
/// The most events in one answer.
pub const MAX_EVENTS: u32 = 1000;

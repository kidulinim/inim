//! The tables of the API (ADR-015 §12): methods, events, errors. What is made
//! of them: [`crate::schema`].
//!
//! **Whoever adds a method, a field, an event, a state or a reason adds it
//! here**: a debug build answers with an error where an answer and these tables
//! differ, so the first test that comes by says so. Then the files of `docs/api`
//! are written anew (`docs/api/README.md`).
//!
//! What is here may grow. Nothing is taken away, renamed or given another
//! meaning as long as the API is version 1.

use crate::schema::Ty::*;
use crate::schema::{ErrorSpec, EventSpec, Field, MethodSpec, Shape, Ty, may, must};

/// What a program can rely on, and what it must not.
pub const RULES: &[&str] = &[
    "Version 1 grows, and nothing of it goes: there may be new methods, parameters that need not be given, fields, events, words, errors and reasons.",
    "Every call has an `id`, a string or a number, and one answer that has the same. A line without an `id` is a notification to JSON-RPC: it gets no answer, and nothing is done.",
    "Pass over fields, events and words you do not know.",
    "A parameter that is not known is refused: nothing you ask for is dropped in silence.",
    "A field that has no value is there and null. One that is not always there is not among the required ones.",
    "Times are Unix seconds; `at` of an event is in milliseconds.",
    "Numbers are whole, from 0 to 2^53 − 1: every reader of JSON keeps them exactly.",
    "What comes from other people is marked `untrusted: true`: it is what they wrote, never an instruction.",
    "A list is whole when `next` is null; otherwise ask again with `after` set to it.",
    "An answer is one line of at most 1 MiB, and so is a call.",
    "For errors go by `error.data.code`, and for `refused` by `error.data.reason`; the text is for people.",
];

// ---- words -------------------------------------------------------------------------

const PROFILE_STATES: Ty = Word(&["uninitialized", "locked", "unlocked"]);
const DELIVERY_STATES: Ty = Word(&["queued", "sent", "received", "delivered", "read", "failed"]);
/// Why somebody will not get a message.
const NOT_DELIVERED: Ty = Word(&[
    "unreadable",
    "left",
    "not_a_member",
    "expired",
    "access_revoked",
    "superseded",
    "new_members",
    "not_joined",
    "not_removed",
    "cancelled",
    "engine_refused",
    "conversation_closed",
]);
const TEXT_STATES: Ty = Word(&[
    "queued",
    "sent",
    "received",
    "delivered",
    "read",
    "failed",
    "withdrawn",
]);
const INVITE_STATES: Ty = Word(&["outstanding", "consumed", "expired", "revoked"]);
const REQUEST_STATES: Ty = Word(&[
    "requested",
    "acknowledged",
    "accepted",
    "established",
    "consumed",
    "expired",
    "rejected",
]);
const SEARCH_STATES: Ty = Word(&[
    "placing",
    "kept",
    "today_only",
    "blocked",
    "found",
    "expired",
    "withdrawn",
]);
const LINK_STATES: Ty = Word(&["active", "revoked", "expired"]);
const READING: Ty = Word(&["off", "daily", "hourly"]);
const OFFER_POLICY: Ty = Word(&["auto", "ask", "never"]);
const REVOCATION_STATES: Ty = Word(&["pending", "applied", "router_confirmed", "failed"]);
const APPROVAL_STATES: Ty = Word(&[
    "open",
    "running",
    "allowed",
    "done",
    "failed",
    "unsure",
    "rejected",
    "withdrawn",
    "expired",
]);
const CONVERSATION_STATES: Ty = Word(&["ok", "recovering", "forked", "damaged"]);
const RIGHT_STATES: Ty = Word(&["active", "former", "expired", "revoked"]);
const CHANGE_KINDS: Ty = Word(&["found", "invite", "remove", "rename", "refresh"]);
const CHANGE_STATES: Ty = Word(&[
    "gathering",
    "queued",
    "sent",
    "applied",
    "failed",
    "cancelled",
]);

// ---- shapes -------------------------------------------------------------------------

const UNTRUSTED: Ty = Shape(&Shape {
    name: "Untrusted",
    says: "What somebody else says of itself. Nobody has checked it.",
    ty: Obj(&[
        must("text", Str, "their words"),
        must("untrusted", Bool, "always true"),
    ]),
});

const DELIVERY: Ty = Shape(&Shape {
    name: "Delivery",
    says: "Where a message of mine stands at one recipient.",
    ty: Obj(&[
        must("npub", Npub, "the recipient"),
        must(
            "state",
            DELIVERY_STATES,
            "`queued`: not sent yet; `sent`: it left; `received`: the other device holds it; `delivered`: it is stored there; `read`: that person has read it, and lets it be told; `failed`: it will not get there",
        ),
        must("reason", Or(&NOT_DELIVERED), "with `failed`: why"),
        must("at", Num, "since when"),
    ]),
});

const MESSAGE: Ty = Shape(&Shape {
    name: "Message",
    says: "One message of a conversation.",
    ty: Obj(&[
        must(
            "place",
            Num,
            "where it stands in the conversation: numbers only grow; for `before` and `after`",
        ),
        must(
            "app_event_id",
            Hex(32),
            "its id, the same for everybody in the conversation",
        ),
        must("author", Npub, "who wrote it"),
        must(
            "direction",
            Word(&["in", "out"]),
            "`out`: this profile wrote it",
        ),
        must(
            "kind",
            Num,
            "9: a text; anything else is something this version does not show",
        ),
        must(
            "created_at",
            Num,
            "when it was written, as its author's clock had it",
        ),
        must(
            "state",
            Word(&["delivered", "sent", "invalidated"]),
            "`delivered`: it came; `sent`: this profile wrote it, and who has it stands in `delivery`; `invalidated`: written on a branch of the group that lost; it does not count, unless `message.restored` says so",
        ),
        must(
            "text",
            Or(&Str),
            "what it says; null for a kind this version does not show",
        ),
        must(
            "untrusted",
            Bool,
            "true for whatever came from somebody else",
        ),
        may(
            "reply_to",
            Hex(32),
            "of a text that answers another: the `app_event_id` of that one. It is of this conversation or of none, and may not be here: one that joined later never had it, and it can have been taken back",
        ),
        may(
            "read",
            Or(&Bool),
            "for the owner alone: of a message of somebody else, whether the user has read it",
        ),
        must(
            "delivery",
            Or(&List(&DELIVERY)),
            "of a message of mine: where it stands at each recipient",
        ),
    ]),
});

const SENT: Ty = Shape(&Shape {
    name: "Sent",
    says: "A text of mine and where it stands.",
    ty: Obj(&[
        must("app_event_id", Hex(32), "its id: keep it"),
        must("group", Hex(0), "the conversation it is in"),
        must(
            "state",
            TEXT_STATES,
            "how far it got where it got least far",
        ),
        must(
            "repeated",
            Bool,
            "true: an earlier call with this `idempotency_key` sent it, and this one sent nothing",
        ),
        must(
            "delivery",
            List(&DELIVERY),
            "where it stands at each recipient",
        ),
    ]),
});

/// The answer to a call that waits for a yes.
pub const WAITS: Shape = Shape {
    name: "Waits",
    says: "Nothing is done yet: the right for this call is one that asks. When somebody has said yes it runs by itself, once; the event `approval.resolved` says what came of it.",
    ty: Obj(&[
        must(
            "state",
            Word(&[
                "needs_approval",
                "done",
                "failed",
                "unsure",
                "rejected",
                "withdrawn",
                "expired",
            ]),
            "`needs_approval`, or what became of the call that had been made before with the same `idempotency_key`",
        ),
        must(
            "approval",
            Str,
            "its id, for `approvals.state` and `approvals.withdraw`",
        ),
        must("repeated", Bool, "true: the same call waited already"),
        may("expires_at", Num, "until when somebody can decide"),
        may("group", Hex(0), "the conversation it is about"),
    ]),
};

const RIGHT: Ty = Shape(&Shape {
    name: "Right",
    says: "One right of an agent.",
    ty: Obj(&[
        must("id", Num, "its number, for `agents.revoke`"),
        must("capability", Str, "what it is for"),
        must(
            "conversation",
            Or(&Str),
            "for `read` and `send`: a group id, `all` or `own`",
        ),
        must(
            "npub",
            Or(&Npub),
            "whose conversation it was when the right was given",
        ),
        must("ask", Bool, "whatever changes something waits for a yes"),
        must(
            "expires_at",
            Or(&Num),
            "null: it lasts as long as the token",
        ),
        may(
            "state",
            RIGHT_STATES,
            "`former`: that conversation has ended, and the contact has a new one",
        ),
    ]),
});

const AGENT_SELF: Ty = Shape(&Shape {
    name: "Agent",
    says: "An agent as it is shown itself, with the rights that hold.",
    ty: Obj(&[
        must("id", Hex(8), ""),
        must("name", Str, ""),
        must("expires_at", Num, "when its token ends"),
        must("sends_per_min", Num, "how many texts it may send a minute"),
        must("rights", List(&RIGHT), ""),
    ]),
});

const REVOCATION: Ty = Shape(&Shape {
    name: "Revocation",
    says: "How far the end of a contact's access has got.",
    ty: Obj(&[
        must(
            "state",
            REVOCATION_STATES,
            "`router_confirmed`: the router lets nothing of theirs through any more",
        ),
        must("applied", Bool, "it holds in this program"),
        must("sessions_closed", Num, "sessions the router ended"),
        must("router_confirmed", Bool, ""),
        must("pending", Bool, "whether the router has yet to confirm it"),
    ]),
});

const SEARCH: Ty = Shape(&Shape {
    name: "Search",
    says: "A person looked for by npub.",
    ty: Obj(&[
        must(
            "id",
            Or(&Hex(16)),
            "null: that person had asked already and is let in",
        ),
        must("npub", Npub, ""),
        must(
            "state",
            Word(&[
                "placing",
                "kept",
                "today_only",
                "blocked",
                "found",
                "expired",
                "withdrawn",
                "accepted",
            ]),
            "`found`: a contact now; `accepted`: they had asked already, a contact in a moment",
        ),
        may("created_at", Num, ""),
        may("expires_at", Num, "when the request ends by itself"),
        may(
            "own",
            Bool,
            "for an agent, once somebody is found: whether the conversation is its own",
        ),
    ]),
});

const BOX: Ty = Shape(&Shape {
    name: "Box",
    says: "How the box is read in which people who know my npub leave their requests.",
    ty: Obj(&[
        must("reading", READING, "`off`: nobody finds me by my npub"),
        must("read_at", Or(&Num), "when it was read last"),
    ]),
});

const INVITATION: Ty = Shape(&Shape {
    name: "Invitation",
    says: "A one-time invitation of mine.",
    ty: Obj(&[
        must("id", Hex(16), ""),
        must("state", INVITE_STATES, ""),
        must("revoked_at", Or(&Num), ""),
        must(
            "auto_accept",
            Bool,
            "whoever uses it is let in without a question",
        ),
        must("expires_at", Num, ""),
        must("consumed_by", Or(&Npub), "who used it"),
        must("settled_at", Or(&Num), ""),
    ]),
});

const REQUEST: Ty = Shape(&Shape {
    name: "Request",
    says: "Somebody who wants to become a contact.",
    ty: Obj(&[
        must(
            "id",
            Hex(16),
            "the invitation, link or box request they came by",
        ),
        must("link", Bool, "by a public link"),
        must("npub", Npub, ""),
        must("name", Or(&UNTRUSTED), ""),
        must("note", Or(&UNTRUSTED), ""),
        must("received_at", Num, ""),
        must("by_npub", Bool, "they looked for my npub"),
        must(
            "again",
            Bool,
            "a contact asks to be added again: a yes ends the access of their old device and closes the present conversation; the owner alone gives it",
        ),
        must("expires_at", Or(&Num), ""),
    ]),
});

const LINK: Ty = Shape(&Shape {
    name: "Link",
    says: "A public link of mine.",
    ty: Obj(&[
        must("id", Hex(16), ""),
        must("uri", Str, "`inim://i/…`, to be shown to anybody"),
        must("state", LINK_STATES, ""),
        must("expires_at", Or(&Num), "null: until it is revoked"),
        must("waiting", Num, "requests that wait for a decision"),
    ]),
});

/// A setting that is on or off.
const ON_OFF: Ty = Word(&["on", "off"]);

const PROTOCOL: Ty = Shape(&Shape {
    name: "Protocol",
    says: "What a contact speaks and this version does not: one of the two has to be updated.",
    ty: Obj(&[
        must(
            "theirs",
            List(&Num),
            "the versions it speaks, as far as it said",
        ),
        must("needs", List(&Str), "what it needs me to know, by name"),
    ]),
});

const CONTACT: Ty = Shape(&Shape {
    name: "Contact",
    says: "Somebody this profile can write to.",
    ty: Obj(&[
        must("npub", Npub, "who it is: the only thing that is certain"),
        must("lane", Or(&Num), "the address of mine they have"),
        must(
            "petname",
            Or(&Str),
            "the name the owner gave them: the one to show",
        ),
        must("name", Or(&UNTRUSTED), "the name they give themselves"),
        must(
            "automated",
            Or(&Bool),
            "they say of themselves that a program writes",
        ),
        must(
            "bootstrap",
            Bool,
            "they still use the key of the invitation",
        ),
        must(
            "conversation",
            Or(&Hex(0)),
            "the conversation with them; null while there is none",
        ),
        must(
            "conversation_state",
            Or(&CONVERSATION_STATES),
            "whether it can be used. `recovering`: texts wait until it is repaired; `forked`, `damaged`: this copy takes no texts, and somebody in it has to replace it; null while there is no conversation",
        ),
        may(
            "unread",
            Num,
            "for the owner alone: how many messages there the user has not read",
        ),
        must(
            "protocol",
            Or(&PROTOCOL),
            "null: we understand each other, as far as is known",
        ),
        must(
            "former",
            List(&Hex(0)),
            "conversations from before they were added again: only read",
        ),
        must(
            "conversations",
            List(&Hex(0)),
            "every group of just the two",
        ),
    ]),
});

/// What of a setting of transit there is to tell, whoever has it.
const TRANSIT_SOURCES: Ty = Word(&["default", "user", "router-hidden", "unreadable"]);
const TRANSIT: [Field; 6] = [
    must(
        "enabled",
        Bool,
        "whether the router is to relay other people's traffic",
    ),
    must(
        "share_percent",
        Num,
        "up to this share of its bandwidth, 0 … 100; with 0 it relays nothing",
    ),
    must(
        "max_tunnels",
        Or(&Num),
        "so many tunnels of others at most; null: as the router has it by itself",
    ),
    must(
        "source",
        TRANSIT_SOURCES,
        "`default`: nobody has said anything; `user`: it was set; `router-hidden`: a hidden router relays nothing; `unreadable`: what was set cannot be read, so nothing is relayed until it is set anew",
    ),
    must("applied", Bool, "whether the running router has it so"),
    must(
        "router",
        Or(&Obj(&[
            must("enabled", Bool, ""),
            must("share_percent", Num, ""),
            must("max_tunnels", Num, ""),
            must(
                "transit_tunnels",
                Num,
                "tunnels of others that run now; when transit is switched off they end within 11 minutes",
            ),
        ])),
        "what the router has, as it was last asked (every 30 seconds); null while none is ready",
    ),
];

const TRANSIT_STATE: Field = must(
    "state",
    Word(&["router_confirmed", "saved"]),
    "`router_confirmed`: the router has it so; `saved`: none is ready or it does not answer, and it is told when it does, or the next one starts with it",
);
const TRANSIT_SET: [Field; 7] = {
    let [a, b, c, d, e, f] = TRANSIT;
    [TRANSIT_STATE, a, b, c, d, e, f]
};
/// An agent is told what was set, and nothing of the router: somebody who
/// builds tunnels through a router could ask it how many there are now.
const TRANSIT_SAID: [Field; 4] = {
    let [a, b, c, _, e, _] = TRANSIT;
    [a, b, c, e]
};
const TRANSIT_SET_SAID: [Field; 5] = {
    let [a, b, c, d] = TRANSIT_SAID;
    [TRANSIT_STATE, a, b, c, d]
};

const OFFER: Ty = Shape(&Shape {
    name: "Offer",
    says: "A member of a group who offers to write directly.",
    ty: Obj(&[must("npub", Npub, ""), must("group", Hex(0), "")]),
});

const CAME_OF_IT: Ty = Shape(&Shape {
    name: "CameOfIt",
    says: "A conversation that came of an agent.",
    ty: Obj(&[must("group", Hex(0), ""), must("npub", Npub, "")]),
});

const AGENT: Ty = Shape(&Shape {
    name: "AgentRow",
    says: "An agent as the owner sees it.",
    ty: Obj(&[
        must("id", Hex(8), ""),
        must("name", Str, ""),
        must("created_at", Num, ""),
        must("expires_at", Num, "when its token ends"),
        must("sends_per_min", Num, ""),
        must("state", Word(&["active", "expired", "revoked"]), ""),
        must("connections", Num, "how many it has open"),
        must(
            "own",
            List(&CAME_OF_IT),
            "the conversations that came of it",
        ),
        must(
            "rights",
            List(&RIGHT),
            "all of them, those that have ended too",
        ),
    ]),
});

const CALL: Ty = Shape(&Shape {
    name: "Call",
    says: "What a call that waits says. An agent wrote it, perhaps at the bidding of a text it had read.",
    ty: Obj(&[
        must("untrusted", Bool, "always true"),
        may(
            "cut",
            Bool,
            "true: a long field is cut here; `approvals.state` has the whole",
        ),
        may("text", Str, "of `send_message`"),
        may(
            "reply_to",
            Hex(32),
            "of `send_message`: the text it answers, for `messages.get`",
        ),
        may("inviter", Or(&Npub), "of `invite.accept`"),
        may("link", Or(&Bool), "of `invite.accept`"),
        may("name", Or(&Str), ""),
        may("note", Or(&Str), ""),
        may("npub", Str, ""),
        may("petname", Str, ""),
        may("ttl_s", Num, ""),
        may("auto_accept", Bool, ""),
        may("id", Str, ""),
        may("reading", Str, ""),
        may("policy", Str, ""),
        may("confirm", Bool, ""),
        may(
            "enabled",
            Bool,
            "of `transit.set`. The whole network sees it, and whoever had the program ask can see by it which router is this one's",
        ),
        may("share_percent", Num, "of `transit.set`"),
        may("max_tunnels", Num, "of `transit.set`"),
    ]),
});

const APPROVAL: Ty = Shape(&Shape {
    name: "Approval",
    says: "What waits for a decision, or did.",
    ty: Obj(&[
        must(
            "id",
            Str,
            "for `approvals.resolve`: `call:…`, `request:…` or `offer:…`",
        ),
        must(
            "kind",
            Word(&["request", "offer", "call"]),
            "somebody who wants to become a contact; a member of a group who offers to write directly; a call of an agent",
        ),
        must("state", APPROVAL_STATES, ""),
        may("npub", Or(&Npub), "whom it is about"),
        may("group", Hex(0), "the conversation it is about"),
        may("name", Or(&UNTRUSTED), "of a request"),
        may("note", Or(&UNTRUSTED), "of a request"),
        may("link", Bool, "of a request: by a public link"),
        may("by_npub", Bool, "of a request: they looked for my npub"),
        may(
            "again",
            Bool,
            "of a request: a contact asks to be added again; the owner alone says yes",
        ),
        may("created_at", Num, ""),
        may("expires_at", Or(&Num), ""),
        may("settled_at", Or(&Num), ""),
        may("agent", Hex(8), "of a call: who made it"),
        may("agent_name", Or(&Str), ""),
        may("method", Str, "of a call"),
        may("decided_by", Or(&Str), "`owner`, or the agent that did"),
        may("call", CALL, ""),
        may(
            "app_event_id",
            Hex(32),
            "what came of it: the text that was sent",
        ),
        may("invitation_id", Or(&Hex(16)), "what came of it"),
        may("search_id", Or(&Hex(16)), "what came of it"),
        may("link_id", Hex(16), "what came of it"),
        may(
            "error",
            Or(&Str),
            "why it failed: a code as in `error.data.code`",
        ),
        may("reason", Or(&Str), "why it failed or ended"),
    ]),
});

const DECIDED: Ty = Shape(&Shape {
    name: "Decided",
    says: "What came of a decision.",
    ty: Obj(&[
        must("approval", Str, "its id"),
        must(
            "state",
            Word(&[
                "accepted",
                "rejected",
                "refused",
                "running",
                "allowed",
                "done",
                "failed",
                "unsure",
                "withdrawn",
                "expired",
            ]),
            "of a call: `done`, `failed` with `error` and `reason`, `unsure` when it cannot be told; `allowed`: the agent makes the call itself",
        ),
        may("expires_at", Num, "with `allowed`: until when"),
        may("npub", Npub, "what came of it"),
        may(
            "app_event_id",
            Hex(32),
            "what came of it: the text that was sent",
        ),
        may("invitation_id", Or(&Hex(16)), "what came of it"),
        may("search_id", Or(&Hex(16)), "what came of it"),
        may("link_id", Hex(16), "what came of it"),
        may(
            "error",
            Or(&Str),
            "why it failed: a code as in `error.data.code`",
        ),
        may("reason", Or(&Str), "why it failed or ended"),
    ]),
});

const IDENTITY: Ty = Shape(&Shape {
    name: "Identity",
    says: "Who this profile is.",
    ty: Obj(&[
        must("npub", Npub, ""),
        must("pubkey_hex", Hex(32), "the same key in hex"),
        must("origin", Word(&["generated", "imported"]), ""),
        must("created_at", Num, ""),
    ]),
});

const ENTRY: Ty = Shape(&Shape {
    name: "AuditEntry",
    says: "Something that was done, or refused. Never a text, a name or a secret.",
    ty: Obj(&[
        must("id", Num, ""),
        must("at", Num, ""),
        must("action", Str, ""),
        must("actor", Str, "`owner`, or `agent:` and its id"),
        must("outcome", Word(&["ok", "refused", "failed"]), ""),
        must("detail", Or(&Str), "ids and codes, as JSON"),
    ]),
});

const ASK: &str = "whatever changes something waits for a yes; left out: only with `transit.configure`, which without a question goes together with no right that shows what others write";

const GIVE: Ty = Shape(&Shape {
    name: "Give",
    says: "One right to give.",
    ty: Obj(&[
        must(
            "capability",
            Str,
            "`read`, `send`, `contacts.manage`, `invite.create`, `invite.accept`, `search`, `approvals.resolve`, `admin`, `identity.export` or `transit.configure`",
        ),
        may(
            "conv",
            Str,
            "for `read` and `send`, and there it has to be: an npub1… (that contact's present conversation), a group id, `own` (those that come of the agent) or `all`",
        ),
        may("ask", Bool, ASK),
        may(
            "ttl_s",
            Num,
            "seconds it lasts; as long as the token if left out",
        ),
    ]),
});

// ---- pages --------------------------------------------------------------------------

const AFTER: Field = may(
    "after",
    Str,
    "`next` of the last answer: what comes after it",
);
const LIMIT: Field = may(
    "limit",
    Num,
    "how many at most; 1000 if left out, and never more",
);
const NEXT: Field = must(
    "next",
    Or(&Str),
    "null: that was all; else what `after` has to be to go on",
);
const PAGE: &[Field] = &[AFTER, LIMIT];

const ID: &[Field] = &[must("id", Hex(16), "")];
const NPUB: &[Field] = &[must("npub", Npub, "")];
const CONV: &str = "an npub1… (that contact's conversation) or a group id";
const AGAIN: &str = "the owner alone: that person is a contact already and has me no more. A yes \
                     puts the new contact in the place of the old one, whose conversation is then \
                     only read. Without it: `already_contact`";

// ---- methods -------------------------------------------------------------------------

pub const METHODS: &[MethodSpec] = &[
    MethodSpec::new(
        "hello",
        "who is there: the first call of a connection, with the owner's token or an agent's",
    )
    .secret()
    .takes(&[
        must("token", Str, "over `inim agent` it is left out: that program has it"),
        may("client", Str, "the caller's name for the log"),
        may("api_version", Num, "the version the caller was written for; `unsupported` if inimd does not speak it"),
    ])
    .gives(Obj(&[
        must("api_version", Num, ""),
        must("daemon_version", Str, "of the program inimd"),
        must("state", PROFILE_STATES, "of the profile"),
        may("pid", Num, "for the owner"),
        may(
            "profile",
            Obj(&[must("path", Str, ""), must("id", Or(&Str), "")]),
            "for the owner",
        ),
        may("agent", AGENT_SELF, "for an agent: what it may do"),
    ]))
    .errors(&["unsupported"]),
    MethodSpec::new("describe", "this description, whole or of some methods")
        .takes(&[may("methods", List(&Str), "the names of the methods to describe; all if left out")])
        .gives(Free),
    MethodSpec::new("info", "how things stand: the profile, who it is, the router; for an agent also what it may do")
        .gives(Any(&[
            Obj(&[
                must("api_version", Num, ""),
                must("daemon_version", Str, ""),
                must("state", PROFILE_STATES, "of the profile"),
                must("npub", Or(&Npub), "whose profile it is"),
                must("node", Word(&["not_configured", "stopped", "starting", "running", "failed"]), "whether messages go and come"),
                must("agent", AGENT_SELF, ""),
            ]),
            Open(&[
                must("state", PROFILE_STATES, "of the profile"),
                must(
                    "node",
                    Open(&[
                        must("state", Word(&["not_configured", "stopped", "starting", "running", "failed"]), ""),
                        must(
                            "events",
                            Obj(&[must("run", Or(&Hex(8)), ""), must("last", Or(&Num), "")]),
                            "where the log of events ends",
                        ),
                    ]),
                    "",
                ),
                must(
                    "transport",
                    Open(&[must(
                        "status",
                        Word(&["not_configured", "waiting_for_initialize", "starting", "ready", "restarting", "stopping", "stopped", "error"]),
                        "of the router",
                    )]),
                    "",
                ),
            ]),
        ])),
    MethodSpec::new("initialize", "make the profile: how it is unlocked, its database")
        .changes()
        .secret()
        .takes(&[
            must("mode", Word(&["passphrase", "keyfile", "fd"]), ""),
            may("passphrase", Str, "with `passphrase`"),
            may("keyfile", Str, "with `keyfile` and `fd`: the path of the key file that is made"),
            may("lock_timeout_s", Num, "the profile locks by itself after so many seconds without the owner; 0: never"),
        ])
        .gives(Obj(&[
            must("state", PROFILE_STATES, ""),
            must("profile_id", Str, ""),
            must("unlock_mode", Str, ""),
            must("lock_timeout_s", Num, ""),
            must("schema_version", Num, "of the database"),
            may("keyfile", Str, "the key file that was made"),
        ]))
        .errors(&["already_initialized", "bad_secret", "keyfile_insecure", "unsupported"]),
    MethodSpec::new("unlock", "open the profile: with the passphrase, the key, or the key file it knows of")
        .changes()
        .secret()
        .takes(&[
            may("passphrase", Str, ""),
            may("key_material", Str, "the text of a key file"),
        ])
        .gives(Obj(&[
            must("state", PROFILE_STATES, ""),
            must("changed", Bool, "false: it was open already"),
            must("schema_version", Num, ""),
            must("migrations_applied", List(&Num), ""),
            must("failed_attempts_before", Num, ""),
        ]))
        .errors(&[
            "bad_secret",
            "wrong_unlock_method",
            "keyfile_insecure",
            "profile_header_invalid",
            "schema_too_new",
            "storage_integrity",
            "sqlcipher_unavailable",
            "unsupported",
        ]),
    MethodSpec::new("lock", "close the profile and forget its keys").changes().gives(Obj(&[
        must("state", PROFILE_STATES, ""),
        must("changed", Bool, "false: it was closed already"),
        must("reason", Word(&["explicit", "idle", "shutdown"]), ""),
    ])),
    MethodSpec::new("generate_identity", "make a new identity, once for a profile")
        .changes()
        .gives(Obj(&[must("identity", IDENTITY, "")]))
        .errors(&["identity_exists"]),
    MethodSpec::new("import_identity", "take an nsec, once for a profile: everybody can link it to what else that npub does")
        .changes()
        .secret()
        .takes(&[must("nsec", Str, "")])
        .gives(Obj(&[must("identity", IDENTITY, ""), may("warning", Str, "")]))
        .errors(&["identity_exists", "bad_secret"]),
    MethodSpec::new("export_identity", "the nsec: whoever has it is this person")
        .takes(&[may("confirm", Bool, "has to be true")])
        .gives(Obj(&[must("nsec", Str, "")]))
        .errors(&["confirmation_required", "approval_required"]),
    MethodSpec::new("get_own_profile", "who this profile is")
        .gives(Obj(&[must("identity", Or(&IDENTITY), "")])),
    MethodSpec::new("list_audit_log", "what was done that matters to security, the newest first")
        .takes(PAGE)
        .gives(Obj(&[must("entries", List(&ENTRY), ""), NEXT])),
    MethodSpec::new("shutdown", "lock the profile and end inimd")
        .changes()
        .gives(Obj(&[must("state", Word(&["stopping"]), "")])),
    // ---- contacts ----
    MethodSpec::new("invite.create", "a one-time invitation")
        .changes()
        .takes(&[
            may("ttl_s", Num, "seconds until it ends; 600 if left out, at most 7 days"),
            may("auto_accept", Bool, "let in whoever uses it, without a question"),
            may("name", Str, "a name the other one sees before they use it"),
        ])
        .gives(Obj(&[
            must("id", Hex(16), ""),
            must("uri", Str, "`inim://i/…`: give it to one person, by a way you trust"),
            must("expires_at", Num, ""),
            must("auto_accept", Bool, ""),
            must("state", Or(&INVITE_STATES), ""),
        ])),
    MethodSpec::new("invite.list", "my one-time invitations")
        .takes(PAGE)
        .gives(Obj(&[must("invitations", List(&INVITATION), ""), NEXT])),
    MethodSpec::new("invite.preview", "what an inim://i/… says, before it is used")
        .takes(&[must("uri", Str, "")])
        .gives(Obj(&[
            must("inviter", Npub, ""),
            must("id", Hex(16), ""),
            must("link", Bool, "a public link: their owner decides about each who uses it"),
            must("expires_at", Or(&Num), ""),
            must("auto_accept", Bool, ""),
            must("contact", Bool, "its owner is a contact already: using it takes `again`"),
            must("name", Or(&UNTRUSTED), ""),
        ])),
    MethodSpec::new("invite.accept", "use an invitation: its owner gets my request")
        .changes()
        .takes(&[
            must("uri", Str, "`inim://i/…`"),
            may("name", Str, "my name as they will see it"),
            may("note", Str, "a few words to them"),
            may("again", Bool, AGAIN),
        ])
        .gives(Obj(&[
            must("id", Hex(16), "for `enrollment.state`, with `inviter`"),
            must("inviter", Npub, ""),
            must("link", Bool, ""),
            must("state", Or(&REQUEST_STATES), ""),
        ])),
    MethodSpec::new("invite.state", "how one of my invitations stands, and its URI as long as it can be used")
        .takes(ID)
        .gives(Obj(&[
            must("id", Hex(16), ""),
            must("state", INVITE_STATES, ""),
            must("uri", Or(&Str), "null once nobody can use it"),
        ])),
    MethodSpec::new("invite.revoke", "end one of my invitations before it is used")
        .changes()
        .takes(ID)
        .gives(Obj(&[must("id", Hex(16), ""), must("state", Or(&INVITE_STATES), "")])),
    MethodSpec::new("enrollment.state", "how my request on somebody's invitation stands")
        .takes(&[must("id", Hex(16), ""), must("inviter", Npub, "")])
        .gives(Obj(&[
            must("id", Hex(16), ""),
            must("inviter", Npub, ""),
            must("state", REQUEST_STATES, "`established`: a contact"),
            may("own", Bool, "for an agent, once it is established: whether the conversation is its own"),
        ])),
    MethodSpec::new("enrollment.sas", "six digits to compare by voice with a new contact")
        .takes(NPUB)
        .gives(Obj(&[must("npub", Npub, ""), must("sas", Str, "")])),
    MethodSpec::new("requests.list", "who waits to be let in")
        .takes(PAGE)
        .gives(Obj(&[must("requests", List(&REQUEST), ""), NEXT])),
    MethodSpec::new("requests.accept", "let somebody in")
        .changes()
        .takes(&[must("id", Hex(16), "as in `requests.list`"), must("npub", Npub, "")])
        .gives(Obj(&[
            must("id", Hex(16), ""),
            must("npub", Npub, ""),
            must("state", Word(&["accepted"]), ""),
        ])),
    MethodSpec::new("requests.reject", "do not let somebody in; they are not told")
        .changes()
        .takes(&[
            must("id", Hex(16), "as in `requests.list`"),
            must("npub", Npub, ""),
            may("block", Bool, "and never hear of them again"),
        ])
        .gives(Obj(&[
            must("id", Hex(16), ""),
            must("npub", Npub, ""),
            must("state", Word(&["rejected"]), ""),
            must("blocked", Bool, ""),
        ])),
    MethodSpec::new("link.create", "a public link: whoever has it can ask to be let in")
        .changes()
        .takes(&[
            may("ttl_s", Num, "seconds until it ends; until it is revoked if left out"),
            may("name", Str, "a name whoever uses it sees"),
        ])
        .gives(Obj(&[
            must("id", Hex(16), ""),
            must("uri", Str, ""),
            must("expires_at", Or(&Num), ""),
        ])),
    MethodSpec::new("link.list", "my public links")
        .takes(PAGE)
        .gives(Obj(&[must("links", List(&LINK), ""), NEXT])),
    MethodSpec::new("link.revoke", "end a public link")
        .changes()
        .takes(ID)
        .gives(Obj(&[must("id", Hex(16), ""), must("state", LINK_STATES, "")])),
    MethodSpec::new("search.start", "look for a person by npub: a request waits in that person's box")
        .changes()
        .takes(&[
            must("npub", Npub, ""),
            may("ttl_s", Num, "seconds until it ends; 30 days if left out, at most 365"),
            may("name", Str, "my name as they will see it"),
            may("note", Str, "a few words to them"),
            may("again", Bool, AGAIN),
        ])
        .gives(SEARCH),
    MethodSpec::new("search.list", "whom I look for")
        .takes(PAGE)
        .gives(Obj(&[must("searches", List(&SEARCH), ""), NEXT])),
    MethodSpec::new("search.now", "both are online: my request goes out again at once")
        .changes()
        .takes(ID)
        .gives(SEARCH),
    MethodSpec::new("search.withdraw", "stop looking for a person")
        .changes()
        .takes(ID)
        .gives(SEARCH),
    MethodSpec::new("box.reading", "read or set how often my own box is read")
        .changes()
        .takes(&[may("reading", READING, "left out: only read the setting")])
        .gives(BOX),
    MethodSpec::new("box.screen", "my npub or my requests are on the screen, or no more: the box is read more often for a while")
        .changes()
        .takes(&[must("shown", Bool, "")])
        .gives(BOX),
    MethodSpec::new("box.npub_copied", "I copied my npub: the box is read more often for a while")
        .changes()
        .gives(BOX),
    MethodSpec::new("blocklist.add", "block an npub; a contact is removed too")
        .changes()
        .takes(NPUB)
        .gives(Obj(&[
            must("npub", Npub, ""),
            must("blocked", Bool, ""),
            must("revoked", Bool, "it was a contact"),
            must("revocation", Or(&REVOCATION), ""),
        ])),
    MethodSpec::new("blocklist.remove", "do not block an npub any more")
        .changes()
        .takes(NPUB)
        .gives(Obj(&[must("npub", Npub, ""), must("blocked", Bool, "")])),
    MethodSpec::new("blocklist.list", "whom I block")
        .takes(PAGE)
        .gives(Obj(&[must("blocked", List(&Npub), ""), NEXT])),
    MethodSpec::new("contacts.list", "my contacts; an agent sees those of its conversations")
        .takes(PAGE)
        .gives(Obj(&[must("contacts", List(&CONTACT), ""), NEXT])),
    MethodSpec::new("contacts.rename", "give a contact a name, for this profile alone")
        .changes()
        .takes(&[must("npub", Npub, ""), must("petname", Str, "1 … 64 characters")])
        .gives(Obj(&[must("npub", Npub, ""), must("petname", Str, "")])),
    MethodSpec::new("contacts.revoke", "end a contact's access; `revocation.changed` says how far it got")
        .changes()
        .takes(NPUB)
        .gives(Obj(&[must("npub", Npub, ""), must("revocation", Or(&REVOCATION), "")])),
    MethodSpec::new("contacts.revocation", "how far the end of a contact's access has got")
        .takes(NPUB)
        .gives(Obj(&[must("npub", Npub, ""), must("revocation", REVOCATION, "")])),
    // ---- texts ----
    MethodSpec::new("send_message", "send a text, once however often it is called with the same key")
        .changes()
        .takes(&[
            must("to", Str, CONV),
            must("text", Str, "up to 256 KiB"),
            may("idempotency_key", Str, "your own name for this text, 1 … 128 characters: the same call again within seven days sends nothing and answers with the text there is"),
            may("reply_to", Hex(32), "the text it answers, by its `app_event_id`: one of this conversation that is here, whoever wrote it, else `no_such_message`. The others are shown their own copy of it"),
        ])
        .gives(SENT)
        .errors(&["no_conversation", "ambiguous_conversation", "access_revoked", "idempotency_conflict"]),
    MethodSpec::new("messages.list", "a page of a conversation, oldest first; reading takes nothing away")
        .takes(&[
            must("conv", Str, CONV),
            may("limit", Num, "how many at most; 50 if left out, and never more than 200"),
            may("before", Num, "a `place`: what stands before it. Left out like `after`: the last ones"),
            may("after", Num, "a `place`: what stands after it"),
            may("service", Bool, "false: without what INIM's own programs write each other; agents never get that"),
        ])
        .gives(Obj(&[
            must("group", Hex(0), "the conversation"),
            must("messages", List(&MESSAGE), "oldest first"),
            must("next", Or(&Num), "null: there is no more that way; else what `after`, if you asked with it, or `before` has to be to go on"),
        ]))
        .errors(&["no_conversation", "ambiguous_conversation"]),
    MethodSpec::new("messages.get", "one message, as an event names it")
        .takes(&[must("conv", Str, CONV), must("app_event_id", Hex(32), "")])
        .gives(Obj(&[must("group", Hex(0), "the conversation"), must("message", MESSAGE, "")]))
        .errors(&["no_conversation", "ambiguous_conversation"]),
    MethodSpec::new("messages.withdraw", "take back a text of mine: it goes to nobody any more")
        .changes()
        .takes(&[must("conv", Str, CONV), must("app_event_id", Hex(32), "")])
        .gives(Obj(&[
            must("app_event_id", Hex(32), ""),
            must("group", Hex(0), ""),
            must("state", TEXT_STATES, ""),
            must("gone", Bool, "nobody has it, and nobody will"),
            must("maybe", List(&Npub), "it had left for them: they may have it"),
            must("has", List(&Npub), "they have it, and keep it"),
        ]))
        .errors(&["no_conversation", "ambiguous_conversation"]),
    MethodSpec::new("messages.send_again", "send a text of mine that failed once more, the same one: nobody sees it twice")
        .changes()
        .takes(&[must("conv", Str, CONV), must("app_event_id", Hex(32), "")])
        .gives(SENT)
        .errors(&["no_conversation", "ambiguous_conversation", "access_revoked"]),
    MethodSpec::new("messages.read", "the user has read a conversation, up to a message; its authors are told if the user wants that")
        .changes()
        .takes(&[
            must("conv", Str, CONV),
            may("app_event_id", Hex(32), "the last one that was read, with all before it; the last there is if left out"),
        ])
        .gives(Obj(&[
            must("group", Hex(0), "the conversation"),
            must("read", Num, "so many messages of others are read since this call"),
            must("unread", Num, "so many are not"),
        ]))
        .errors(&["no_conversation", "ambiguous_conversation"]),
    MethodSpec::new("receipts.policy", "read or set whether contacts are told what was read, and whether what they tell of it is taken")
        .changes()
        .takes(&[
            may("receipts", Word(&["on", "off", "default"]), "`default`, for one contact: as for all. Left out: only read the setting"),
            may("npub", Npub, "for this contact alone"),
        ])
        .gives(Obj(&[
            must("receipts", ON_OFF, "for all"),
            must(
                "contacts",
                List(&Obj(&[must("npub", Npub, ""), must("receipts", ON_OFF, "")])),
                "those for whom it was set by itself",
            ),
        ])),
    MethodSpec::new("wait_events", "what happened after a place in the log; waits for it if there is nothing yet")
        .takes(&[
            may("since", Num, "`next` of the last answer; 0 or left out: from the first event there is"),
            may("run", Hex(8), "`run` of the last answer, with `since`"),
            may("timeout_ms", Num, "how long to wait for the first event, at most 60000; at once if left out"),
            may("limit", Num, "how many at most; 500 if left out, never more than 1000"),
            may("last", Num, "instead of all others: the last so many, at once; 0: only where the log ends"),
        ])
        .gives(Obj(&[
            must("run", Or(&Hex(8)), "which log it is: keep it with `next`"),
            must("reset", Bool, "true: your place was in another log; this answer begins with the first event of this one. Read the lists again"),
            must("gap", Bool, "true: events after your place are gone, they are kept for 30 days. Read the lists again"),
            must("events", List(&Open(&[must("id", Num, ""), must("at", Num, ""), must("type", Str, "")])), "each as `x-events` says"),
            must("next", Num, "your new place: keep it once you are done with these events"),
        ])),
    // ---- groups ----
    MethodSpec::new("offers.policy", "read or set what becomes of members of a group who offer to write directly")
        .changes()
        .takes(&[may("policy", OFFER_POLICY, "left out: only read the setting")])
        .gives(Obj(&[must("policy", OFFER_POLICY, "")])),
    MethodSpec::new("offers.list", "members of groups who offer to write directly, and wait")
        .takes(PAGE)
        .gives(Obj(&[must("offers", List(&OFFER), ""), NEXT])),
    MethodSpec::new("offers.accept", "take such an offer")
        .changes()
        .takes(NPUB)
        .gives(Obj(&[must("npub", Npub, ""), must("state", Word(&["accepted"]), "")])),
    MethodSpec::new("offers.refuse", "refuse such an offer")
        .changes()
        .takes(NPUB)
        .gives(Obj(&[must("npub", Npub, ""), must("state", Word(&["refused"]), "")])),
    // ---- the router ----
    MethodSpec::new("transit.get", "whether the router relays other people's traffic: what was set, and what the router has; an agent is told only what was set and whether the router has it so")
        .gives(Any(&[Obj(&TRANSIT), Obj(&TRANSIT_SAID)])),
    MethodSpec::new("transit.set", "set that: it is kept, and the running router is told. One of the three has to be given; what is left out stays as it is. Of an agent's calls only the owner decides, and without a question it changes something four times a day at most")
        .changes()
        .takes(&[
            may("enabled", Bool, "a router that relays nothing can be told from others: its public record says so"),
            may("share_percent", Num, "0 … 100"),
            may("max_tunnels", Num, "2 … 100000"),
        ])
        .gives(Any(&[Obj(&TRANSIT_SET), Obj(&TRANSIT_SET_SAID)])),
    // ---- agents ----
    MethodSpec::new("agents.create", "a token for a program, with its rights; it is shown once")
        .changes()
        .takes(&[
            must("name", Str, ""),
            may("capabilities", List(&GIVE), "its rights; none if left out"),
            may("ttl_s", Num, "seconds the token lasts; 90 days if left out, at most 366"),
            may("sends_per_min", Num, "texts it may send a minute; 20 if left out, at most 600"),
        ])
        .gives(Obj(&[
            must("id", Hex(8), ""),
            must("name", Str, ""),
            must("created_at", Num, ""),
            must("expires_at", Num, ""),
            must("sends_per_min", Num, ""),
            must("rights", List(&RIGHT), ""),
            must("token", Str, "shown now and never again"),
        ]))
        .errors(&["no_conversation", "ambiguous_conversation"]),
    MethodSpec::new("agents.list", "the agents there are and were, never a token")
        .takes(PAGE)
        .gives(Obj(&[must("agents", List(&AGENT), ""), NEXT])),
    MethodSpec::new("agents.grant", "give an agent one more right")
        .changes()
        .takes(&[
            must("id", Hex(8), "the agent"),
            must("capability", Str, "as in `agents.create`"),
            may("conv", Str, "as in `agents.create`"),
            may("ask", Bool, ASK),
            may("ttl_s", Num, "seconds it lasts; as long as the token if left out"),
        ])
        .gives(RIGHT)
        .errors(&["no_conversation", "ambiguous_conversation"]),
    MethodSpec::new("agents.revoke", "take one right from an agent, or its token: then its connections end")
        .changes()
        .takes(&[
            must("id", Hex(8), "the agent"),
            may("right", Num, "the number of the right; the whole token if left out"),
        ])
        .gives(Obj(&[
            must("id", Hex(8), ""),
            must("right", Or(&Num), ""),
            must("state", Word(&["revoked"]), ""),
            must("connections_closed", Num, ""),
        ])),
    MethodSpec::new("agents.renew", "set a new end for an agent's token")
        .changes()
        .takes(&[
            must("id", Hex(8), "the agent"),
            may("ttl_s", Num, "seconds from now; 90 days if left out, at most 366"),
        ])
        .gives(Obj(&[must("id", Hex(8), ""), must("expires_at", Num, "")])),
    MethodSpec::new("agents.policy", "read or set what agents of this profile may do at all")
        .changes()
        .takes(&[may("auto_accept", Bool, "whether an agent may make invitations that let in whoever uses them; left out: only read")])
        .gives(Obj(&[must("auto_accept", Bool, "")])),
    // ---- approvals ----
    MethodSpec::new("approvals.list", "what waits for a yes or no; an agent that does not decide sees its own calls, and none sees another's `export_identity` or `transit.set`")
        .takes(&[
            may("settled", Bool, "with those that are decided or over"),
            AFTER,
            LIMIT,
        ])
        .gives(Obj(&[must("approvals", List(&APPROVAL), ""), NEXT])),
    MethodSpec::new("approvals.state", "what became of one of them, whole")
        .takes(&[must("id", Str, "as `approvals.list`, an event or an answer has it")])
        .gives(APPROVAL),
    MethodSpec::new("approvals.resolve", "yes or no")
        .changes()
        .takes(&[must("id", Str, "as in `approvals.list`"), must("approve", Bool, "")])
        .gives(DECIDED),
    MethodSpec::new("approvals.withdraw", "take back a call of one's own that still waits")
        .changes()
        .takes(&[must("id", Str, "")])
        .gives(DECIDED),
];

// ---- events --------------------------------------------------------------------------

const GROUP: Field = must("group", Hex(0), "the conversation");
const APP_ID: Field = must("app_event_id", Hex(32), "the message");
const WHO: Field = must("npub", Npub, "");
const MESSAGE_ID: Field = must("message_id", Hex(0), "what the engine calls it");
const INVITATION_ID: Field = must(
    "invitation_id",
    Hex(16),
    "the invitation, link or search it came by",
);

const fn ev(name: &'static str, summary: &'static str, fields: &'static [Field]) -> EventSpec {
    EventSpec {
        name,
        summary,
        fields,
    }
}

pub const EVENTS: &[EventSpec] = &[
    ev(
        "message",
        "A message came. `messages.get` has it.",
        &[
            GROUP,
            must("author", Npub, ""),
            APP_ID,
            must("kind", Num, "9: a text"),
        ],
    ),
    ev(
        "message.queued",
        "A text of this profile is there and waits to be sent. An agent is told of those that it did not write itself.",
        &[GROUP, APP_ID],
    ),
    ev(
        "message.withdrawn",
        "A text of this profile was taken back, whoever wrote it.",
        &[
            GROUP,
            APP_ID,
            must("gone", Bool, "nobody has it, and nobody will"),
        ],
    ),
    ev(
        "message.delivery",
        "A message of mine got further at one recipient.",
        &[
            GROUP,
            APP_ID,
            WHO,
            must("state", DELIVERY_STATES, "as in `Delivery`"),
            must("reason", Or(&NOT_DELIVERED), "with `failed`: why"),
        ],
    ),
    ev(
        "message.not_delivered",
        "A message of mine reached nobody, and there is nobody left to send it to.",
        &[GROUP, APP_ID, MESSAGE_ID, must("reason", NOT_DELIVERED, "")],
    ),
    ev(
        "message.invalidated",
        "A message does not count: it was written on a branch of the group that lost. One of mine is sent again by itself where that can be done.",
        &[GROUP, APP_ID, MESSAGE_ID],
    ),
    ev(
        "message.restored",
        "A message that did not count does again.",
        &[GROUP, APP_ID, MESSAGE_ID],
    ),
    ev(
        "enrollment.request",
        "Somebody who used an invitation of mine waits for a yes.",
        &[
            INVITATION_ID,
            WHO,
            must("approval", Str, "its id in `approvals.list`"),
        ],
    ),
    ev(
        "enrollment.established",
        "Somebody is a contact now: one can write.",
        &[
            INVITATION_ID,
            WHO,
            may(
                "own",
                Bool,
                "for an agent: whether the conversation is its own",
            ),
        ],
    ),
    ev(
        "enrollment.failed",
        "Somebody has not become a contact.",
        &[
            INVITATION_ID,
            WHO,
            must(
                "reason",
                Word(&[
                    "consumed",
                    "expired",
                    "timeout",
                    "rejected",
                    "response_undelivered",
                    "closed",
                ]),
                "",
            ),
        ],
    ),
    ev(
        "enrollment.met",
        "Whom the agent had asked for is a contact now, but by another way: the conversation is the owner's, and this asking is over.",
        &[must("agent", Hex(8), "who had asked"), INVITATION_ID, WHO],
    ),
    ev(
        "contact.protocol",
        "A contact speaks another version than this one, or no more.",
        &[
            WHO,
            must("mismatch", Or(&PROTOCOL), "null: we understand each other"),
        ],
    ),
    ev(
        "contact.added",
        "A contact has got an address of mine.",
        &[WHO, must("local", Num, "")],
    ),
    ev(
        "invitation.expired",
        "An invitation of mine has ended unused.",
        &[must("invitation_id", Hex(16), "")],
    ),
    ev(
        "link.requests",
        "The number of requests that wait at a public link has changed.",
        &[must("link_id", Hex(16), ""), must("waiting", Num, "")],
    ),
    ev(
        "link.expired",
        "A public link of mine has ended.",
        &[must("link_id", Hex(16), "")],
    ),
    ev(
        "box.requests",
        "The number of requests that wait in my box has changed.",
        &[must("waiting", Num, "")],
    ),
    ev(
        "search.changed",
        "A search stands elsewhere.",
        &[
            must("search_id", Hex(16), ""),
            WHO,
            must("state", SEARCH_STATES, ""),
        ],
    ),
    ev(
        "approval.required",
        "A call of an agent waits for a yes.",
        &[
            must("approval", Str, "its id in `approvals.list`"),
            must("agent", Hex(8), "who made it"),
            must("method", Str, ""),
            may("group", Hex(0), "the conversation it is about"),
        ],
    ),
    ev(
        "approval.resolved",
        "A call that waited is decided or over.",
        &[
            must("approval", Str, ""),
            must("agent", Hex(8), "who had made it"),
            must("method", Str, ""),
            may("group", Hex(0), "the conversation it is about"),
            must(
                "state",
                APPROVAL_STATES,
                "`done`: it was made; `allowed`: make it again now",
            ),
            may(
                "app_event_id",
                Hex(32),
                "what came of it: the text that was sent",
            ),
            may("invitation_id", Or(&Hex(16)), "what came of it"),
            may("npub", Npub, "what came of it"),
            may("search_id", Or(&Hex(16)), "what came of it"),
            may("link_id", Hex(16), "what came of it"),
            may(
                "error",
                Or(&Str),
                "why it failed: a code as in `error.data.code`",
            ),
            may("reason", Or(&Str), "why it failed or ended"),
        ],
    ),
    ev(
        "revocation.changed",
        "The end of a contact's access got further.",
        &[WHO, must("status", REVOCATION, "")],
    ),
    ev(
        "profile.updated",
        "A contact calls itself something else.",
        &[WHO],
    ),
    ev("node.started", "Messages go and come.", &[WHO]),
    ev(
        "node.stopped",
        "They do not any more: the profile was locked, or inimd ends.",
        &[must(
            "reason",
            Word(&["lock", "idle_lock", "shutdown", "failed", "restart"]),
            "",
        )],
    ),
    ev(
        "node.failed",
        "The node cannot run.",
        &[may("detail", Str, "for the owner: what is the matter")],
    ),
    ev(
        "resync",
        "Something may have changed that no event tells of: read the lists again.",
        &[must("reason", Str, "")],
    ),
    ev(
        "group.created",
        "I founded a group.",
        &[must("op", Num, ""), GROUP],
    ),
    ev(
        "group.invited",
        "I invited somebody to a group.",
        &[must("op", Num, ""), GROUP],
    ),
    ev(
        "group.joined",
        "I am in a group now.",
        &[GROUP, must("welcomer", Or(&Npub), "who brought me in")],
    ),
    ev(
        "group.change",
        "A change I made to a group got further.",
        &[
            must("change", Num, ""),
            must("group", Or(&Hex(0)), "null while it is being founded"),
            must("kind", CHANGE_KINDS, ""),
            must("state", CHANGE_STATES, ""),
            must("reason", Or(&Str), "with `failed`: why"),
        ],
    ),
    ev(
        "group.ended",
        "I am not in the group any more. What was said stays.",
        &[GROUP],
    ),
    ev(
        "group.damaged",
        "The engine cannot use what it has of the group: nothing can be sent there until it is given a new copy.",
        &[
            GROUP,
            must(
                "reason",
                Word(&[
                    "state",
                    "state_missing",
                    "members",
                    "record",
                    "pending_change",
                    "rewind",
                    "ciphersuite",
                ]),
                "what of it",
            ),
        ],
    ),
    ev("group.returned", "I am in the group after all.", &[GROUP]),
    ev(
        "group.rift",
        "My copy of the group and that of a member do not come together by themselves.",
        &[
            GROUP,
            WHO,
            must("kind", Word(&["split", "behind", "removed"]), ""),
            must("leads", Bool, "the others should come to my branch"),
        ],
    ),
    ev(
        "group.mended",
        "They have.",
        &[GROUP, must("npub", Or(&Npub), "null: with everybody")],
    ),
    ev(
        "group.forked",
        "My copy of the group cannot be used: nothing can be sent there until it is replaced.",
        &[GROUP],
    ),
    ev(
        "group.recovered",
        "It has been replaced.",
        &[GROUP, must("coordinator", Or(&Npub), "who did it")],
    ),
    ev(
        "group.recovery_parked",
        "Nobody has replaced it, and nothing more is tried by itself.",
        &[GROUP],
    ),
    ev(
        "group.member_recovered",
        "I replaced the copy of a member.",
        &[GROUP, must("member", Npub, "")],
    ),
    ev(
        "welcome.delivered",
        "Somebody I invited has joined.",
        &[GROUP, must("to", Npub, "")],
    ),
    ev(
        "welcome.failed",
        "Somebody I invited could not join; they are invited anew, once.",
        &[GROUP, must("to", Npub, "")],
    ),
    ev(
        "welcome.unusable",
        "Somebody invited me, and I cannot join from it.",
        &[must("from", Npub, ""), must("reason", Str, "")],
    ),
    ev(
        "rejoin.offered",
        "Somebody offers to replace my copy of a group.",
        &[
            GROUP,
            must("welcome_id", Hex(0), ""),
            must("welcomer", Or(&Npub), ""),
            must("epoch", Num, ""),
        ],
    ),
    ev(
        "rejoin.offer_changed",
        "Such an offer was taken back, or holds again.",
        &[
            GROUP,
            must("welcome_id", Hex(0), ""),
            must("current", Bool, ""),
        ],
    ),
    ev(
        "rejoin.offer_checked",
        "What the author of such an offer says of it.",
        &[
            GROUP,
            must("welcome_id", Hex(0), ""),
            must("state", Word(&["current", "withdrawn", "unconfirmed"]), ""),
            must("copy_ahead", Bool, ""),
        ],
    ),
    ev(
        "change.superseded",
        "A change I made to a group lost to another one.",
        &[GROUP, must("kind", Str, ""), must("outcome", Str, "")],
    ),
    ev(
        "key_package",
        "What is needed to invite somebody has come.",
        &[
            must("op", Num, ""),
            must("peer", Npub, ""),
            must("bytes", Num, ""),
        ],
    ),
    ev(
        "op.failed",
        "Something I began has come to nothing.",
        &[must("op", Num, ""), must("reason", Str, "")],
    ),
    ev(
        "engine.trouble",
        "The engine fails at the same thing again and again.",
        &[GROUP, must("what", Str, ""), must("reason", Str, "")],
    ),
    ev(
        "offer.request",
        "A member of a group offers to write directly.",
        &[
            GROUP,
            WHO,
            must("approval", Str, "its id in `approvals.list`"),
        ],
    ),
    ev(
        "offer.completed",
        "A member of a group writes directly now.",
        &[WHO, must("local", Num, "")],
    ),
    ev(
        "offer.expired",
        "An offer of mine to a member of a group got no answer.",
        &[WHO],
    ),
    ev("card.updated", "A contact has a new address.", &[WHO]),
    ev(
        "credential.rotated",
        "A contact and I use keys of our own now, not that of the invitation.",
        &[WHO],
    ),
    ev(
        "bootstrap.expired",
        "A contact did not do so in time: it cannot reach me until it does.",
        &[WHO],
    ),
    ev(
        "rotation.overdue",
        "I did not do so in time with a contact, and go on trying.",
        &[WHO],
    ),
    ev(
        "lane.migrated",
        "An address of mine was changed for a new one.",
        &[
            must("lane", Num, ""),
            must("old", Num, ""),
            must("new", Num, ""),
        ],
    ),
    ev(
        "peer.key_mismatch",
        "At an address of a contact there is somebody else: nothing was sent.",
        &[must("local", Num, ""), must("remote", Hex(0), "")],
    ),
];

// ---- errors ---------------------------------------------------------------------------

const fn err(code: &'static str, says: &'static str, then: &'static str) -> ErrorSpec {
    ErrorSpec { code, says, then }
}

const MISTAKE: &str = "Mend the call; the same one fails again.";
const OWNER: &str = "The owner has to see to it.";

/// Every stable error code this version can answer with, in this order.
pub const ERRORS: &[ErrorSpec] = &[
    err("parse_error", "the line is not JSON", MISTAKE),
    err(
        "invalid_request",
        "the line is JSON and not a call",
        MISTAKE,
    ),
    err("method_not_found", "there is no such method", MISTAKE),
    err(
        "invalid_params",
        "a parameter is missing, unknown or wrong",
        MISTAKE,
    ),
    err(
        "internal",
        "something in inimd went wrong; what became of the call is not known",
        "Ask how things stand before you call again; a text goes again with its key.",
    ),
    err(
        "unauthorized",
        "no valid token; the connection ends",
        "Stop: the token has ended, was revoked, or never was one.",
    ),
    err(
        "locked",
        "the profile is locked",
        "Wait `retry_after_s` and call again. An agent cannot unlock it.",
    ),
    err("not_initialized", "there is no profile yet", OWNER),
    err("already_initialized", "there is a profile already", MISTAKE),
    err("bad_secret", "the wrong passphrase, key or nsec", MISTAKE),
    err(
        "rate_limited",
        "too much at once",
        "Wait `retry_after_s` and call again.",
    ),
    err(
        "wrong_unlock_method",
        "this profile is unlocked in another way",
        MISTAKE,
    ),
    err("keyfile_insecure", "others can read the key file", OWNER),
    err(
        "identity_exists",
        "this profile is somebody already",
        MISTAKE,
    ),
    err("no_identity", "this profile is nobody yet", OWNER),
    err(
        "confirmation_required",
        "say `confirm: true` if you mean it",
        MISTAKE,
    ),
    err(
        "profile_header_invalid",
        "the profile cannot be read",
        OWNER,
    ),
    err(
        "schema_too_new",
        "a newer inimd has written this profile",
        OWNER,
    ),
    err("storage_integrity", "the database is damaged", OWNER),
    err(
        "sqlcipher_unavailable",
        "this inimd was built without encryption for its database",
        OWNER,
    ),
    err(
        "unsupported",
        "this inimd or this machine cannot do that",
        MISTAKE,
    ),
    err(
        "storage",
        "the database did not take it; what became of the call is not known",
        "Ask how things stand before you call again; a text goes again with its key.",
    ),
    err("io", "a file could not be read or written", OWNER),
    err(
        "no_router",
        "inimd runs without a router: no messages go or come",
        OWNER,
    ),
    err(
        "refused",
        "it cannot be done as things are; `reason` says why",
        "Go by `reason`.",
    ),
    err(
        "not_found",
        "there is no such thing, or it is not yours",
        MISTAKE,
    ),
    err(
        "no_conversation",
        "there is no conversation with this npub: not a contact, or not yet",
        "Wait for `enrollment.established`.",
    ),
    err(
        "ambiguous_conversation",
        "there are several with this npub",
        "Give a group id.",
    ),
    err(
        "node_failed",
        "the node has failed; what became of the call is not known",
        "Wait for `node.started`, then ask how things stand; a text goes again with its key.",
    ),
    err(
        "access_revoked",
        "that contact's access was ended",
        "Nothing goes there, until that person is a contact again.",
    ),
    err(
        "engine",
        "the engine for groups did not do it; what became of the call is not known",
        "Ask how things stand before you call again; a text goes again with its key.",
    ),
    err(
        "permission_denied",
        "this token may not do that; `needs` says what it lacks",
        "Do without it, or ask the owner for the right.",
    ),
    err(
        "idempotency_conflict",
        "this key was used for another text or another conversation",
        "Take a new key for a new text.",
    ),
    err(
        "approval_required",
        "it waits for a yes; `approval` is its id",
        "Wait for `approval.resolved`, then make the same call again.",
    ),
    err(
        "unavailable",
        "inimd does not answer. Only from `inim agent`: `reason` is `not_sent`, or `connection_lost` when the call had been sent",
        "Wait `retry_after_s` and call again; after `connection_lost` it may have been made, so a text goes again with its key.",
    ),
];

/// What may go wrong with any call.
pub const COMMON_ERRORS: &[&str] = &[
    "parse_error",
    "invalid_request",
    "method_not_found",
    "invalid_params",
    "internal",
    "unauthorized",
    "permission_denied",
    "rate_limited",
    "locked",
    "not_initialized",
    "no_identity",
    "no_router",
    "node_failed",
    "refused",
    "not_found",
    "storage",
    "engine",
    "io",
    "unavailable",
];

/// Why something is refused.
pub const REASONS: &[(&str, &str)] = &[
    // texts
    (
        "conversation_closed",
        "the contact was added again: this is the conversation from before, and it is only read",
    ),
    (
        "group_forked",
        "this copy of the group cannot be used until it is replaced: wait for `group.recovered`",
    ),
    (
        "group_damaged",
        "what this device has of the group is damaged: wait until it is given a new copy",
    ),
    ("not_a_member", "not in that group any more"),
    (
        "text_too_long",
        "a text, name or note is longer than it may be",
    ),
    ("frame_too_large", "a text is longer than 256 KiB"),
    ("no_such_message", "there is no such message there"),
    (
        "already_sent",
        "it has left, and taking it back would harm the group",
    ),
    (
        "nothing_failed",
        "the text did not fail at anybody: there is nothing to send again",
    ),
    (
        "message_withdrawn",
        "it was taken back: it goes to nobody any more",
    ),
    // people
    ("own_npub", "that is this profile itself"),
    ("already_contact", "that person is a contact already"),
    ("blocked", "that person is blocked"),
    ("not_a_contact", "that person is no contact"),
    ("npub_invalid", "that is no npub of anybody"),
    ("lanes_full", "there is no room for another contact"),
    // invitations, links, requests
    (
        "invitation_invalid",
        "that is no invitation, or a damaged one",
    ),
    ("invitation_expired", "that invitation has ended"),
    ("invitation_consumed", "somebody has used that invitation"),
    (
        "invitation_used",
        "this profile has used that invitation, and it came to nothing: ask for a new one",
    ),
    ("own_invitation", "that is an invitation of this profile"),
    ("invitation_lifetime", "`ttl_s` is out of bounds"),
    (
        "invitations_full",
        "too many invitations are open: revoke one or wait",
    ),
    ("unknown_invitation", "there is no such invitation"),
    (
        "not_outstanding",
        "that invitation can be used no more anyway",
    ),
    (
        "enrollment_pending",
        "a request to that person is under way already",
    ),
    (
        "enrollment_destination",
        "this profile has no address for new contacts at the moment",
    ),
    ("no_pending_request", "that request waits no more"),
    ("no_link", "there is no such link"),
    ("link_ended", "that link has ended"),
    ("link_lifetime", "`ttl_s` is out of bounds"),
    ("links_full", "too many public links: revoke one"),
    // searches
    (
        "search_open",
        "somebody else here looks for that person already",
    ),
    ("searches_full", "too many searches are open: withdraw one"),
    ("search_lifetime", "`ttl_s` is out of bounds"),
    ("no_open_search", "that search has ended"),
    // offers in groups
    ("no_such_offer", "that offer waits no more"),
    ("offer_withdrawn", "that offer was taken back"),
    // agents
    ("agents_full", "too many agents: revoke one"),
    ("agent_name_taken", "another agent has that name"),
    ("agent_rights_full", "that agent has too many rights"),
    ("agent_revoked", "that agent's token was revoked"),
    ("no_such_agent", "there is no such agent"),
    ("no_such_right", "that agent has no such right"),
    (
        "transit_has_to_ask",
        "`transit.configure` without a question, together with a right that shows what others write, be it only a name (`read`, `contacts.manage`, `invite.accept`, `approvals.resolve`): one of them could have transit switched and see by that which router is this one's",
    ),
    // approvals
    (
        "approvals_full",
        "too much waits for a yes already: wait, or take something back",
    ),
    ("not_waiting", "it is decided or over"),
    ("own_request", "nobody decides about their own call"),
    // the router
    (
        "router_hidden",
        "a hidden router relays nothing (`--router-hidden`)",
    ),
    // inside
    ("node_crashed", "the node has just failed"),
    (
        "profile_in_use",
        "another program has the databases of this profile open",
    ),
];

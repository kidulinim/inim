# ADR-015: Agent API — who an agent is, what it may do, approvals, MCP

**Status: accepted** (Phase 6 author, 2026-12-24; first and second expert,
2026-12-25, with corrections that are worked in): the access model (§1 … §8),
implemented by patch P6.1, and the event rows of §10. §9 and §11 … §13 say
where the later patches go.

- **Spec:** v0.12 §3, §9.1, §9.3, §10.2 … §10.5, §11, §14.2, §14.3, §15.1,
  §15.3.
- **Builds on:** [p2-core-skeleton](../plans/p2-core-skeleton.md) §6 (owner,
  socket, token), [p4-node-host](../plans/p4-node-host.md) (the methods and
  events of the node), [ADR-005](ADR-005-card-invitation-enrollment.md),
  [ADR-007](ADR-007-storage-provider.md),
  [ADR-024](ADR-024-discovery-by-npub.md).
- **Patches and criteria:** [p6-plan.md](../plans/p6-plan.md),
  [p6-test-matrix.md](../plans/p6-test-matrix.md).

## Question

`inimd` knows one client, the owner: whoever reads `<profile>/ipc.token` may
do everything, up to exporting the `nsec`. The specification wants programs
and AI agents to run the messenger unattended, with rights of their own,
approvals, an audit and MCP. Who is an agent, what do its rights protect
against, and what do they not?

*Capability*: one of the names of spec §10.3 (`read`, `send`, …). *Right*: a
capability given to one agent, for a conversation or for all, until a time.

## Facts

Measured or read on 2026-12-24, INIM at `a624338`; 10 … 12 on 2026-12-25.

1. **The owner token is a file of the owner's user** (0600, new at every
   start). Every program of that user can read it. An agent's own shell
   sandbox does not change that: the Bash sandbox of Claude Code "isn't a
   security boundary" by its documentation, file tools, hooks and MCP servers
   run outside it, and for limits on the program itself it names a container
   or a virtual machine
   ([sandboxing](https://code.claude.com/docs/en/sandboxing),
   [environments](https://code.claude.com/docs/en/sandbox-environments)).
2. **`SO_PEERCRED` shows the uid the peer has on the host** (Linux 6.18;
   user namespace mapped or not, pid namespace). A rootless container whose
   root is the owner's user passes `inimd`'s test, a container with a uid of
   its own does not: the uid does not tell an agent from the owner.
3. **Linux honours the mode of a socket file:** 0600 keeps other users out,
   0660 lets the group in. A socket *file* mounted into a container is dead
   after `inimd` restarts (`ECONNREFUSED`, the file is made anew); a mounted
   *directory* goes on working.
4. **After a contact was removed and added again there are two 1:1
   conversations** with that npub. `send_message` and `messages.list` by npub
   then answer `ambiguous_conversation`, at both ends, for the owner too. The
   former conversation still carries texts both ways if both devices kept it.
   `group_before` (migration `0010`) tells the two apart.
5. **A refusal tells something.** `messages.list` of a stranger answers
   `no_conversation`, `search.start` for a contact `already_contact`, for a
   blocked npub `blocked`.
6. **Two equal texts within one second become one message:** the second
   `send_message` returns the first one's id, the contact has one. The id is
   the hash of time, author, kind, tags and text. With a random tag in the
   event both arrive; the same event handed over five times is still one
   message at both ends.
7. **An event can be lost.** The node stores a received message, then puts
   its event into memory; `inimd` killed in between has the message after its
   restart and never reports it.
8. **MCP 2026-07-28** has no `initialize`, no sessions and no requests from
   the server; every request carries its version
   ([versioning](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning)).
   New error codes are to lie outside −32768 … −32000; −32020 … −32099 belong
   to MCP alone and −32002 must not be sent
   ([error codes](https://modelcontextprotocol.io/specification/2026-07-28/basic#error-codes)).
   INIM's `locked` is −32002, `access_revoked` −32020 (MCP: `HeaderMismatch`),
   `engine` −32021 (`MissingRequiredClientCapability`).
9. **`rmcp` 3.17.0** (Apache-2.0, Rust 1.88;
   [tag](https://github.com/modelcontextprotocol/rust-sdk/tree/rmcp-v3.17.0),
   commit `e447c074`) with only `server` and `transport-io` adds 26 packages
   to `Cargo.lock` and changes none; no HTTP, TLS or socket crate is among
   them. A trial server builds on Rust 1.90, answers `server/discover` and
   calls without `initialize`, and serves clients that still send
   `initialize` with no extra code. An error number of ours goes out
   unchanged if it is handed to `rmcp` as an error.
10. **A directory is as safe as what lies above it.** With the directory
    itself right (own, 0750) but its parent writable for a group, a user of
    that group renamed it, put one of his own in its place and got the `hello`
    of an agent, token and all (found by the first expert).
11. **`/proc` shows a process to every program of its user**, unless that
    program has a process space of its own: with the profile directory hidden
    from it, one read the owner token through `/proc/<pid>/root` and opened
    `/proc/<pid>/mem` (found by the first expert). With the process's
    "dumpable" flag off neither works, nor `environ` and `maps`; the token
    file is still seen through any other process of the owner.
12. **Events lost the id of what they are about.** The log wrote the number of
    the event over the field `id`, so nobody learnt which invitation or search
    was meant (read: `node_host.rs`, since Phase 4 patch 5b).

## Decision

### 1. Who is an agent

**An agent is a program with a token of its own.** A script, a bot, the MCP
server of an AI model: `inimd` does not ask which. Whoever holds the owner
token is the owner. An agent never gets the owner token, whatever the mode,
and INIM's own programs for agents (`inim agent`, `inim-mcp`) refuse it.

What the rights are for:

| | Threat | Rights help |
|---|---|---|
| T1 | a program that errs: the wrong conversation, a loop that sends | yes |
| T2 | a model that follows an instruction in a stranger's text, with INIM's tools only | yes: it can do what its token allows and nothing else |
| T3 | the same model with a shell or file tools as the owner's user | **no**: it reads `ipc.token`, runs `inim`, or reads the key file. It needs one of the ways B … E below |
| T4 | malicious software of the owner's user, or root | no; out of scope (§14.3) |

**Two modes** (spec §10.3). *Owner mode*: the agent has a profile of its own,
with its own npub, under its own user; nothing of a person is within its
reach. Whoever sets it up makes the profile and the token once; from then on
it runs alone. It uses a token all the same, because its texts come from
strangers.
*Delegate mode*: the agent works on a person's profile with a few rights.

### 2. How an agent connects

| Way | T1, T2 | T3 | For |
|---|---|---|---|
| **A** the owner's user, `<profile>/inimd.sock`, agent token | yes | no | scripts; programs without shell and file tools |
| **B** the owner's user, but the *whole* agent program in a sandbox that does not show it the profile directory **and has a process space of its own with its own `/proc`** (fact 11); agent socket | yes | as good as the sandbox | desktop agents |
| **C** another user of the machine; agent socket with a group | yes | yes | services |
| **D** a container that sees the directory of the agent socket and nothing else of INIM | yes | as good as the container | agents with a shell |
| **E** owner mode under a user of its own | yes | there is nothing of a person's to take | bots with a name of their own |

The guide (P6.4) says this in the same words and recommends C, D or E for
every agent with a shell.

**The agent socket** is new: `inimd --agent-socket PATH`, off by default.

- It takes agent tokens only. The owner token is refused there, also the
  right one: a copy of it is worth nothing in a container.
- The peer's uid is not checked (fact 2); the log names it at level `debug`.
  (Above that level nothing is logged of a connection there: whoever may
  connect could fill the disk with it. Refused tokens are in the audit log.)
  Who may connect is decided by the file system: the socket is 0600; with the
  option `--agent-socket-group GROUP` it belongs to that group and is 0660.
- Its directory is what one shares or mounts (fact 3). The path is absolute,
  without links; the directory exists, belongs to the daemon's user, and
  nobody else writes to it. **Everything above it, up to the root, belongs to
  that user or to root, and nobody else writes there either** (fact 10), but
  for a directory with the sticky bit, as `/tmp` is. It neither lies in the
  profile directory nor holds it: whoever is shown the one would be shown the
  other. Otherwise `inimd` does not start and makes nothing: whoever has a
  hand in the path could put a socket of his own in its place and collect
  tokens.
- Something else at the path is never deleted: only a socket that nobody
  answers on is replaced.

The owner's socket stays as it is: same uid only, closed without a byte
otherwise. It takes agent tokens as well (way A).

**`inimd` closes its memory**: before it reads anything secret it turns its
"dumpable" flag off (`prctl`). No other program of its user reads its memory
or its files through `/proc/<its pid>` any more, and a crash leaves no keys on
the disk. That is one way less, not a wall: way B needs what its row says.

No TCP, also not on loopback, and no abstract socket: neither has a file mode.

### 3. Tokens

`inim-agent-v1.<id>.<secret>`: 8 and 32 random bytes in hex. The prefix lets
secret scanners find it.

- The database holds the id, the name, SHA-256 over a domain string, the id
  and the secret, the times and the limit; not the secret. 256 random bits
  need no slow hash. The comparison takes constant time.
- The token is shown once, when it is made; `inim agents create` with
  `--token-file FILE` writes it to a new file (0600) instead, which it makes
  first: no token without a place.
- Every token ends: after 90 days by default, 366 at most; the owner renews
  it with `agents.renew`. At most 64 tokens live at a time.
- A wrong, unknown, ended or revoked token gets the same answer
  (`unauthorized`), and the connection is closed.
- Only the owner makes, changes and revokes tokens and rights. No capability
  includes that, `admin` neither.

### 4. Capabilities and rights

A new token may do nothing. Each right has its own number and its own end and
is revoked by itself. No capability includes another.

| Capability | For | Methods | Events |
|---|---|---|---|
| (none) | — | `hello`, `describe`, `info` (short), `wait_events` (filtered) | `node.started`, `node.stopped`, `node.failed` (no detail) |
| `read` | a conversation or all, those to come as well | `messages.list`; `contacts.list` cut to it | `message`, `message.invalidated`, `message.restored`, `group.*` |
| `send` | a conversation or all, those to come as well | `send_message` | `message.delivery`, `message.not_delivered` |
| `contacts.manage` | — | `contacts.*`, `blocklist.*`, `enrollment.sas`; `invite.list`, `search.list` in full | `contact.added`, `enrollment.established`, `enrollment.failed`, `revocation.changed`, `search.changed`, `profile.updated`, `welcome.failed`, `welcome.unusable` |
| `invite.create` | — | `invite.create`, and `invite.list`, `invite.state`, `invite.revoke` for its own | `invitation.expired`, `enrollment.*` for its own |
| `invite.accept` | — | `invite.preview`, `invite.accept`, `enrollment.state` for its own | `enrollment.*` for its own |
| `search` (new, ADR-024) | — | `search.start`, and `search.list`, `search.now`, `search.withdraw` for its own | `search.changed` for its own |
| `approvals.resolve` | — | `requests.*`, `offers.list`, `offers.accept`, `offers.refuse` | `enrollment.request`, `link.requests`, `box.requests`, `offer.*` |
| `admin` | — | `lock`, `link.*`, `box.reading`, `offers.policy`, `list_audit_log` | `link.expired`, `lane.migrated`, `peer.key_mismatch`, `credential.rotated`, `bootstrap.expired`, `rotation.overdue`, `card.updated`, `op.failed` |
| owner only | — | `initialize`, `unlock`, `generate_identity`, `import_identity`, `export_identity`, `get_own_profile`, `shutdown`, `agents.*`, `box.screen`, `box.npub_copied` | everything else |
| not yet | — | `group.manage` (Phase 8), `transit.configure` (no method yet), `identity.export` (P6.3, §9): refused when a token is made | — |

- **A right names a conversation, not a person.** Given an npub, the owner's
  command takes the contact's present 1:1 conversation; the npub is kept for
  display. A contact that was removed and added again is a new acquaintance,
  perhaps somebody who stole its `nsec` (ADR-005, patch D10, note 5): a new
  conversation, so no right passes over, and the owner decides anew.
- **What an npub names**, for a right, for an agent and for the owner: of the
  groups of just the two, those that are not from before the contact was last
  added (`group_before`). None, also in the moment between the yes and the new
  conversation: `no_conversation`. One: that one. More, when a larger group
  has come down to the two: `ambiguous_conversation`, and no right is given;
  each has its group id. (Rule of the second expert; once the node keeps for
  each contact which conversation is its present one, it answers instead.)
- **`read` opens the whole conversation**, also what was written before the
  right was given.
- **`send` into a 1:1 conversation needs it to be the contact's present one.**
  The former one would still reach that person (fact 4). `read` stays: what
  was given to read was read.
- **`approvals.resolve` is for a supervisor.** It reads the names and notes of
  strangers and lets them in. An agent that talks with people should not have
  it, or a note that asks for it opens the door.
- `message.invalidated` and `message.restored` do not say yet which
  conversation they belong to; until the second expert adds it, only an agent
  that may read all sees them. `group.change` names no group while one is
  being founded: then it is the owner's alone.
- **What INIM's nodes write each other** (kind 30078: profiles, new addresses,
  keys, the empty message in place of a withdrawn one) no agent gets, neither
  as an event nor in `messages.list`. There is nothing in it to read, and
  number and time would tell about the profile. The owner may leave it out too
  (`service: false`).
- **Its own** invitations, requests and searches are those this token made;
  `inimd` writes down who made which. Without `contacts.manage` an agent learns
  nothing of the others: a list of invitations is a list of acquaintances. Nor
  does it take one over: where the node would answer with another's request on
  the same invitation, or end another's search for the same person, the agent
  is refused (`enrollment_pending`, `search_open`). A public link can be asked
  again when a request to it has ended; the request is then whose it was last.
- **`auto_accept` in `invite.create` is refused to an agent** until the owner
  allows it for the profile (P6.3; spec §10.5).
- **`invite.accept` and `search` show the profile's npub and address to a
  person the agent picks**, for instance the writer of a text that asks for
  it; and their refusals show whether *one* npub is a contact or blocked
  (fact 5). Whoever gives them gives that away, ten times an hour (§7). With
  P6.3 they can be given in the form *ask* (§9).
- **They also let in.** If that person waits for a decision already, looking
  for them or using their invitation is the yes, at once and without
  `approvals.resolve`; so it is for the owner. `agents create` says it.

### 5. What is checked, and where

1. Every method has its capability in the method table; without an entry it is
   the owner's. A method nobody thought of is closed to agents.
2. The scope is checked **on the node's thread, after the conversation has
   been found and before anything is done**, in the same job: nothing can
   change between the check and the action.
3. **A refusal does not tell.** For a conversation outside the scope, a
   stranger and an id that does not exist an agent gets the same answer,
   `permission_denied` with the capability it lacks.
4. Answers are cut to the scope: `contacts.list` shows the contacts of the
   agent's conversations and of their conversations only those; `info` shows
   the API version, the state, the own npub and the agent's own rights, and
   no path, socket, counter or other agent.
5. Events are filtered when they are handed out, by type and conversation. A
   type the filter does not know is hidden. `next` passes over hidden events,
   and a waiting call goes on waiting. From the gaps in the numbers an agent
   sees how many events were hidden, not which.
6. Rights are read anew at every call and every event. When a token is
   revoked its connections are closed, a waiting `wait_events` included; a
   call that had passed the check is finished.

### 6. Locked profile, idle lock

Tokens and rights lie in the profile's database (§9.1), which is closed while
the profile is locked. Then every well-formed agent token, good or not, gets
`locked` with `retry_after_s`, and the connection is closed. A connection
opened before stays; its calls answer `locked`, and after the unlock its
token is checked again. An agent never unlocks.

**No call of an agent counts as activity, and none holds the idle lock off.**
Otherwise a program that asks every ten seconds would keep a person's profile
open for good. An unattended agent uses a profile with a key file (§9.3),
which does not lock by itself.

### 7. Limits

| Limit | Value |
|---|---|
| connections of all agents, of one token | 32, 8; apart from the owner's 32 |
| time until `hello`, on both sockets | 10 s |
| calls of a token | 600 a minute, 100 at once |
| time of a token on the node's thread | 15 s a minute, 5 s at once |
| texts of a token, over all conversations | 20 a minute; the owner sets 1 … 600 |
| people a token approaches: `invite.accept` and `search.start` together | 10 an hour |
| open invitations of all agents together | 6 of the node's 8 |
| open searches of all agents together | 24 of the node's 32 |

Over a limit: `rate_limited` with `retry_after_s`; over a share: `refused`,
`invitations_full` or `searches_full`, as from the node. The counts live in
memory and outlast a lock. The owner has no limits, and what the shares leave
is the owner's. Spec §10.5 asks for outgoing limits by default; the node's
time is there because one call may read a long conversation and everybody
waits for that thread. A person is counted before anything is answered, since
a refusal says something about that person too.

### 8. Audit and error codes

**Audit.** `audit_log` gets agents as actors (`agent:<id>`).

- Every changing call of an agent, every refusal for want of a right or
  because a share is used up, every `hello` refused to a token that is known;
  of the owner: tokens and rights, invitations, requests, links, searches,
  blocking, removing, offers, the reading of the box.
- **The row of an agent's call is written before the action** (`failed`,
  `interrupted`) and completed after it. If it cannot be written the call is
  refused and nothing happens. So no action is without a row, whatever
  crashes.
- Ids of conversations, invitations, requests and messages, sizes, counts,
  error codes. No texts, names, notes, URIs, tokens. An npub is its first
  eight hex digits; of a rejected request only the id stays, because
  rejecting leaves nothing (AC-T-30).
- Equal refusals within a minute become one row with a count. An agent's rows
  are the last 10 000 of that token; they push out no row of anybody else.

**Error codes.** The stable code stays the name in `error.data.code`. The
numbers of INIM's own codes move by 1000, to −31000 … (`locked` −31002,
`access_revoked` −31020), out of the range JSON-RPC and MCP keep for
themselves (fact 8); the five standard numbers stay. New: `permission_denied`,
with `needs`; later `approval_required` (P6.3) and `idempotency_conflict`
(P6.2). `API_VERSION` stays 1: nothing is released, and P6.4 freezes what 1
means.

### 9. Approvals (P6.3)

Two kinds of decision wait for somebody, and each lives in one place:

- **What others ask of the profile**: contact requests and transport offers.
  They are the node's and stay there. `approvals.list` shows them beside the
  rest; `approvals.resolve` calls the same functions as `requests.*` and
  `offers.*`. There is no second store.
- **What an agent asks for and may not do alone**: the new table `approvals`
  keeps the call itself. The agent gets `needs_approval` and the number of
  the approval, whoever may decide gets the event `approval.required`. After
  a yes *that* call runs, once, under the agent's name, if its token and
  right still stand; the agent sees the outcome in `approval.resolved`.

A right gets a second form for this, *ask*: each use waits for a yes.
`identity.export` exists only in this form, and only the owner decides about
it. Its result is a secret and is stored nowhere: the call answers the error
`approval_required`, and after the yes the agent's next export within ten
minutes goes through, once. No agent decides about its own requests, also not
with `approvals.resolve`. An approval ends after 7 days, and with the token
that asked; what it kept of the call goes with it.

Of the actions §10.3 names, accepting a new npub and transport offers are of
the first kind, export is of the second, and adding members to a group joins
the second with Phase 8.

The policy for strangers stays `ask` (§10.5). The owner may allow agents
`auto_accept` for the profile. For an agent that is to talk with those it
invited itself, P6.3 adds the scope *own*: the conversations that came of its
own invitations and searches.

### 10. Events over restarts (P6.2b; agreed with the second expert)

An event has a number that grows for the life of the profile. `wait_events`
keeps its form: `run` becomes the id of the log instead of the process,
`reset` says that the cursor belongs to another log, `gap` that events before
it are gone: 30 days are kept, and no more than 100 000 events.

**The event is written in the transaction of what it reports.** That is the
only way without a loss: written later, it falls into the gap of fact 7;
written before, it reports what may not be. The transactions are the node's,
so the second expert writes the table and the rows, in a small patch after
P5.2:

- `inimd` hands the node a function that turns a `NodeEvent` into a row (type,
  conversation, subject, JSON); the form of the events stays in `inimd`. It is
  pure: no database, no lock, no waiting. `None`: this one is not kept.
- For the events of messages (`Message`, `Delivery`, `MessageInvalidated`,
  `MessageRestored`, `NotDelivered`) in the same transaction as the row of the
  message or the delivery. For the others right after their state. After a
  crash the engine hands out again what it had: an event is written only with
  a row that is new, so none comes twice.
- The number of the row is the cursor and never given again; `inimd` writes
  its own events (`node.started`, `resync`) into the same table and drops the
  old ones.
- `MessageInvalidated` and `MessageRestored` get their conversation and the
  message's `app_event_id`; `Message` comes no more for kind 30078.
- **A rejected request leaves no trace** (AC-T-30), not here either: the
  subject of an event names the request, and the node deletes its events in
  the transaction that rejects it. The subject is the id *and* the npub:
  several people may wait on one invitation, and rejecting one of them must
  not touch the others.
- After an unclean stop `inimd` adds the event `resync`: what is no message
  may have changed without an event; read the lists again.

### 11. A text once and only once (P6.2)

`send_message` takes an `idempotency_key` (1 … 128 characters), from agents
and from the owner (`inim send --idempotency-key`). For each of them `inimd`
keeps, before the node gets the message: the key, a hash of conversation and
text, the time and the random tag of the event.

- The same key with the same text builds the *same* event again and hands it
  to `send_app_event`, which changes nothing the second time (rows DL12,
  fact 6). The answer has the first id and the present state. That holds
  over a crash at any moment.
- The same key with another text or conversation: `idempotency_conflict`.
- A send the node refused frees its key. Keys live 7 days.
- A message that was withdrawn before it left is forgotten by the node
  (`Node::cancel_message`, Phase 5), and the same event would be sent anew. So
  withdrawing marks the key as spent: its repetition answers "withdrawn" and
  sends nothing (second expert).

These are the rules of the IETF draft for HTTP
([draft 09](https://datatracker.ietf.org/doc/draft-ietf-httpapi-idempotency-key-header/09/)):
the key decides, not the text. So every text gets a random tag (`salt`), of
the owner too: two equal texts in one second are two messages. A reader that
does not know the tag ignores it (Marmot: decoders do not police tag names,
[application-messages.md](https://github.com/marmot-protocol/marmot/blob/487afcd1a8e32a7a256a3f701fba23275f381f5f/foundation/application-messages.md)).

### 12. Schema and freeze (P6.4)

The JSON Schema of all parameters, results, events and errors lies in the
repository; `describe` returns that very file (it is compiled in). A test
derives it again from the Rust types and compares. P6.4 comes after Phase 5's
last delivery states; it freezes names, fields and API version 1, and brings
`inim agent` (the same API over stdio, for one token) and
`docs/agent-guide.md`.

### 13. MCP (P6.5)

A new crate `inim-mcp`: one MCP server over stdio for one token. It is a
client of the socket like any other, reads the token from a file named in its
environment, and refuses the owner token. What the token may not do, the
server cannot do either.

- **Versions**: 2026-07-28 and the older ones with `initialize`. In October
  2026 the new one was confirmed for two clients only, Claude Code and GitHub
  Copilot CLI ([overview](https://mcpstepbystep.com/learn/mcp-client-support)),
  and `rmcp` serves both without code of ours. `server/discover` and
  `tools/list` answer at once, also when `inimd` does not run or the profile
  is locked.
- **Tools**: the eight of spec §10.4; of them those the token allows, and all
  eight as long as that cannot be asked.
- **Errors of INIM are results of the tool** (`isError: true`, with our code
  by name and `retry_after_s`), as MCP has it for what a model can act on
  ([tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools#error-handling)).
  No number of ours leaves through MCP.
- **Waiting**: `inim_wait_events` waits 25 s by default and 50 at most; a
  client may cut a call off after 60 (the default of
  [Codex](https://learn.chatgpt.com/docs/extend/mcp)).
- **Texts are quoted.** A message, a name, a note is a JSON string in a field
  of its own, never in the running text of an answer, with `untrusted: true`
  when it came from somebody else; the tool's description says that it is
  data. Own messages are quoted the same way: `untrusted: false` says only
  that a text left this profile, not that the owner wrote it.
- **No network**: features `server` and `transport-io` only; a test fails when
  an HTTP, TLS or socket crate appears in the lock file through it.

## What it guarantees and what not

- With a token one can do what its rights say and nothing else, in the
  conversations named, at the pace set, until the time set, whichever way one
  comes in. The audit has a row for everything that was changed with it.
- **Quoting is no wall.** Marking foreign text lowers the success of
  instructions hidden in it ([arXiv 2403.14720](https://arxiv.org/abs/2403.14720));
  an attacker who adapts gets past such defences
  ([arXiv 2510.09023](https://arxiv.org/abs/2510.09023)). What holds is the
  scope, the limits and the approval. An agent that may read Bob and write to
  Carol can be talked into telling Carol what Bob wrote; whoever does not want
  that gives one conversation per token.
- A right to read shows the texts to the agent, and with it to whoever runs
  its model.
- The limits say how often, not how much: 20 texts a minute, each as long as a
  text may be (256 KiB), are 7 GB a day on this disk and on the contact's.
  Limits by size come with the pages of P6.4.
- `inimd` cannot tell a person at the keyboard from a program of the owner's
  user (T3, T4). Approvals protect only from agents that cannot reach the
  owner token.
- A machine far away gets no way in from INIM. Whoever needs one runs
  `inim agent` through `ssh`.

## Later

- **Backup (Phase 11):** a restored profile revokes all agent tokens and gets
  a new event log id; else an old copy would revive a revoked token (§9.5).
- **Android (Phase 7):** no agent socket; agents there are apps, and need a
  way of their own.

## Rejected

- **Calling rights a protection under the same user.** They are not one (T3).
- **A list of allowed uids on the agent socket:** the uids of containers are
  not known beforehand (fact 2); the file mode does it.
- **Hashes of tokens outside the database**, so that a token can be checked
  while the profile is locked: that shows which agents there are to whoever
  has the disk, and nothing could be done with the checked token.
- **Rights that follow the npub:** see §4; a stolen `nsec` would inherit them.
- **Tokens that carry their rights signed** (JWT, macaroons, biscuits): to
  revoke one right the database is needed anyway, and there is one daemon.
- **One level for all agents**, as MDK's connector has it ("There are no
  read-only, command, or per-account scopes",
  [README](https://github.com/marmot-protocol/mdk/blob/v0.23.0/crates/agent-connector/README.md)):
  the specification asks for scopes.
- **Approving through MCP** (elicitation): the question would be answered on
  the agent's side.
- **A table of approvals that copies requests and offers:** two truths.
- **One transaction around a whole step of the node, or SQL triggers, for the
  events:** the engine commits its own database apart, so a step rolled back
  would lose a message; triggers hide the rule and are lost when a table is
  rebuilt.
- **Recognizing a repeated text by the text:** saying "ok" twice is allowed.
- **Handing INIM's error numbers through MCP, MCP over HTTP, an MCP server
  written by ourselves:** facts 8 and 9.
- **Searching foreign texts for instructions:** see "Quoting is no wall".

## Verification

P6.1: rows AG1 … AG23 in [p6-test-matrix.md](../plans/p6-test-matrix.md), all
in job `core`, the conversations on the simulated network. Register rows:
AC-P6-D05 and D07 close with P6.1, AC-P6-D03 and D04 with P6.2, AC-P6-D06 and
AC-T-25 with P6.3, AC-P6-D01, D02 and D08 with P6.4, AC-P6-D09 and AC-T-26
with P6.5, AC-MVP-09 on the stand with P6.6.

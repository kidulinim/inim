# Phase 6 plan — Agent API, rights, approvals, MCP

**Status:** done 2026-12-29; plan (Phase 6 author, 2026-12-24), agreed with the first and the
second expert (2026-12-25, their corrections worked in); **P6.1 complete** (CI
run 51695187946), **P6.2a** (51812659886), **P6.2b** (51832974688) **and P6.3**
(52190418114) **complete**, **P6.4 and P6.5**
(52448860439) **and P6.6** (52565877496) **complete**.
Spec v0.12 §13 Phase 6, §10.2 … §10.5, §11, §15.1, §15.3.
The decisions and their reasons: [ADR-015](../adr/ADR-015-agent-api.md).
Criteria go into [`p6-test-matrix.md`](p6-test-matrix.md) before each patch's
first CI run (those of P6.1 … P6.5 are there); results into
`p6-results.md`.

Phase 4 gave `inimd` the methods of the node; the CLI uses them with the
owner's token. Phase 6 opens the same methods to programs and AI agents, each
with rights of its own, so that an agent can go from an invitation to a
conversation without a human (AC-MVP-09) and cannot do what it was not given.

## 1. Decisions of 2026-12-24 (owner)

| # | Decision |
|---|---|
| S1 | Phase 6 is a third lane of work and starts **before the end of Phases 4 and 5**. Its patches touch neither the fork nor the transport crates nor `inim-node`, `inim-wire`, `inim-mls`; the row that needs two real routers closes on the stand in patch P6.6. |

## 2. What the research found (2026-12-24, on `a624338`; R-17 … on 2026-12-25)

"Measured": a test of its own on the simulated network, through the very jobs
of `node_api.rs`, or a trial program; "read": in the source named; "review":
found by the expert named, and measured again here.

| # | Finding | How | Handled in |
|---|---|---|---|
| R-1 | The owner token is readable by every program of the owner's user, and an agent with a shell is one. The uid of the peer does not tell an agent from the owner: a rootless container shows the owner's | measured; Claude Code's documentation | ADR §1, §2 |
| R-2 | A socket file mounted into a container is dead after `inimd` restarts, its directory is not | measured | ADR §2 |
| R-3 | A token cannot be checked while the profile is locked: rights lie in the database | read: `core.rs` | ADR §6 |
| R-4 | `wait_events` is no activity, but **every call of a node method is, and it holds the idle lock off while it runs** (`node_call`, `Serving`): an agent that asks for messages every minute would keep a person's profile open for good | read: `server.rs` | ADR §6 |
| R-5 | `info` shows paths, sockets and counters, events show npubs and ids of everything | read: `server.rs`, `node_api.rs` | ADR §4, §5 |
| R-6 | Refusals tell whether an npub is a contact or blocked | measured | ADR §5 |
| R-7 | **A contact removed and added again has two 1:1 conversations.** By npub, `send_message` and `messages.list` answer `ambiguous_conversation` from then on, at both ends, **for the owner too** | measured, both ways of coming back (both had removed each other; one asks again) | ADR §4; settled by P6.1 and P5.2b (§5 below) |
| R-8 | **The former conversation still carries texts both ways** when both devices kept it. Spec §6.5 and ADR-005 (patch D10, note 5) say that it is only read from then on | measured | ADR §4; settled by P5.2b (§5 below) |
| R-9 | Two equal texts in one second are one message | measured: 1 of 2 arrives; with a random tag 2 of 2 | ADR §11 |
| R-10 | An event is lost when `inimd` dies between storing a message and handing the event out | measured: message there, event never | ADR §10 |
| R-11 | The approval queue exists in part (`requests.*`, `offers.*`) and is the node's | read | ADR §9 |
| R-12 | The audit has only the core's own actions, no actor but the owner, and no end | read: `audit.rs` | ADR §8 |
| R-13 | Agents could take all 32 connections and shut the owner out; a connection that never says `hello` stays for good | read: `server.rs` | ADR §7 |
| R-14 | `messages.list` reads the whole conversation from the database and then drops all but the last page; the node's thread waits for it | read: `node_api.rs`, `db.rs` | ADR §7; P6.4: a page is read by the index and no further (row SF9) |
| R-15 | INIM's error numbers collide with MCP's; `rmcp` passes them on unchanged | measured; MCP 2026-07-28 | ADR §8, §13 |
| R-16 | `rmcp` 3.17.0 without its HTTP part: 26 packages more, none of them HTTP or TLS; Rust 1.90; old and new clients | measured | ADR §13 |
| R-17 | The directory of the agent socket can be swapped by whoever may write above it | review (first expert) | ADR §2 |
| R-18 | A program of the same user that does not see the profile directory reads the owner token through `/proc/<pid>/root` and the memory through `/proc/<pid>/mem`, unless its process space is its own | review (first expert) | ADR §2 |
| R-19 | Eight open invitations and 32 searches are all a profile has: one agent could hold them all. A search counts as a yes to a request that waits | review (first expert) | ADR §4, §7 |
| R-20 | `group_before` leaves two present conversations with an npub when a larger group has come down to the two | review (second expert) | ADR §4; settled by P5.2b: the node keeps which one is the contact's |
| R-21 | `message` events and `messages.list` show what INIM's nodes write each other | review (second expert) | ADR §4 |
| R-22 | **Events lose the id of the invitation or the search they are about:** the log writes the event's number over it | read: `node_host.rs`; found while the filter for an agent's own objects was written | `invitation_id`, `search_id` in `event_json` |
| R-23 | `invite.accept` with an invitation that somebody else has used already answers with that request, `search.start` ends another's open search for the same person: an agent would take over what is not its own | read: `enroll.rs`, `search.rs` | ADR §4 |
| R-24 | A text whose call had no answer is there twice when a program sends it again. A key written down after the text was sent, as MDK's connector does it, does not help when the program dies in between | measured: `inimd` killed 24 times while it sent; read: MDK v0.23.0 | ADR §11 (P6.2a) |
| R-25 | Whether there is a message can be asked of the node after any crash: it stores its own messages first. So neither the event nor its tag has to be kept for a repetition, and a withdrawn text lies nowhere | read: `delivery.rs`; measured at each point of a send | ADR §11 (P6.2a) |
| R-26 | Six texts of 200 000 characters from a contact make the answer of `messages.list` longer than a line that `inim` reads (1.2 MB; 1 MiB): the conversation cannot be shown as long as they are on the page. Found while the same was kept away from `approvals.list` | measured | P6.4: a page is limited by size too (row SF9) |
| R-27 | Codex cuts a tool's result of more than 40 000 bytes out in the middle, Claude Code shows the beginning of one with more than 50 000 characters: the marks around somebody else's words may be what is gone | read 2026-12-28: [outflank](https://outflank.nl/blog/2026/09/30/mcp-design), [Claude Code](https://code.claude.com/docs/en/mcp) | ADR §13: 32 KiB at most, in pieces (row MC6) |
| R-28 | Which part of a result a model sees is another in each program: `structuredContent`, `content`, or the second only of an error | read, the same places | ADR §13: both say the same (row MC5) |
| R-29 | **`inim approvals` did not show tag characters:** a text with words that only a model reads looked harmless to whoever said yes to it | tried out; [arXiv 2607.05744](https://arxiv.org/abs/2607.05744) | ADR §13: `inim` writes them out, `inim-mcp` counts them (row MC14) |
| R-30 | A wait that a program gives up would go on until its time is over, and hold one of the eight connections of the token | read: `events.rs` | ADR §13: whoever gives up ends the connection (row MC8) |

## 3. Patches

| Patch | What | Needs | Register rows |
|---|---|---|---|
| **P6.1 access** (first with code; **complete**) | tokens, rights, agent socket, limits, audit, error numbers, `inim agents` | the review of ADR-015 §1 … §8 and of the criteria | AC-P6-D05, D07; the denial part of AC-T-25 |
| **P6.2a one text, once** (**complete**) | `idempotency_key`, the random tag, withdrawing a message (`Node::cancel_message`; it spends the key); what an npub names and which conversations are only read, as the node keeps it | P6.1; P5.2b | AC-P6-D04; its part of AC-T-25 |
| **P6.2b events that last** (**complete**) | the event log in the database, cursors over restarts, `resync`, where to begin (`last`); `inim events` with a cursor | P6.2a; the event rows of the second expert (§5), done with P5.2b | AC-P6-D03 |
| **P6.3a approvals** (**complete**) | `approvals.*`, rights that ask, `identity.export` | P6.1, P6.2b | AC-P6-D06, AC-T-25 |
| **P6.3b an agent with contacts of its own** (**complete**) | the scope *own*, `auto_accept` for agents when the owner allows it for the profile | P6.3a | its part of AC-MVP-09 |
| **P6.4 schema and freeze** — **complete** (CI run 52448860439) | JSON Schema in the repository and in `describe`, API version 1 frozen, `inim agent` over stdio, `docs/agent-guide.md`, a page of messages after a cursor, a failed message sent again (`Node::send_again`), limits by size, fuzzing of requests (§15.2). It stands on P5.5, whose methods, fields and events are in version 1 from the start | P6.3b | AC-P6-D01, D02, D08 |
| **P6.5 MCP** — **complete** (CI run 52448860439) | crate `inim-mcp`: eleven tools over standard input and output; `inim` shows what nobody sees in a text; the part on MCP in the guide | P6.4 | AC-P6-D09, AC-T-26 |
| **P6.6 unattended** — **complete** (CI run 52565877496) | an agent alone from invitation to conversation, over two real routers | P6.5, the stand (first expert), P5.6 | AC-MVP-09 |
| **P6.7 told without asking** | events over MCP by push and by poll; an agent hears of the texts others here write; the right `transit.configure` | P6.5, P5.6 | none: it is what ADR-015 had left for later |

The order is the first expert's, with P6.2 and P6.3 in two parts each: sending
once and only once does not wait for the event rows, nor what waits for a yes
for the scope *own*. The node's own changes of a
group (`Node::changes`, `cancel_change`, Phase 5) get methods with the group
methods of Phase 8. A patch that changes this list says so here.

## 4. P6.1 — design

### Files

| File | New or changed | Holds |
|---|---|---|
| `inim-core/migrations/0013_agents.sql` | new | the tables below |
| `inim-core/src/agents.rs` | new | tokens and rights in the database: make, check, list, grant, revoke, renew |
| `inim-core/src/audit.rs` | changed | actor, a row begun and completed, the last 10 000 per agent |
| `inim-core/src/core.rs` | changed | the ways to both that do not count as activity |
| `inim-ipc/src/agents.rs` | new | capabilities, which method needs which (without an entry: the owner's), parameters, token file of an agent |
| `inim-ipc/src/lib.rs`, `src/node.rs` | changed | `agents.*`, `permission_denied` with `needs`, the numbers, who may call a method in `describe`; `service` in `messages.list` |
| `inimd/src/agents.rs` | new | live rights, connections, limits, the steps of a call |
| `inimd/src/agent_gate.rs` | new | scope check on the node's thread; answers and events cut to the scope |
| `inimd/src/agent_socket.rs` | new | the rules for the path, the socket |
| `inimd/src/server.rs`, `main.rs` | changed | who a connection is; time until `hello`; the options; the memory closed; the owner's rows in the audit log |
| `inimd/src/node_host.rs` | changed | the event log hands events out through a filter |
| `inimd/src/node_api.rs` | changed | `resolve` takes the present conversation (ADR §4), `service` in `messages.list`, events name what they are about `invitation_id` and `search_id` |
| `inim-cli/src/main.rs`, `src/agents.rs` | changed, new | `inim agents …`, `--token-file`, `--socket`, `inim daemon start --agent-socket` |
| the specification §10.2, §10.3 | changed | the agent socket, the commands, the capability `search` |

No new dependency: `sha2`, `getrandom` and `hex` are there. `inimd` gets
`inim-node` with the feature `sim` for its tests only, as `inim-transport` has
it; the shipped programs are built without it (check C5 of job `core`, since
WP4 patch D10.2).

### Tables

```sql
CREATE TABLE agent_tokens (
    id             BLOB    PRIMARY KEY CHECK (length(id) = 8),
    name           TEXT    NOT NULL,        -- unique among those not revoked
    secret_hash    BLOB    NOT NULL CHECK (length(secret_hash) = 32),
    sends_per_min  INTEGER NOT NULL CHECK (sends_per_min BETWEEN 1 AND 600),
    created_at     INTEGER NOT NULL,
    expires_at     INTEGER NOT NULL,
    revoked_at     INTEGER
) STRICT;

-- One right. scope: for read and send, NULL for the others. npub: whose 1:1
-- conversation it was when it was granted, for display.
CREATE TABLE agent_permissions (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    agent         BLOB    NOT NULL REFERENCES agent_tokens (id) ON DELETE CASCADE,
    capability    TEXT    NOT NULL,
    scope         TEXT    CHECK (scope IN ('conversation', 'all')),
    conversation  BLOB    CHECK ((scope IS 'conversation') = (conversation IS NOT NULL)),
    npub          BLOB    CHECK (npub IS NULL OR length(npub) = 32),
    created_at    INTEGER NOT NULL,
    expires_at    INTEGER,
    revoked_at    INTEGER
) STRICT;

-- Which invitation, request on an invitation or search an agent made: the id;
-- of a request the id and its inviter's npub (the id is the inviter's choice).
CREATE TABLE agent_made (
    kind    TEXT    NOT NULL CHECK (kind IN ('invite', 'request', 'search')),
    object  BLOB    NOT NULL,
    agent   BLOB    NOT NULL REFERENCES agent_tokens (id) ON DELETE CASCADE,
    at      INTEGER NOT NULL,
    PRIMARY KEY (kind, object)
) STRICT;
```

### Methods (owner only) and shapes

| Method | Parameters | Answer |
|---|---|---|
| `agents.create` | `name`, `capabilities`: list of `{capability, conv?, ttl_s?}`, `ttl_s?`, `sends_per_min?` | `id`, `token` (only here), `name`, `created_at`, `expires_at`, `sends_per_min`, `rights` |
| `agents.list` | — | the same without `token`, with `state` (`active`, `expired`, `revoked`) and `connections`; each right with `state` (`active`, `expired`, `revoked`, `former`) |
| `agents.grant` | `id`, `capability`, `conv?`, `ttl_s?` | the right |
| `agents.revoke` | `id`, `right?` | `id`, `right`, `state`, `connections_closed` |
| `agents.renew` | `id`, `ttl_s?` | `id`, `expires_at` |

`conv` is an npub, a group id or `all`. `agents.create` makes all or nothing.
`agents.grant` and `agents.revoke` are spec §11's `grant_agent_capability` and
`revoke_agent_capability`. In an answer `conversation` is a group id, `"all"`
or `null`, and `state` a word:

```json
{"id": 7, "capability": "send", "conversation": "5f0c…", "npub": "npub1…",
 "expires_at": 1798761600, "state": "active"}
```

The answer to an agent's `hello`; its `info` has the same and `npub` and
`node` (`running`, `stopped`, …):

```json
{"api_version": 1, "daemon_version": "0.1.0", "state": "unlocked",
 "agent": {"id": "9f3a5c7e1b2d4f60", "name": "helper", "expires_at": 1798761600,
           "sends_per_min": 20, "rights": []}}
```

A refusal; for a method of the owner `needs` is `owner`:

```json
{"code": -31022, "message": "this token lacks send for this call",
 "data": {"code": "permission_denied", "needs": "send"}}
```

### Command line

```text
inim agents create NAME [--read CONV|all]… [--send CONV|all]… [--allow CAPABILITY]…
                        [--ttl 90d] [--sends-per-minute 20] [--token-file FILE]
inim agents list
inim agents grant ID (--read CONV | --send CONV | --allow CAPABILITY) [--ttl 24h]
inim agents revoke ID [--right N]
inim agents renew ID [--ttl 90d]
inim --token-file FILE [--socket PATH] COMMAND      # any command, as that agent
inimd --agent-socket PATH [--agent-socket-group GROUP]
inim daemon start --agent-socket PATH [--agent-socket-group GROUP]
```

`GROUP` is a number or a name in `/etc/group`. Without `--token-file` the
token is printed once. `agents create` says in one line that rights do not
hold back a program that can read this user's files (ADR §1, T3), and in
another, if it applies, that `search` and `invite.accept` let in whoever waits
already (ADR §4). `INIM_TOKEN_FILE` and `INIM_SOCKET` do what the options do.
As an agent, `inim` neither starts `inimd` nor makes agents, and a file with
the owner token is refused: that token goes to no other socket than its own.

### The steps of an agent's call

1. Calls used up: `rate_limited`.
2. Unknown method: `method_not_found`. A method of the owner:
   `permission_denied`, locked or not.
3. Profile locked: `locked`. Token ended or revoked: `unauthorized`,
   connection closed.
4. Capability missing: `permission_denied`.
5. Node time used up: `rate_limited`.
6. On the node's thread, in one job: the form of the parameters; rights once
   more; the conversation is found, or the object, and the scope checked; the
   text or the person is counted, the share looked at; for a changing call the
   audit row begun; the method's own job; what it made and the audit row
   completed; the answer cut to the scope.

### Traps

- `Core::storage()` counts as activity and `node_call` holds the idle lock
  off: an agent's call goes past both.
- The node's thread may take the core's lock for a moment (step 6); nobody may
  hold the core's lock while waiting for the node's thread.
- `bind_private` deletes whatever lies at its path: right for a file of the
  profile, wrong for a path somebody typed.
- The rights in memory are emptied when the profile locks, under `life`, before
  the core closes the database.
- An error text must not name what the code hides: one text for every
  `permission_denied` of a capability.

### Tests without the stand

Conversations, scopes and events are tested inside `inimd` with real nodes on
the simulated network and the very jobs of `node_api.rs`. Tried: three nodes,
two enrollments and texts both ways take 5.4 s in a debug build. Tokens,
sockets, locking and limits are tested on the daemon as a process, as in
`node_rpc.rs`; the CLI as in `cli.rs`.

## 5. What the others do (agreed 2026-12-25)

| Who | What | For |
|---|---|---|
| second expert | consent to `resolve` in `node_api.rs`, with a rule for more than one present conversation (R-20): done in P6.1, row AG7 | P6.1 |
| second expert | **the former conversation is only read**, as the specification says: the node refuses to write or change there (`conversation_closed`), from the transaction in which the new contact is accepted. It remembers for each contact which conversation is the present one (`Node::conversation_with`). Done with P5.2b; `resolve`, the gate and `contacts.list` ask the node since P6.2a (row ON14) | R-7, R-8, R-20 |
| second expert | **the events in the node's transactions** (ADR §10), the table `events` with them; the conversation and `app_event_id` in `MessageInvalidated` and `MessageRestored`; no `Message` for kind 30078. Done with P5.2b | P6.2b |
| second expert | the node stores a message of its own before anything else happens to it (rows DL12, DL15), and can be asked whether it has it; one withdrawn before it left it forgets: his remark, ADR §11 is built on both | P6.2a |
| second expert | messages of a conversation before or after a place (`seq`), at most so many and so long, from the database: `Db::messages_page`, done with P5.5 (row MP1). P6.4 reads through it and puts `Db::message`, one by its id, beside it, as agreed | P6.4 (R-14) |
| second expert | `Node::create_link` adds `ttl_s` to the clock without a bound (`node/links.rs`): with 2^64 − 1 the sum overflows, a debug build stops there, a release build makes a link that has ended. Found by row SF19; since P6.4 no caller can give more than 2^53 − 1, and since P5.5 the node itself refuses more than ten years (`link_lifetime`, row LK4) | P6.4 (§12) |
| second expert | the events of a text of one's own, in the transaction that stores it or takes it back: `message.queued` and `message.withdrawn` with `group` and `app_event_id`, the second with `gone`; none for the messages of the nodes. Done with P5.5; the owner is told, agents are not yet | ADR §10 |
| second expert | deleting a conversation: its events go in the transaction that deletes its messages, one event says so, and `texts::forget_all`, `approvals::forget` and `origins::forget` are called there, by group id and in that transaction: they open none | when it comes (ADR §9, §10, §11) |
| second expert | nothing for P6.3b: whose a conversation is follows from what the node keeps anyway (`invite_claim`, `link_request`, `asked_again`, `box_request`, `box_search`, `invite_in`, `peer_lane`, `conversation`): the states of each, and when it came and ended. Whoever adds a way for two people to meet, or changes one of these, tells the third expert | P6.3b (§11) |
| second expert | the owner's consent to use a new invitation of a contact (P5.5) is a parameter of its own, `again`, and `agent_gate.rs` refuses it to an agent. Done with P5.5 (row AA7) | ADR §4 |
| first expert | `sudo -n setpriv` and `python3` stay in job `core` (rows AG17, AG18); the check that `sim` is not in a release build: done with WP4 patch D10.2 | P6.1 |
| first expert | the register's lane for Phase 6 (S1): done with D10.2 | — |
| first expert | `inim-mcp` in the list of job `msrv`: it builds on 1.90, and with his consent the patch puts it there itself | P6.5 |
| first expert | the stand | P6.6 |

## 6. Risks

| Risk | Handling |
|---|---|
| An agent with a shell is connected the easy way (way A), and its owner believes that rights hold it back | nowhere is way A called safe for it: `agents create`, the guide and the MCP server say what holds and what does not |
| A method or an event that comes later is open to agents by oversight | closed unless somebody opens it; row AG4 goes through all methods |
| Phase 5 changes events and delivery states while Phase 6 builds on them | unknown types are hidden from agents; what is new is added to version 1, nothing of it changes |
| A later patch breaks what programs rely on | `docs/api/v1.txt`: the test fails when a promise is gone (row SF7) |
| An agent keeps the node's thread busy | time on that thread is limited per token |
| MCP or `rmcp` moves on | a thin crate, an exact version, an API that is not made after MCP |
| P6.1 is large | one patch, because each half without the other gives no protection; its parts are in files of their own |

## 7. CI

Every row of P6.1 runs in job `core`. `core-evidence.sh`: the test names in
C1, `MIN_TESTS` raised, and in C8 the line `AG18 another user: ok` among those
that have to be in the report, so that this row is never skipped in silence.
Job `msrv` builds `inim-core`, `inim-ipc` and `inim-cli` as before. The stand
is not touched before P6.6.

## 8. P6.2a — design

Decision and reasons: ADR-015 §11, for the conversations §4. Rows ON1 … ON14.

### Files

| File | New or changed | Holds |
|---|---|---|
| `inim-core/migrations/0015_texts.sql` | new | the tables below |
| `inim-core/src/texts.rs` | new | what a key was used for, who wrote a text; what is written before a send, after a refusal, for a repetition and for a withdrawal |
| `inimd/src/texts.rs` | new | `send_message` (until now in `node_api.rs`) and `messages.withdraw`, for the owner and for agents; the `salt`; where a message stands, in one word |
| `inimd/src/agent_gate.rs` | changed | the check hands on the job as well as the parameters; one way to the owner's jobs; a former conversation is one the node calls so; `contacts.list` cut in all three fields |
| `inimd/src/node_api.rs` | changed | without `send_message`; three functions are shared; `resolve` asks `Node::conversation_with`; `conversation` and `former` in `contacts.list` |
| `inim-ipc` | changed | `idempotency_key`, `messages.withdraw`, `idempotency_conflict` (−31023) |
| `inim-cli/src/main.rs` | changed | `--idempotency-key`, `inim withdraw`, `inim messages --ids`; `inim contacts list` shows the former conversations |
| `inimd/src/world.rs` | new, tests only | what the tests of `agent_gate.rs` and `texts.rs` share, moved out of the first |

No new dependency.

### Tables

```sql
CREATE TABLE text_keys (
    actor         TEXT    NOT NULL,     -- 'owner' or 'agent:<id>'
    key           TEXT    NOT NULL,
    conversation  BLOB    NOT NULL,
    peer          BLOB,                 -- whose npub names that conversation
    message       BLOB    NOT NULL,     -- app event id
    text_hash     BLOB,                 -- NULL: taken back and forgotten
    taken         INTEGER NOT NULL DEFAULT 0,  -- 1: asked for again, or taken back
    at            INTEGER NOT NULL,
    PRIMARY KEY (actor, key)
) STRICT;

CREATE TABLE agent_texts (
    message  BLOB    PRIMARY KEY,
    agent    BLOB    NOT NULL REFERENCES agent_tokens (id) ON DELETE CASCADE,
    at       INTEGER NOT NULL
) STRICT;
```

### The steps of `send_message`

All of them in one job on the node's thread, so no two calls meet.

1. With a key: the row of this caller and key, not older than seven days.
   - No row: a new text.
   - The node has the message: the answer is that message, if text and
     conversation are the same, else `idempotency_conflict`. The key is marked
     (`taken`).
   - The node has it not, and the key is not marked: nobody ever had it. Its
     rows go; a new text.
   - The node has it not, and the key is marked: it was taken back; `withdrawn`.
2. For an agent: its right for the conversation of the row, or the one it
   names; for a new text also the former conversation and the limit.
3. A new text: the event with its `salt`; the rows of the key and of the
   author, committed; `Node::send_app_event`. Refused by the node, which then
   has nothing of it: both rows removed.
4. An agent's row in the audit log, begun before step 3: for a new text and for
   the first repetition, not for those after it.

`messages.withdraw`: for an agent, whether it wrote the text, and the limit; the
key marked; `Node::cancel_message`; when it is `gone`, the hash and the author
removed.

### Method and shapes

```json
{"jsonrpc": "2.0", "id": 1, "method": "send_message",
 "params": {"to": "npub1…", "text": "hello", "idempotency_key": "order 4711, paid"}}

{"app_event_id": "8c1f…", "group": "5f0c…", "state": "delivered", "repeated": true,
 "delivery": [{"npub": "npub1…", "state": "delivered", "reason": null, "at": 1798761600}]}
```

`messages.withdraw` {`conv`, `app_event_id`} answers

```json
{"app_event_id": "8c1f…", "group": "5f0c…", "state": "withdrawn",
 "gone": false, "maybe": ["npub1…"], "has": []}
```

```text
inim send --to CONV (--text … | --stdin) [--idempotency-key KEY]
inim withdraw CONV MESSAGE
inim messages CONV [--limit 50] [--ids]
```

Without the option `inim send` makes a key of its own, a new one for every
command. When the text may have gone (no answer, or an error that does not say
what is the matter with the call: `node_failed`, `internal`, `storage`, `io`,
`engine`) it names that key: the same command with it finds out what became of
the text and does not send it twice.

`contacts.list` names the groups of each contact, for one that was added again:

```json
{"npub": "npub1…", "conversation": "91aa…", "former": ["5f0c…"],
 "conversations": ["5f0c…", "91aa…"]}
```

### Traps

- What a message of the profile is, only the node knows. Nothing here may
  answer from its own table alone.
- `gone` and "never sent" look the same at the node. The mark on the key is
  what tells them apart, so it is set before the node is asked to forget.
- A failure of `send_app_event` does not mean that nothing was stored.
- What an agent may do without a limit of its own must not leave a row each
  time: the log keeps its last 10 000, and it could push out what it did.
- `state` in the first answer stays `queued`, whatever happened at once (row
  WE8 of Phase 4's WP6 builds on it).
- "It may have left" is said by the node as soon as it handed a datagram to
  the transport, also when no router was there.
- Whatever deletes messages one day has to call `texts::forget` for them, or a
  key would send one anew.
- The npub is kept with a key only when it names that conversation. Of another
  group that has come down to the two it does not speak, neither the first
  time nor later.
- One thing has two names for now: the owner hears `conversation_closed` from
  the node, an agent `former_conversation` (row AG7). P6.4 proposes one of
  them before the API is frozen. **P6.4: one name,** `conversation_closed`.

## 9. P6.2b — design

Decision and reasons: ADR-015 §10. Rows EL1 … EL14.

### Files

| File | New or changed | Holds |
|---|---|---|
| `inim-core/migrations/0016_event_log.sql` | new | the table below; the events themselves are in `events` (migration `0014`, second expert) |
| `inim-core/src/events.rs` | new | the log's id and end, reading after and before a number, `inimd`'s own events, the begin and the end of a run, what is dropped |
| `inimd/src/events.rs` | new | the rows the node writes; `wait_events` for the owner and for agents; what is told while the profile is locked; when `resync` is owed |
| `inimd/src/node_host.rs` | changed | hands the node its rows; the log in memory is gone; the begin and the end of a run, `resync`, dropping every hour |
| `inimd/src/agent_gate.rs`, `agents.rs`, `server.rs` | changed | `resync` in the filter; one `wait_events`; `info` says where the log ends |
| `inim-ipc` | changed | `last` in `wait_events` |
| `inim-cli/src/main.rs` | changed | `inim events`: `--last`, `--run`, `--wait`; `--follow` over a lock and a restart |
| `inimd/src/world.rs` | changed | for the tests: Alice's node lives in the profile of her `inimd`, as in reality |
| `inimd/tests/alice/` | new | for the tests: the profile with a conversation that P6.2a made for its rows, now for `events.rs` as well |

No new dependency.

### Table

```sql
CREATE TABLE event_log (
    one      INTEGER PRIMARY KEY CHECK (one = 1),
    id       BLOB    NOT NULL CHECK (length(id) = 8),  -- `run` in an answer
    dropped  INTEGER NOT NULL DEFAULT 0,   -- the last number dropped for its age
    running  INTEGER NOT NULL DEFAULT 0 CHECK (running IN (0, 1, 2))
) STRICT;
```

### A run of the node

1. Before the node opens: was `running` still 1, the last run ended without a
   word: `resync`, and `running` is 2, else 1. One transaction. With 2 nothing
   more is said, however often it is tried.
2. The node opens and writes its events; `node.started`, and `running` is 1.
3. While it runs: what it tells wakes those that wait. A step that failed, an
   event without a row: `resync`, no more than one a minute, tried again when
   it cannot be written. Every hour what is older than 30 days, or more than
   100 000, is dropped, 1000 at a time.
4. After it stopped: `node.stopped` with its reason, and `running` is 0. One
   transaction, and one hold of the core's lock with the lock of the profile:
   whoever hears of it finds the profile locked. A node that failed writes
   `node.failed`, unless the last event says just that, and `running` stays.

All of these are written on the node's thread, or when it has ended: never
beside a transaction of the node.

### `wait_events`

| Parameter | |
|---|---|
| `since`, `run` | `next` and `run` of the last answer |
| `last` | instead of the two: the last so many (0 … 1000) the caller may see, at once |
| `timeout_ms`, `limit` | as before: at most 60 000; 1 … 1000 (500) |

```json
{"run": "9d2c41f07be6a853", "reset": false, "gap": false, "next": 4713,
 "events": [{"id": 4712, "at": 1798185148503, "type": "message.delivery", "group": "5f0c…",
             "app_event_id": "8c1f…", "npub": "npub1…", "state": "delivered", "reason": null}]}
```

What a program does:

1. The first time: `last: 0`; read the lists; keep `run` and `next`.
2. `wait_events` with them, 60 s at a time. Handle the events, then keep the
   new `run` and `next`.
3. With `reset`, `gap` or an event `resync`: read the lists again.
4. `locked`, or no connection: wait a few seconds, and go on with 2.

```text
inim events [--last 50 | --since N [--run ID]] [--wait SECONDS] [--follow]
```

### Traps

- The number an insert gets is given while the database is locked for
  writing, so what is seen has nothing before it that is still to come. This
  holds as long as there is one database file and SQLite.
- `next` is where the reading ended, not where the log ends: what came in
  between is for the next call.
- The rights are looked at for every piece that is read, not once a call.
- A gap in the numbers says nothing: a rejected request takes its event along.
  What was dropped for its age has a number of its own (`dropped`).
- `node.stopped` is the one event that is known while the profile is locked.
  It is shown only to who has everything before it.
- The daemon must not wait for the core's lock while it holds it: who writes
  an event with the lock in hand uses the connection it has.
- Whatever deletes a conversation one day has to delete its events. The hole
  it leaves is no `gap` (row EL6): that looks at `dropped` alone.
- Where the log ends is known from memory while the profile is locked, and
  only if the last event of the run was written.

## 10. P6.3a — design

Decision and reasons: ADR-015 §9. Rows AP1 … AP18.

### Files

| File | New or changed | Holds |
|---|---|---|
| `inim-core/migrations/0018_approvals.sql` | new | the table below; the column `ask` of a right |
| `inim-core/src/approvals.rs` | new | the calls that wait: asked, decided, settled, each with its event in one transaction; how many, how long |
| `inim-core/src/agents.rs`, `events.rs`, `core.rs` | changed | `ask` in a right; an event about a conversation; the export for an agent, which is no activity |
| `inimd/src/approvals.rs` | new | keeping a call, running it after a yes, bringing to its end what was cut off, `approvals.*` |
| `inimd/src/agent_gate.rs` | changed | whether a call waits; running one after a yes without counting it again; the two events in the filter; the rows of the audit log |
| `inimd/src/agents.rs` | changed | the two forms of a right; a right that is taken away ends what waits for it |
| `inimd/src/node_api.rs` | changed | `invite.state` gives `uri` as long as somebody can use it; `approval` in `enrollment.request` and `offer.request` |
| `inimd/src/node_host.rs` | changed | the start of the node finishes what was cut off; every hour what is over is ended and forgotten |
| `inim-ipc` | changed | `approvals.*`, `ask`, what waits (`asks` in `describe`), `approval_required` (−31024) |
| `inim-cli` | changed, new | `inim approvals`, `--ask-send` and `--ask` in `inim agents` |

No new dependency.

### Table

```sql
ALTER TABLE agent_permissions ADD COLUMN ask INTEGER NOT NULL DEFAULT 0 CHECK (ask IN (0, 1));

CREATE TABLE approvals (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    agent         BLOB    NOT NULL REFERENCES agent_tokens (id) ON DELETE CASCADE,
    method        TEXT    NOT NULL,
    capability    TEXT    NOT NULL,
    conversation  BLOB,                 -- of a text, as it was found
    peer          BLOB,                 -- whose npub names that conversation
    params        TEXT,                 -- the call; NULL once it is settled
    key           TEXT,                 -- of a text
    state         TEXT    NOT NULL,     -- see below
    outcome       TEXT,                 -- JSON: ids and codes
    decided_by    TEXT,                 -- 'owner' or 'agent:<id>'
    created_at    INTEGER NOT NULL,
    expires_at    INTEGER NOT NULL,
    settled_at    INTEGER
) STRICT;
```

| State | |
|---|---|
| `open` | nobody has decided |
| `running` | the yes is there and it runs, or `inimd` died in between |
| `allowed` | the yes to an export, good for ten minutes |
| `done`, `failed` | it ran; with the ids, or the error and its reason |
| `unsure` | `inimd` died while it ran: it may have been done |
| `rejected`, `withdrawn` | a no; the agent took it back |
| `expired` | `too_late`, `token_ended`, `right_ended` |

### Methods and shapes

| Method | Who | Answer |
|---|---|---|
| `approvals.list` {`settled?`} | the owner and `approvals.resolve`: all; else its own calls | what waits, the oldest first, a long field with its first 500 characters and `cut`; with `settled` also the last 100 calls that are over |
| `approvals.state` {`id`} | the same | one row, the call whole |
| `approvals.resolve` {`id`, `approve`} | the owner, `approvals.resolve` | `approval`, `state`, and what came of it |
| `approvals.withdraw` {`id`} | the agent that asked | the same |

A call that waits answers

```json
{"state": "needs_approval", "approval": "call:17", "group": "5f0c…",
 "expires_at": 1798800000, "repeated": false}
```

and in `approvals.list` it is a row; what others ask has `kind` `request` or
`offer`, and `id` `request:<id>:<npub>` or `offer:<npub>`:

```json
{"id": "call:17", "kind": "call", "state": "open", "method": "send_message",
 "agent": "9f3a5c7e1b2d4f60", "agent_name": "helper", "group": "5f0c…", "npub": "npub1…",
 "call": {"text": "shall I?", "untrusted": true},
 "created_at": 1798195200, "expires_at": 1798800000, "settled_at": null, "decided_by": null}
```

```text
inim approvals list [--all] | show ID | accept ID | reject ID | withdraw ID
inim agents create NAME … [--ask-send CONV|all]… [--ask CAPABILITY]…
inim agents grant ID (… | --ask-send CONV | --ask CAPABILITY)
```

### The steps

1. A call whose right asks passes the same checks as any other (P6.1, §4): its
   form, the right, the conversation or object, the limits, the shares. Then it
   is kept instead of run, with a row in the audit log and the event.
2. A yes: what waits in vain or too long is ended first. The state is `running`,
   committed. The checks once more, without counting; the call runs with a row
   of its agent's. State and event, in one transaction.
3. The start of the node: a text that is `running` and that the node has is
   `done`; one it has not runs now; any other call is `unsure`.

### Traps

- Whoever runs the call must not count it: it was counted when it was asked.
- A text without a key gets one when it is kept; without it a crash after the
  yes would send it twice.
- An error does not say that a text was not stored (P6.2a). As long as its key
  is written down the call stays `running`, and the next start finds out.
- The link of an invitation is a secret of the two. It is in no event, no row
  of the audit log and no outcome.
- Whatever deletes a conversation one day also has to forget the calls that wait
  for it: `approvals::forget` is there for that (§5).
- A long text is no reason to refuse a call, but 64 of them in one answer are
  more than `inim` reads (`MAX_LINE`, 1 MiB): the list shows their beginning.

## 11. P6.3b — design

Decision and reasons: ADR-015 §4, "Its *own* conversations". Rows OW1 … OW16.

### Files

| File | New or changed | Holds |
|---|---|---|
| `inim-core/migrations/0019_own_conversations.sql` | new | the scope `own`; who made a public link; the tables `agent_asked`, `conversation_origin`, `owners_contact` |
| `inim-core/src/origins.rs` | new | what is under way between an agent and a person, whose the conversation is that comes of it, the owner's contacts |
| `inim-core/src/agents.rs` | changed | `Scope::Own`; `Made::Link`; the setting `agents.auto_accept` |
| `inim-core/src/texts.rs` | changed | `forget_all`: the texts of a conversation that is deleted |
| `inimd/src/agents.rs` | changed | what came of each agent, beside its rights; `own` in `agents.list`; `agents.policy`; the event `enrollment.met` |
| `inimd/src/agent_gate.rs` | changed | looks before the agent or the owner asks for somebody; `own` in answers and events; `auto_accept`; who may say yes to a contact that comes back; what the owner's removal means |
| `inimd/src/node_host.rs`, `events.rs` | changed | the node's thread looks after a step that told something, before a call and before the node opens; and it is looked at before events are read |
| `inim-ipc`, `inim-cli` | changed | `own` for `conv`; `agents.policy`; `inim agents policy`, `--read own`, `--send own`, `--ask-send own`; what a yes to a contact that comes back means |

No new dependency, and no change in the node.

### What is written down, and when

`agent_asked` has a row for each thing under way between an agent and a person:
its search, its request at an invitation of theirs, or theirs at an invitation
or a link of the agent's; and whether it is `shared`.

| When | What |
|---|---|
| an agent calls `search.start` or `invite.accept`, **before the node does** | is another way to that person open? What other agents have under way with them is shared from now on. After the node has taken it, the row, in one transaction with who made it |
| the owner calls one of the two, before the node does | everything agents have under way with that person is shared: somebody who waits is let in now, and the search leaves no trace |
| after each step of the node that told something, before each call, before the node opens | who has come by an agent's way gets a row; what is not shared yet is looked at once more. Another way counts if it is open, or came or ended since the agent began, whatever it reads now: of two that cross one reads `failed`, a request in the box `used`, a search `found` |
| there is a new `group_id` in `conversation` | whose it is: the agent's if the lane's `invite_id` and `inviter` name a row that is not shared and the person is not the owner's contact; else the owner's. Then the rows of that person go, and the agents that had one are told |
| the owner removes or blocks a contact | the person is the owner's contact no more |

A row goes otherwise only when nothing has come of it: withdrawn, expired,
refused, and no contact. `found` and `consumed` are not the end: the node says
so when there is the contact, and the conversation may be hours away (second
expert, 2026-12-27).

### Traps

- **Not a row is the safe error.** The agent's row is written after the node has
  taken the call, for only then is there an id. A crash between the two leaves
  a search nobody knows to be the agent's, and what comes of it is the owner's.
- "This agent", not "an agent": the way of another agent is as much another way
  as the owner's (first expert).
- A search is an invitation: the answer to it is a request at the invitation
  with the id of the search. Left out, every search that found somebody would
  look like another way.
- A person who was removed leaves a request `established` behind, and their
  former conversation. That is what the times and the new `group_id` are for.
- What is settled too late is lost: an agent that reads the log past an event it
  could not see yet never comes back to it. So it is settled in the same hold
  of the core's lock in which the events are read, and the rights are looked at
  after that (OW4).
- `a || b` of two blobs is a text in SQLite, and no blob is equal to a text.
- If somebody who looks for the owner answers the agent's search before their
  own request is out of the box here, nobody here knows that they looked: the
  node drops it as no longer needed. That conversation is the agent's. It is
  decided once (first expert).

## 12. P6.4 — design

Decision and reasons: ADR-015 §12. Rows SF1 … SF22.

### Files

| File | New or changed | Holds |
|---|---|---|
| `inim-ipc/src/api.rs` | new | the tables: methods, events, errors, reasons, rules. `METHODS` comes from `lib.rs` |
| `inim-ipc/src/schema.rs` | new | what a type is; the check of an answer; the document; the promises |
| `inim-ipc/src/number.rs` | new | which numbers a parameter can be |
| `inim-ipc/src/lib.rs` | changed | a line is read as JSON-RPC has it (`Request::read`); `Client::list` goes through the pages; `unavailable` |
| `inim-node/src/db.rs` | changed | `Db::message`, one message by its id, beside `Db::messages_page` of P5.5 |
| `inim-core/src/approvals.rs`, `audit.rs` | changed | the bytes that wait; the log before a place |
| `inimd/src/lists.rs` | new | lists in pages |
| `inimd/src/reading.rs` | new | `messages.list`, `messages.get`; the arm in `node_api.rs` goes |
| `inimd/src/texts.rs` | changed | `messages.send_again` |
| `inimd/src/agent_gate.rs`, `agents.rs` | changed | who may call the new methods; bytes of texts |
| `inimd/src/server.rs` | changed | `describe` of some methods; `hello` with a version; no answer longer than a line; every answer through the check |
| `inim-cli/src/agent.rs`, `describe.rs` | new | `inim agent`; what `inim describe` prints |
| `inim-cli/src/main.rs` | changed | `inim resend`, `inim messages --before`, `--after`; lists from page to page |
| `docs/api/`, `docs/agent-guide.md` | new | the document, the promises, what may change; the guide |

No migration and no new dependency; of the node one query more.

### Methods and shapes

| Method | Takes | Gives |
|---|---|---|
| `describe` | `methods`? | the OpenRPC document, of all or of these |
| `hello` | `token`, `client`?, `api_version`? | as before; `unsupported` for another version |
| each list: `invite.list`, `requests.list`, `link.list`, `search.list`, `blocklist.list`, `contacts.list`, `offers.list`, `agents.list`, `approvals.list`, `list_audit_log` | besides its own `after`?, `limit`? | `{"<name>": [rows], "next": null or a place}` |
| `messages.list` | `conv`, `limit`? (50, at most 200), `before`? or `after`?, `service`? | `group`, `messages` (each with its `place`), `next` |
| `messages.get` | `conv`, `app_event_id` | `group`, `message` |
| `messages.send_again` | `conv`, `app_event_id` | as `send_message` |

```text
inim describe [METHOD…]
inim agent --token-file FILE [--socket PATH]
inim messages CONV [--limit 50] [--before PLACE | --after PLACE] [--ids]
inim resend CONV MESSAGE
```

### Traps

- **The answers of lists change.** They were arrays, and an array has no room
  for `next`. It had to be now: after the freeze it would be another version.
- A place in a list is made of what the rows are ordered by, and that has to
  tell all rows apart: times alone do not. `call:9` comes before `call:10`.
- A place that is none is refused. Read as "nothing after it" it would make a
  long list look finished.
- A deleted message leaves a gap in the places; the number is not used again
  (`AUTOINCREMENT`), so whoever goes on from it misses nothing.
- serde takes a list for an object, by the order of the fields. Parameters in
  a list are refused, or that order would be a promise nobody knows of.
- `Option<Box<RawValue>>` reads a null as "not there". An `id` that is null has
  an answer, one that is not there has none.
- What was sent with `connection_lost` may have been carried out: only what
  changes nothing is asked again.
- A debug build of `inimd` refuses its own answer when the tables do not have
  it. A new field, word, reason or event is added to `api.rs` first.

## 13. P6.5 — design

Decision and reasons: ADR-015 §13. Rows MC1 … MC15.

### Files

| File | New or changed | Holds |
|---|---|---|
| `inim-mcp/src/main.rs` | new | the options, the token at the start, standard input that says when it ends |
| `inim-mcp/src/server.rs` | new | a call of a tool to `inimd` and back; the waits; errors |
| `inim-mcp/src/tools.rs` | new | the table of the tools, what a model reads of them, which parameters they take |
| `inim-mcp/src/shape.rs` | new | how long an answer may be |
| `inim-ipc/src/program.rs` | new | the connection of a program with a token: out of `inim agent`, which uses it now, as the commands with `--token-file` do |
| `inim-ipc/src/unseen.rs` | new | the characters of a text that nobody sees |
| `inim-ipc/src/schema.rs`, `agents.rs` | changed | the schema of parameters alone; the form of a token |
| `inim-cli/src/agent.rs`, `main.rs` | changed | over `program.rs`; what nobody sees is written out |
| `docs/agent-guide.md` | changed | "From an AI program: MCP", its table of tools written by a test |

`inimd` and the API do not change. No migration.

### Command line

```text
inim-mcp --token-file FILE [--socket PATH | --profile DIR]
```

`INIM_TOKEN_FILE`, `INIM_SOCKET` and `INIM_PROFILE` say the same, as for `inim`.

### Limits

| | |
|---|---|
| a result | 32 KiB of JSON |
| a text beside others, a text alone | 8 KiB, 24 KiB of JSON, then `rest_from` |
| rows if nothing is said, at most | 50, 200; of events 100, 100 |
| recipients of a text that are shown | 32, those it failed at first |
| a wait if nothing is said, at most | 25 s, 50 s |
| waits at a time | 4 |
| until the list of tools comes without `inimd` | 0.5 s |
| a line that comes in | 2 MiB |
| the descriptions: of one tool, of the server, everything | 1000 bytes, 1000 bytes, 12 000 bytes |

### Traps

- A wait that was ended from here must not be made again, though it only reads:
  the connection ends in the same way when `inimd` dies.
- `wait_events` without a place begins with the first event there is, up to
  30 days back. A model that calls the tool so wants what comes: it gets the
  place where the log ends.
- `last` of `wait_events` goes with no other parameter, so where there is no
  room for all of the last events fewer *last* ones are asked for.
- The place where a text is cut is one of its own bytes, and never inside a
  character; how much of it fits depends on how JSON writes it.
- What a program shows its model is not what goes over the pipe. Nothing may
  be in one of the two places only.
- `null` for a parameter is left out: some programs send it for whatever their
  model did not say. A name that the tool does not have is refused with those
  it has, and the model mends its call.
- A test that starts `inim-mcp` from another crate finds it beside `inimd`:
  `cargo test --workspace` builds it, since it has tests of its own.

## 14. P6.6 — design

An agent alone: rows UA1 … UA8. No method, no migration, nothing in the node or
in `inimd`; if a row finds something, it is mended by whose code it is.

**The programs are the ones we give to others**, not ones written for the test:
the program of the guide word for word, cut out of the file as rows SF20 do it;
`inim agent`, `inim --token-file` and `inim-mcp`. Only where a model would be
there is a script, since a model costs an account and is another one every day.
The script does what the instructions of `inim-mcp` say, and starts the server
again when that has ended, as programs with a model do.

**What starts them again** (ADR-015 §15): the guide gets two units for systemd, one
for `inimd`, one for a program. The test takes the command lines from there and
does what systemd does by them, so that what is shown is what people are told to
use. `systemd-analyze verify` reads both.

### Files

| File | New or changed | Holds |
|---|---|---|
| `docs/agent-guide.md` | changed | "What starts it again": the units, and why they are as they are |
| `inimd/tests/e2e_agent.rs` | new | rows UA1 … UA7 |
| `inimd/tests/programs/mod.rs` | new | the programs as others run them: the blocks and the units of the guide, a home directory, a service, a shell, what stands in for a model |
| `inimd/tests/guide.rs` | changed | row `sf20_the_units` |
| `inimd/tests/real_net.rs` | changed | step RN15 |
| `inim-mcp/tests/client/mod.rs` | changed | a call that survives the end of the server |
| `ci/p4-stand.sh` | changed | part `agent` |
| `ci/wp6-audit.py` | changed | the rules for the programs, one line for all rules (UA8), more to its selftest |
| `ci/p4-evidence.sh` | changed | check P20 |
| `.github/workflows/build-core.yml`, `real-net.yml` | changed | the part's job; the two programs are built for RN15 |

### Traps

- **Nobody can ask `inimd` for its pid:** only the owner is told, and the owner's
  token is not used. All processes are looked up below the test's own, past their
  tracers, and that `inimd` is there is read in its log.
- **A program that is killed leaves `inim agent` behind** for as long as its last
  call lasts, up to a minute. It does no harm: its connection is one of eight, and
  what it asked for is asked again under the same key.
- **systemd stops all processes of a unit at once** if it is not told otherwise:
  the router would be gone before `inimd` has closed its Destinations. Hence
  `KillMode=mixed`.
- **A tracer that runs as root cannot be killed from the test**, only what it
  follows. So nothing waits for a tracer without end, also when a row has failed.
- **Two routers that start at the same moment** at the same address: a floodfill
  takes one new connection from an address at a time. In the last failure of UA5
  both do; the limit of the row allows for it.
- The `state` of a text says whether it left. Whether it is there says the
  `delivery` of its recipient.

## 15. P6.7 — design

Three things that ADR-015 had put off, in one patch, since each patch takes the
queue for more than an hour: events over MCP (§16 there), the texts that others of
this profile write (§10), a right to transit (§4). No migration, no new method,
nothing in the node.

### Files

| File | New or changed | Holds |
|---|---|---|
| `inim-mcp/src/events.rs` | new | the extension: what there is to subscribe to, places, poll, streams, the bell |
| `inim-mcp/src/server.rs` | changed | `server/discover` names the extension; methods the library does not know go to `events.rs`; how a wait is ended is one function for both |
| `inim-ipc/src/agents.rs` | changed | `told`: who may be told of which event, a table as `need` is one for methods; `TransitConfigure`, `asks_unless_said`, `is_the_owners`; `ask` may be left out |
| `inim-ipc/src/schema.rs`, `api.rs` | changed | the same in `describe` and `docs/api`; `given`, `fields` for `events.rs`; what an agent is told of transit |
| `inim-ipc/src/program.rs` | changed | one more connection of the same program |
| `inim-core/src/agents.rs` | changed | how often transit was changed without a question, in `settings` |
| `inimd/src/events.rs` | changed | which events tell an agent of a text of its own |
| `inimd/src/agent_gate.rs`, `approvals.rs`, `agents.rs` | changed | transit in the gate: checked, counted, asked about; which rights do not come together |
| `inimd/src/transit.rs` | changed | keeping a setting and waiting for the router are two functions: the node's thread does the first and must not do the second |
| `inim-cli/src/agents.rs`, `approvals.rs`, `transit.rs` | changed | `--transit-without-asking`, what a yes gives away |
| `inim-mcp/tests/events.rs`, `tests/fake/mod.rs` | new | rows ME1 … ME14 that need no `inimd` |
| `inimd/src/approvals/tests/transit.rs` | new | rows TC2 … TC4 |

### The steps of a stream

1. The request is checked for form, and takes one of 16 places.
2. The bell is there before anything is read: it rings for whatever comes after
   that. It is made with the first stream and ends with the last, and its
   connection with it.
3. The rights are looked at (`info`), then the log is read from the cursor, or its
   end asked for. While there is no `inimd` that is tried for five seconds.
4. `active`, with the place and whether something is missing before it.
5. Then: read a page, tell of what was asked for, wait for the bell. Nothing to say
   for the time agreed: `heartbeat`, with the place that has been read to; every
   30 s the rights are looked at once more.

### Limits

| | |
|---|---|
| streams of one `inim-mcp` | 16 |
| connections | one for all streams, beside that of the calls and up to four of waits: seven of the token's eight at most |
| the bell | rings again after 250 ms for each stream and 250 ms more: four calls a second, whatever happens |
| heartbeat | 30 s unless asked otherwise, 5 s … 5 min |
| events in the answer to a poll | 100 unless asked otherwise, at most 500; four pages of the log are read for one answer |
| when to poll again | 10 s: a poll is two calls |

### Traps

- **The library knows the extension only as "another method".** What it does with a
  request that was given up (no answer goes out) holds for those too.
- **A connection that is only kept is not at rest for `inimd`.** The first version
  left the one of the bell open after the last stream; row ME9 found it.
- **A ring can be missed only if the stream looks away before it reads.** So the
  mark is taken before the reading, never after it.
- **A page that is too old, dropped or from another log is the beginning too**: a
  stream says `active` once for that, and once more for each `resync` in what it
  reads on from there.
- **On the node's thread nothing waits for a router.** The setting is kept there, in
  the turn of the calls, and the answer is made outside when the router has said it
  has it, or has not in 4 s. After a yes nobody waits for that: `transit.get` says it.
- **`transit.set` is no method of the node** and goes through the gate all the same,
  because what waits, is audited and runs after a yes is there.

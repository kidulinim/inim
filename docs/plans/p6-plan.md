# Phase 6 plan — Agent API, rights, approvals, MCP

**Status:** plan (Phase 6 author, 2026-12-24), for review by the first and
the second expert. Spec v0.12 §13 Phase 6, §10.2 … §10.5, §11, §15.1, §15.3.
The decisions and their reasons: [ADR-015](../adr/ADR-015-agent-api.md).
Criteria go into [`p6-test-matrix.md`](p6-test-matrix.md) before each patch's
first CI run (P6.1's are there); results into `p6-results.md`.

Phase 4 gave `inimd` the methods of the node; the CLI uses them with the
owner's token. Phase 6 opens the same methods to programs and AI agents, each
with rights of its own, so that an agent can go from an invitation to a
conversation without a human (AC-MVP-09) and cannot do what it was not given.

## 1. Decisions of 2026-12-24 (owner)

| # | Decision |
|---|---|
| S1 | Phase 6 is a third lane of work and starts **before the end of Phases 4 and 5**. Its patches touch neither the fork nor the transport crates nor `inim-node`, `inim-wire`, `inim-mls`; the row that needs two real routers closes on the stand in patch P6.6. |

## 2. What the research found (2026-12-24, on `a624338`)

"Measured": a test of its own on the simulated network, through the very jobs
of `node_api.rs`, or a trial program; "read": in the source named.

| # | Finding | How | Handled in |
|---|---|---|---|
| R-1 | The owner token is readable by every program of the owner's user, and an agent with a shell is one. The uid of the peer does not tell an agent from the owner: a rootless container shows the owner's | measured; Claude Code's documentation | ADR §1, §2 |
| R-2 | A socket file mounted into a container is dead after `inimd` restarts, its directory is not | measured | ADR §2 |
| R-3 | A token cannot be checked while the profile is locked: rights lie in the database | read: `core.rs` | ADR §6 |
| R-4 | `wait_events` is no activity, but **every call of a node method is, and it holds the idle lock off while it runs** (`node_call`, `Serving`): an agent that asks for messages every minute would keep a person's profile open for good | read: `server.rs` | ADR §6 |
| R-5 | `info` shows paths, sockets and counters, events show npubs and ids of everything | read: `server.rs`, `node_api.rs` | ADR §4, §5 |
| R-6 | Refusals tell whether an npub is a contact or blocked | measured | ADR §5 |
| R-7 | **A contact removed and added again has two 1:1 conversations.** By npub, `send_message` and `messages.list` answer `ambiguous_conversation` from then on, at both ends, **for the owner too** | measured, both ways of coming back (both had removed each other; one asks again) | ADR §4; §5 below |
| R-8 | **The former conversation still carries texts both ways** when both devices kept it. Spec §6.5 and ADR-005 (patch D10, note 5) say that it is only read from then on | measured | ADR §4; §5 below |
| R-9 | Two equal texts in one second are one message | measured: 1 of 2 arrives; with a random tag 2 of 2 | ADR §11 |
| R-10 | An event is lost when `inimd` dies between storing a message and handing the event out | measured: message there, event never | ADR §10 |
| R-11 | The approval queue exists in part (`requests.*`, `offers.*`) and is the node's | read | ADR §9 |
| R-12 | The audit has only the core's own actions, no actor but the owner, and no end | read: `audit.rs` | ADR §8 |
| R-13 | Agents could take all 32 connections and shut the owner out; a connection that never says `hello` stays for good | read: `server.rs` | ADR §7 |
| R-14 | `messages.list` reads the whole conversation from the database and then drops all but the last page; the node's thread waits for it | read: `node_api.rs`, `db.rs` | ADR §7; P6.4 |
| R-15 | INIM's error numbers collide with MCP's; `rmcp` passes them on unchanged | measured; MCP 2026-07-28 | ADR §8, §13 |
| R-16 | `rmcp` 3.17.0 without its HTTP part: 26 packages more, none of them HTTP or TLS; Rust 1.90; old and new clients | measured | ADR §13 |

## 3. Patches

| Patch | What | Needs | Register rows |
|---|---|---|---|
| **P6.1 access** (first with code) | tokens, rights, agent socket, limits, audit, error numbers, `inim agents` | the review of ADR-015 §1 … §8 and of the criteria | AC-P6-D05, D07; the denial part of AC-T-25 |
| **P6.2a one text, once** | `idempotency_key`, the random tag | P6.1 | AC-P6-D04; its part of AC-T-25 |
| **P6.2b events that last** | the event log in the database, cursors over restarts, `resync` | P6.1; the event rows of the second expert (§5) | AC-P6-D03 |
| **P6.3 approvals** | `approvals.*`, rights in the form *ask*, `auto_accept` for agents, scope *own*, `identity.export` | P6.1, P6.2b | AC-P6-D06, AC-T-25 |
| **P6.4 schema and freeze** | JSON Schema in the repository and in `describe`, API version 1 frozen, `inim agent` over stdio, `docs/agent-guide.md`, a page of messages after a cursor, fuzzing of requests (§15.2) | P6.3; Phase 5's last delivery states (P5.5) | AC-P6-D01, D02, D08 |
| **P6.5 MCP** | crate `inim-mcp` | P6.4 | AC-P6-D09, AC-T-26 |
| **P6.6 unattended** | an agent alone from invitation to conversation, over two real routers | P6.5, the stand (first expert), P5.6 | AC-MVP-09 |

The order is the first expert's, with P6.2 in two parts: sending once and only
once needs nobody and does not wait for the agreement on events. P6.2a and
P6.2b may come in one patch if the agreement is there in time. A patch that
changes this list says so here.

## 4. P6.1 — design

### Files

| File | New or changed | Holds |
|---|---|---|
| `inim-core/migrations/00NN_agents.sql` | new | the tables below; the number is the next free one when the patch lands |
| `inim-core/src/agents.rs` | new | tokens and rights in the database: make, check, list, grant, revoke, renew |
| `inim-core/src/audit.rs` | changed | actor, a row begun and completed, the last 10 000 per agent |
| `inim-core/src/core.rs` | changed | the ways to both that do not count as activity |
| `inim-ipc/src/agents.rs` | new | parameters, capabilities, token file of an agent |
| `inim-ipc/src/lib.rs` | changed | the capability of every method in the method table (`m()` makes an entry the owner's), `agents.*`, `permission_denied` with `needs`, the numbers |
| `inimd/src/agents.rs` | new | live rights, connections, limits, the steps of a call |
| `inimd/src/agent_gate.rs` | new | scope check on the node's thread; answers and events cut to the scope |
| `inimd/src/agent_socket.rs` | new | the rules for the path, the socket |
| `inimd/src/server.rs`, `main.rs` | changed | who a connection is; time until `hello`; the options |
| `inimd/src/node_host.rs` | changed | the event log hands events out through a filter |
| `inimd/src/node_api.rs` | two words, one function | `resolve` and `groups_with` visible in the crate; `resolve` takes the present conversation (§5) |
| `inim-cli/src/main.rs`, `src/agents.rs` | changed, new | `inim agents …`, `--token-file`, `--socket`, `inim daemon start --agent-socket` |
| the specification §10.2, §10.3 | changed | the agent socket, the commands, the capability `search` |

No new dependency: `sha2`, `getrandom` and `hex` are there. `inimd` gets
`inim-node` with the feature `sim` for its tests only, as `inim-transport` has
it; the shipped binary is built without it (checked with `cargo tree`).

### Tables

```sql
CREATE TABLE agent_tokens (
    id             BLOB    PRIMARY KEY CHECK (length(id) = 8),
    name           TEXT    NOT NULL,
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

-- Which invitation, request on an invitation or search an agent made.
CREATE TABLE agent_made (
    kind   TEXT    NOT NULL CHECK (kind IN ('invite', 'request', 'search')),
    id     BLOB    NOT NULL CHECK (length(id) = 16),
    agent  BLOB    NOT NULL REFERENCES agent_tokens (id) ON DELETE CASCADE,
    at     INTEGER NOT NULL,
    PRIMARY KEY (kind, id)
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
hold back a program that can read this user's files (ADR §1, T3).

### The steps of an agent's call

1. Unknown method: `method_not_found`. A method of the owner:
   `permission_denied`, locked or not.
2. Profile locked: `locked`.
3. Token ended or revoked: `unauthorized`, connection closed.
4. Calls and node time used up: `rate_limited`.
5. Capability missing: `permission_denied`.
6. For a changing call the audit row, begun.
7. On the node's thread, in one job: find the conversation, check the scope,
   for a text count it, run the method's own job, cut the answer to the scope.
8. Complete the audit row, answer.

### Traps

- `Core::storage()` counts as activity and `node_call` holds the idle lock
  off: an agent's call goes past both.
- The node's thread may take the core's lock for a moment (step 7); nobody may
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

## 5. What is needed from the others

| To | What | For | Without it |
|---|---|---|---|
| second expert | **consent:** of two 1:1 conversations with a contact `resolve` in `node_api.rs` takes the one that is not in `group_before` (`Db::groups_before`). Measured: that leaves exactly one, the same at both ends, whether the contact came back by an invitation or through the box, also when it left and came back twice. I write it | P6.1 | R-7 stays for the owner; agents get it from their own check |
| second expert | **decision:** is the former conversation only read, as the specification says (then the node refuses to send there), or is the text to be changed (R-8)? | — | an agent's `send` is kept away from it in any case |
| second expert | the conversation in `MessageInvalidated` and `MessageRestored` | any time | hidden from agents that may read single conversations only |
| second expert | **event rows in the node's transactions** (ADR §10): a function in `NodeOptions` that makes the row, five events in the transaction of their row, the others after it | P6.2b | the second choice of ADR §10, deliveries without a guarantee |
| second expert | that `send_app_event` with the very same event changes nothing stays a promise (row DL12) | P6.2a | — |
| second expert | messages of a conversation after a place, at most so many, from the database | P6.4 | R-14 |
| first expert | row AG18 runs a program as another user: `sudo -n setpriv` and `python3` in job `core`; both are on the runner today | P6.1 | — |
| first expert | `inim-mcp` in the list of job `msrv` | P6.5 | — |
| first expert | the stand | P6.6 | — |
| the next close-out | the register's line "Phase 6 and later … the gate of the phase before" with S1 | — | — |

## 6. Risks

| Risk | Handling |
|---|---|
| An agent with a shell is connected the easy way (way A), and its owner believes that rights hold it back | nowhere is way A called safe for it: `agents create`, the guide and the MCP server say what holds and what does not |
| A method or an event that comes later is open to agents by oversight | closed unless somebody opens it; row AG4 goes through all methods |
| Phase 5 changes events and delivery states while Phase 6 builds on them | unknown types are hidden; the freeze comes after P5.5 |
| An agent keeps the node's thread busy | time on that thread is limited per token |
| MCP or `rmcp` moves on | a thin crate, an exact version, an API that is not made after MCP |
| P6.1 is large | one patch, because each half without the other gives no protection; its parts are in files of their own |

## 7. CI

Every row of P6.1 runs in job `core`. `core-evidence.sh`: the test names in
C1, `MIN_TESTS` raised, and a new check that the line `AG18 another user: ok`
is there, so that this row is never skipped in silence. Job `msrv` builds
`inim-core`, `inim-ipc` and `inim-cli` as before. The stand is not touched
before P6.6.

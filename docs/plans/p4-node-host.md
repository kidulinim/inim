# Phase 4 WP5b — the node and the transport inside `inimd`

Spec §3 (one owner core per profile; clients never open the database),
§9.3 (unlock modes, idle lock), §9.4 (the owner daemon), §10.2 (CLI),
§10.3 (Agent API: names, typed outcomes, events, untrusted texts), §10.5
(agent safety rules); ADR-025 (the sans-IO contract between node and
transport). Code: `crates/inimd/src/node_host.rs`, `crates/inimd/src/node_api.rs`,
`crates/inim-ipc/src/node.rs`, `crates/inim-cli/src/main.rs`; small additions
to `crates/inim-core`. Criteria: [p4-test-matrix.md](p4-test-matrix.md),
WP5 patch 5b. Builds on 5a ([p4-router.md](p4-router.md)); WP6 runs the
whole path end to end.

## 1. What 5b adds and what it leaves

`inimd` runs the profile's `inim-node` and `inim-transport` and serves their
methods to the CLI (and later the Agent API and MCP, which are clients of
the same socket). The node and the transport are WP3/WP4's, unchanged:
5b is their host.

| In 5b | Later |
|---|---|
| the node and the transport in `inimd`, started and stopped with the profile's state | — |
| a router `inimd` runs (`--router`, 5a) or one it is attached to (`--router-i2cp`, `--router-control`) | Android's service host (Phase 5/7) |
| the methods of plan §4 and spec §10.2: invitations, requests, links, block, contacts, revoke, send, messages, events, SAS, transport offers | idempotency keys, capabilities per agent token, approvals, durable event cursors, JSON Schema in `describe`, the frozen API reference (Phase 6, AC-P6-D01 … D09) |
| `inim` commands for each method | group commands, profile commands (later phases) |
| an event log with long-poll (`wait_events`), in memory | events that outlive `inimd`, in the profile's database (Phase 6 patch P6.2b) |
| revoking a one-time invitation: `invite.revoke`, `inim invite revoke` (patch 5c, over WP4 D3's `revoke_invitation`) | — |
| discovery by npub: `search.*`, `box.*` and the commands `inim search`, `inim box` (WP3 patch 7, over the node's methods of WP4 patch D10.1; [p4-box-transport.md](p4-box-transport.md)). `requests.list` shows `by_npub`, `again` and `expires_at` | the question at the first start of a person's app (Phase 7) |

## 2. Where the node runs

One thread (`inim-node`) owns the `Node`. SQLCipher and the engine are
synchronous, so their work never runs on the async workers (the same rule as
the core's, `server.rs`). The thread's loop is ADR-025's driver, the same as
the stand tests' (`stand_support::Profile`):

1. hand the node's actions to the transport (`take_actions` → `apply`,
   `take_netdb_actions` → `apply_netdb`) and wake who waits for its events
   (`take_numbered_events`): the node has written them down itself;
2. wait for the first of: an owner request, a transport event, the node's
   next wake time (`next_wake`);
3. run it (`call`, `on_transport_event`, `on_netdb_event`, `on_tick` when
   due), then every
   transport event already waiting, then the timer if it is due; back to 1.

A request runs between two steps, never in the middle of one. A failed step
is logged (`step_errors` in `info.node`) and the node goes on; a crash
(`NodeError::Crashed`) or a panic stops it (`failed`), and the next node
request starts it again. The transport is the WP3 one: one task per
Destination, each with its own I2CP and control connection, reconnecting by
itself — so the node can start before the router is ready.

`info.node`: `state` (`stopped`, `starting`, `running`, `failed`;
`not_configured` without a router), `detail`, `npub`, `started_at`,
`starts`, `step_errors`, the node's counters (5c; counts only), `router` (`supervised` or `attached`), the socket
paths, the names of the session options, the event log's `run` and last id,
and the transport's counters (counts only; read live since WP3 patch 7,
before it as of the node's last wake). Both sets of counters are the
current run of the node's: a start clears them. Since Phase 5 patch 3 also
`ways`, one entry for each contact that was sent something, in memory only,
gone with the node when the profile is locked: `npub`; `answers`, how many
round trips were measured; `half_ms` and `most_ms`, what half and 95 of 100 of
the last 256 took at most (the contact may hold an answer back for 200 ms),
`longest_ms` of all; `sent`, the datagrams with messages that left while it was
there; `again`, how many of these were a further copy; `lost`, those of them
whose first copy, or its answer, did not arrive; `asked`, what left while it
was away. `inim info` prints `ways` only with `--format json`.

## 3. When it runs

The node runs while the profile is **unlocked and has an identity**, and
only when `inimd` has a router.

| Event | Node |
|---|---|
| `inimd` starts unlocked (key-file mode, `--unlock-fd`) with an identity | starts |
| `unlock`, `generate_identity`, `import_identity` succeed | starts |
| a node method while it is stopped or failed (profile unlocked, identity there) | starts, then the method runs |
| `lock`, idle lock | **stops first**, then the core locks |
| `shutdown`, SIGTERM, SIGINT | stops first, then the router (5a), then the core locks |

Stopping drops the transport (each Destination's task closes its session)
and the node (its databases close, its keys are zeroized). Starting and
stopping happen under one lock (`life`) together with the core change, so a
node can never start after the profile locked: a start reads the keys from
the core under that lock, and a lock stops the node under it.

The idle lock counts owner requests as activity, a node method from its
start to its answer: while one is being served the profile does not lock, and
the lock timeout runs from the answer (`Core::touch`; row NU9). The first
request after an unlock waits while the node opens, and on a slow machine
that takes longer than a short lock timeout. A request that hangs holds the
lock off for 10 minutes at most. `wait_events` is not activity — an agent
that only follows events does not keep the profile unlocked.

## 4. Keys and files

The node opens with the profile root key and the account's Nostr secret
key (`Core::node_keys`). The core now keeps the root key with the open
database while unlocked (it dropped it after unlock before) and zeroizes it
at lock: the node may need it again (a restart after a failure) without a new
unlock, and "unlocked" already means the database key is in memory. The keys
reach the node thread once per start, inside `NodeOptions`, and are zeroized
there after `Node::open`.

`inimd` now links the MDK engine (through `inim-node`): by spec §4 its Rust
version is the MDK tag's (1.97, as `inim-node`); job `msrv` keeps building
the engine-free crates — `inim-core`, `inim-ipc` and `inim-cli` among them —
on 1.90, and job `core` builds `inimd`.

Files: `inim.db` (the core's and the node's tables, the same database and key
as Phase 3), `engine.db` (new: the engine's SQLCipher database, key derived
from the root with the engine label, §9.3). Two connections of one process
share `inim.db`; `busy_timeout` (5 s) is now set on every connection so a
write never fails with `SQLITE_BUSY` while the other writes.

## 5. The router

| Flags | Transport sockets | Session options |
|---|---|---|
| `--router PATH` (5a) | `<profile>/router/i2cp.sock`, `router/ctl.sock` | only with `--test-net` |
| `--router-i2cp PATH --router-control PATH` | the given paths (absolute; the INIM fork's router run by someone else: stands, development) | only with `--test-net N` |
| neither | no node: node methods answer `no_router` | — |

`--session-option KEY=VALUE` (repeatable) adds I2CP options to every session
— the stands' tunnel lengths and explicit peers. It is refused without
`--test-net` (no such options on the I2P network), for keys outside
`[A-Za-z0-9._-]`, for `inim.*` and `i2cp.*` (INIM's own), for empty values or
values with spaces or control characters, and twice the same key.
`--lane-keys N` (1 … 78), also with `--test-net` only: how many contacts a
lane takes before the node opens another one. With an
attached router, `--test-net` only says the router is on a test network.

## 6. The methods

Names after spec §10.2/§10.3; parameters in `crates/inim-ipc/src/node.rs`;
every one listed by `describe`. Ids are hex (invitations, links and requests
16 bytes, groups as stored), keys are `npub1…`; hex npubs are refused.

| Method | Does | Answer |
|---|---|---|
| `invite.create` {ttl_s=600, auto_accept=false, name} | a one-time invitation | id, `inim://i/…` URI, expires_at, auto_accept, state |
| `invite.list` | my invitations (not those inside my searches: `search.list`) | id, state, auto_accept, expires_at, consumed_by, settled_at |
| `invite.preview` {uri} | reads an invitation | inviter, id, link, expires_at, auto_accept, name (untrusted) |
| `invite.accept` {uri, name, note} | sends the enrollment request | id, inviter, link, state |
| `invite.state` {id} / `enrollment.state` {id, inviter} | states | state |
| `invite.revoke` {id} (5c) | revokes an outstanding one of mine (WP4 D3) | id, state `revoked`; `refused` `not_outstanding` / `unknown_invitation` |
| `enrollment.sas` {npub} | six digits to compare by voice | sas |
| `requests.list` | waiting requests (ask invitations, link queues, my box), one per person | id, link, npub, name and note (untrusted), received_at, by_npub, again (a contact asks to be added again: a yes ends its old access), expires_at |
| `requests.accept` {id, npub} / `requests.reject` {id, npub, block} | decide | state (`accepted`, `rejected`), blocked |
| `link.create` {ttl_s, name} / `link.list` / `link.revoke` {id} | public links | id, URI, state, expires_at, waiting |
| `search.start` {npub, ttl_s, name, note} | looks for a person by npub: my request goes into that person's box, for 30 days (at most 365) | id, npub, state, created_at, expires_at; or state `accepted` without an id: that person had asked me already |
| `search.list` / `search.now` {id} / `search.withdraw` {id} | the people I look for; out again at once, both being online; the end of it | as `search.start`; states `placing`, `kept`, `today_only`, `blocked`, `found`, `expired`, `withdrawn` |
| `box.reading` {reading} | reads or sets whether my own box is read by itself: `off` (at first), `daily`, `hourly` | reading, read_at |
| `box.screen` {shown} / `box.npub_copied` | my npub or my requests are on the screen, or I copied my npub: the box is read more often for a while | reading, read_at |
| `blocklist.add` / `.remove` {npub}, `blocklist.list` | block (a contact is revoked too) | blocked, revoked, revocation |
| `contacts.list` | contacts | npub, lane, petname, name (untrusted), automated, bootstrap, conversation (the one the npub names, or null), former (those from before the contact was added again: only read), conversations (all groups of just the two) |
| `contacts.rename` {npub, petname} | local petname (1 … 64 characters, no control characters) | petname |
| `contacts.revoke` {npub} / `contacts.revocation` {npub} | revoke; its typed result (§7.9 B.7) | revocation: state, applied, sessions_closed, router_confirmed, pending |
| `send_message` {to, text, idempotency_key} | to an npub (the contact's conversation as the node keeps it: not one from before it was last added, nor another group of just the two, ADR-015 §4) or a group id; with a key the same call again sends nothing for seven days (ADR-015 §11) | app_event_id, group, state `queued`, repeated `false`, delivery; again: the same id, repeated `true`, the present state (`queued`, `sent`, `received`, `delivered`, `failed`, `withdrawn`) and delivery (npub, state, reason, at) |
| `messages.withdraw` {conv, app_event_id} | takes back a text of mine: it goes to nobody any more (ADR-021 item 12) | app_event_id, group, state as in `send_message` (one that had failed stays `failed`), gone (nobody has it, and nobody will), maybe, has (npubs) |
| `messages.list` {conv, limit=50, service} | the last messages, oldest first; never consumed; `service: false` leaves out what INIM's nodes write each other (kind 30078) | app_event_id, author, direction, kind, created_at, state, text, untrusted (incoming) |
| `wait_events` {since, run, timeout_ms ≤ 60 000, limit; or last} | events after `since`; long-poll. `last` instead: the last so many (0 … 1000), at once ([Events](#events)) | run, reset, gap, events, next |
| `offers.policy` {policy} / `offers.list` / `offers.accept` / `offers.refuse` {npub} | transport offers (C2) | policy, npub, state |

Errors keep the core's codes (`locked`, `not_initialized`, `no_identity`,
`invalid_params` …) and add `no_router`, `refused` (with the node's reason in
`data.reason`, e.g. `invitation_lifetime`, `own_npub`, `no_such_offer`,
`no_open_search`, `conversation_closed`: the contact was added again, and
this was its conversation before),
`not_found`, `no_conversation`, `ambiguous_conversation`, `node_failed`,
`access_revoked`, `engine`, `idempotency_conflict`.

What leaves `inimd`: npubs, ids, states, lane numbers, times and the texts
people wrote — others' marked `untrusted: true` (§10.3, §10.5). Never a
database row (rows hold keys and credentials). The CLI prints others' texts
with control and bidirectional-override characters escaped.

`auto_accept` is per invitation and off by default (§10.5). The owner token
is the only token in Phase 4; since Phase 6 patch P6.1 programs have tokens
with rights of their own ([ADR-015](../adr/ADR-015-agent-api.md)). The
transport-offer policy stays at the node's
default `ask` (agents' default `auto` is Phase 8, spec line 412).

### Events

Each event has a number `id`, `at` (unix ms) and `type` — the node's
(`enrollment.established`, `message`, `revocation.changed`, … one name per
`NodeEvent` variant; a new variant does not compile until it is named) and the
host's (`node.started`, `node.stopped` with its reason, `node.failed`,
`resync`). What an event is about names its own id `invitation_id`,
`search_id` or `link_id` (until Phase 6 patch P6.1 the number `id` was written
over it).

Until Phase 6 patch P6.2b the last 10 000 lay in memory, and the numbers began
again with each `inimd`. Now they lie in the profile's database, and the
numbers grow for its life ([ADR-015](../adr/ADR-015-agent-api.md) §10): the
node writes its events with what they report, the host its own on the node's
thread or when that has ended. A program goes on with `run` and `next` of its
last answer, whatever happened in between. Three things tell it to read the
lists again: `reset` (its place was in another log; the answer begins with the
first event), `gap` (events after its place are gone: 30 days are kept, and no
more than 100 000), and the event `resync` (something may have changed that no
event tells of: `inimd` was killed, a step of the node failed, an event could
not be written). It begins with `last: 0`, which says where the log ends.

While the profile is locked its database is closed. The owner's program that
has heard everything gets `node.stopped`, then nothing until the node starts;
one that is behind, and every agent, hears `locked`.

The events of messages (`message`, `message.delivery`, `message.invalidated`,
`message.restored`, `message.not_delivered`) name `group` and `app_event_id`;
INIM's own payloads (cards, keys, profiles) are no `message`.

## 7. CLI

`inim invite create [--ttl 10m] [--auto-accept] [--name N] | list | preview URI |
accept URI [--name N] [--note T] | revoke ID (5c) | status ID [--inviter NPUB]`,
`inim requests list | accept ID NPUB | reject ID NPUB | block ID NPUB`,
`inim link create [--ttl …] [--name N] | list | revoke ID`,
`inim search start NPUB [--ttl 30d] [--name N] [--note T] | list | now ID |
withdraw ID`, `inim box reading [off|daily|hourly] | watch [--stop]`,
`inim contacts list | rename NPUB PETNAME | revoke NPUB | revocation NPUB |
sas NPUB | block NPUB | unblock NPUB | blocked`,
`inim send --to NPUB|GROUP (--text T | --stdin)`, `inim messages CONV [--limit N]`,
`inim events [--last N | --since N [--run ID]] [--wait SECONDS] [--follow]`,
`inim offers policy [auto|ask|never] | list | accept NPUB | refuse NPUB`;
`--format json` for all. `inim daemon start` passes `--router-i2cp`,
`--router-control` and `--agent-socket` on.
`inim agents` and `inim --token-file`: [p6-plan.md](p6-plan.md) §4.

## 8. Finding: a text to a node that has just started again waits for the other router

A node that stops and starts again (lock and unlock, an `inimd` restart)
opens its lane Destination again with no ECIES state. The other router keeps
its session with that Destination and replaces it only when a New Session
comes after the old session is 120 s old (i2pd
`ECIESX25519_RESTART_TIMEOUT`, `GarlicDestination::AddECIESx25519Session`:
"session … already exists"), or restarts it itself when it sends after 90 s
without receiving on it (`ECIESX25519_INACTIVITY_TIMEOUT`). Until then the
reopened side cannot decrypt what it is sent ("Flags/static section AEAD
verification failed"), while its own texts get through (each comes as a New
Session). The node's retries are 3 s × 2ⁿ⁻¹ ± 20 % apart, so a text sent
around the restart arrives at the first retry after the session was replaced:
measured on the local stand 288 s and 138 s after an unlock, 200 s and 293 s
after a restart, and once more than 300 s after a restart. Rows NE3 and NE4 allow 600 s. Nothing in
5b changes this; whether the node or the fork should shorten it (a retry when
the peer is heard again after a restart, or the fork taking a New Session
from a key whose session it cannot use) is for WP4 and the fork (L1) to weigh,
with WP6 (b)'s measurements on the real network.

**Shortened by WP4 patch D3 (`HELLO`), checked by patch 5c.** The two experts
chose the node: a lane that opened (a start, an unlock, an E5 down) sends
each contact placed in it a `HELLO` after its first E3; the contact's node
hands A6 and A5 for that lane (fork patch 0001 ends its router's stale
session) and sends every waiting frame at once (ADR-005 "Implementation
notes (patch D3)"; owner decision 2026-12-21 on what it tells contacts).
Rows NE6 and NE7 (patch 5c) require the text within 60 s of the first E3 of
the lane after an unlock and after a restart, and that E3 within 180 s; NE3
and NE4 keep 600 s. What is left of the wait is the router's publication
(10 … 47 s from the unlock to the E3 on the two experts' stands, most of it
tunnels, i2pd's 20 s between two publications and its read-back); WP6
measures it on the real network.

## 9. Verification

Rows NU1 … NU7 in job `core` (no router: `inimd` is attached to socket paths
where nothing listens, so everything up to the network runs), rows NE1 … NE5
on a stand of their own in job `p4-stand` (two `inimd` attached to the
stand's routers `srv` and `cli`). See the matrix.

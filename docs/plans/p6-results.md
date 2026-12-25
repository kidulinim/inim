# Phase 6 — results

Criteria: [p6-test-matrix.md](p6-test-matrix.md). Plan:
[p6-plan.md](p6-plan.md) (what the research found: §2). Decisions:
[ADR-015](../adr/ADR-015-agent-api.md).

## P6.1 — access: tokens, rights, agent socket, limits, audit

**Status: complete.** Implemented 2026-12-25 on `47a629b` (WP4 patch D10.2,
after P5.2); CI run of record
[51695187946](https://github.com/kidulinim/inim/actions/runs/51695187946)
on `96ff569`: `core` (C1–C9 ok, 425 tests, AG1 … AG23 ok) and `p4-stand` (P1–P16
ok). It closes AC-P6-D05 and AC-P6-D07.

### What a program can do now

The owner gives it a token with rights of its own (`inim agents create`), for
one conversation or for all, until a time; it uses the methods it was given,
at the owner's socket or, under another user or in a container, at the agent
socket, and `inim --token-file` is such a program. Nothing that was not given
is open to it, and the audit log has a row for whatever it changed.

| Part | Change |
|---|---|
| `inim-core` | migration `0013_agents.sql`; `agents.rs`: tokens and rights; `audit.rs`: actors, a row before the action, the last 10 000 of an agent |
| `inim-ipc` | who may call which method, `agents.*`, `permission_denied`, INIM's error numbers from −31000 on |
| `inimd` | `agents.rs`, `agent_gate.rs`, `agent_socket.rs`; two sockets and two kinds of callers in `server.rs`; the event log hands out through a filter; the memory closed |
| `inimd`, `node_api.rs` (second expert's consent) | an npub names the present conversation; `service` in `messages.list`; events keep the id of what they are about |
| `inim-cli` | `inim agents …`, `--token-file`, `--socket` |

For the owner four things change. A contact that was removed and added again
is reachable by npub once more, at both ends. Events say which invitation or
search they are about. The audit log has the owner's invitations, requests,
links, searches, removals and offers, too. INIM's errors have other numbers;
their names are what they were.

### Findings while building it

1. **Events had lost the id of what they are about** since Phase 4 patch 5b:
   the log writes its number into the field `id`. Found when the filter for an
   agent's own invitations saw none. They are `invitation_id` and `search_id`
   now, and the log refuses an event with an `id` of its own (debug builds).
2. **An agent could have taken over what is another's.** `invite.accept` with
   an invitation somebody has used already answers with that request, and
   `search.start` ends an open search for the same person and begins a new one.
   Both are refused now, and a request to a public link that is asked again is
   whose it was last.
3. **A page of messages could have been empty for an agent.** With the inner
   messages of INIM cut from the answer, `limit` 1 gave none when the last one
   was a profile. They are left out before the page is cut.
4. **A connection that never reads its answers outlived its token:** `inimd`
   waited in the write. It has one second after the token was revoked.
5. **A second `inimd` with the same agent socket** would have ended with
   status 1 ("somebody answers on it") instead of 3 (profile owned, row D2).
   It is 3.
6. **Whoever may connect to the agent socket could have filled the disk with
   lines of the log.** Nothing above level `debug` is written there now.
7. **A directory made under umask 002** is writable for its group and is
   refused as the directory of the agent socket; the message says `chmod go-w`.

### Measured (debug build, two cores)

| What | |
|---|---|
| calls of row AG4: 52 methods, 10 tokens | 520, each as the table says |
| the profile locks with two busy agents, `lock_timeout_s` 5 | 5.2 … 5.4 s after the owner's last call |
| a connection that says nothing ends | after 10.0 s |
| the new tests | 40 of 425; those of agents as root and as a user with `sudo`, as on the runner |
| the stand's rows through `inimd`, RD1 … RD9 and NE1 … NE9, locally with the fork's router | PASS |

### Broken on purpose

Each of the 38 faults of the matrix in a copy of the tree, one at a time: **with
the tests as delivered the row named failed every time.** Two of the rows were
made better by it:

- M31 (an event without the id of what it is about) passed AG9 at first: the
  test asked the event itself whose it was. It now names the events each agent
  has to be shown.
- With M19, M20, M23 and M35 AG17 did not fail but hung: a daemon that ought to
  have refused its options had started. It now gives one 20 s.

### What it does not do yet

- The former conversation takes the owner's texts when it is named by its
  group id, until the node refuses them (second expert, after P5.2). An
  agent's are refused.
- `message.invalidated` and `message.restored` are shown only to an agent that
  may read all, until they name their conversation (the same patch).
- `agents.list` calls a right `former` only while the node runs.
- The limits are by number, not by size (P6.4).

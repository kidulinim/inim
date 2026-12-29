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
  agent's are refused. *P5.2b: refused to everybody.*
- `message.invalidated` and `message.restored` are shown only to an agent that
  may read all, until they name their conversation (the same patch). *P5.2b:
  they do.*
- `agents.list` calls a right `former` only while the node runs.
- The limits are by number, not by size (P6.4).

## P6.2a — a text once and only once, a text taken back

**Status:** **complete** 2026-12-26, on Phase 4 WP6 (`99a5009`), which stands on
P5.2b; CI run of record [51812659886](https://github.com/kidulinim/inim/actions/runs/51812659886)
on `a5f3fb6`, which contains it. It closes AC-P6-D04; its part of AC-T-25
("idempotent send") passes with it.

### What a program can do now

It sends a text with a key of its own. When no answer comes, because the
connection broke or `inimd` was killed, it makes the same call again and learns
which message there is and where it stands; nothing is sent twice, and nothing
is lost. So it can also ask what became of a text without looking through the
conversation. It takes back a text it wrote (`messages.withdraw`) and hears
who has it, who may have it, or that nobody ever will.

For the owner: `inim send` uses a key for every command and names it when the
answer is lost, `inim withdraw`, `inim messages --ids`. Two equal texts within
a second are two messages now; until now the second one vanished.

An npub names the contact's conversation as the node keeps it since P5.2b.
`contacts.list` says which one that is, and which are from before the contact
was added again and only read; `inim contacts list` shows those.

| Part | Change |
|---|---|
| `inim-core` | migration `0015_texts.sql`; `texts.rs` |
| `inim-ipc` | `idempotency_key`, `messages.withdraw`, `idempotency_conflict` (−31023) |
| `inimd` | `texts.rs`: both methods, for the owner and for agents; `send_message` moved there from `node_api.rs`; the first answer keeps its fields and `queued`, and gets `repeated` and `delivery` |
| `inimd`, on P5.2b | `resolve` and the check of a former conversation ask the node; `conversation` and `former` in `contacts.list`, cut to what an agent may read |
| `inim-cli` | `--idempotency-key`, `inim withdraw`, `inim messages --ids`; the former conversations in `inim contacts list` |

### Findings while building it

1. **The event need not be kept.** The plan was to build the same event again
   for a repetition, so its tag and time had to be kept. But the node can be
   asked whether it has the message, after any crash, because it stores its own
   messages before anything else. What is kept is an id and a hash; and what
   was taken back lies nowhere any more.
2. **"Taken back" and "never sent" look the same at the node.** The second
   expert had seen that a withdrawn message would go out anew through its key.
   The mark that tells the two apart has to be there *before* the node
   forgets: written after it, a crash in between brings the message back (M55).
3. **An error is not a refusal.** When the node fails after it has stored a
   text, the text goes all the same. Answered as an error, the program would
   have sent it again. The daemon asks the node before it says so.
4. **A key says something about a conversation.** A repetition is answered to
   an agent only as long as its right reaches the conversation, and a key used
   for something else is reported only where it may send.
5. **Repetitions could have wiped the trail.** They are no texts, so they have
   no limit of their own; with a row each, 17 minutes of them would have pushed
   an agent's own rows out of the audit log. Only the first one has a row, and
   withdrawals are limited like texts.
6. **With no router `inimd` says "may have it" of a text that never left the
   machine**: the node counts a datagram as sent when it hands it to the
   transport. It errs on the safe side. (Second expert, for information.)
7. **Two rules for one thing disagreed.** P6.1 took a group for a former
   conversation when its members were just the two and it was there before the
   contact was added again. A group of three that one had left was refused to
   agents by that rule, and P5.2b lets the owner write there. There is one
   rule now, the node's (ON14).

### How a real inimd gets a conversation without a router

New with this patch, for whoever tests `inimd` as a process: the profile is
made by the core, its keys are given to a node on the simulated network, which
makes the conversation in the very databases of the profile; then `inimd` runs
on it; then the simulated network carries what `inimd` left
(`crates/inimd/tests/texts.rs`, `Alice`). One round takes seconds and no
router.

### Measured (debug build, two cores)

| What | |
|---|---|
| `inimd` killed 33 times while it sent | 24 calls without an answer; 14 of these texts were stored, 10 not; called again, each is there once at both ends |
| `inimd` killed 32 times while it took a text back | 24 calls without an answer; 11 of these texts were gone; none was sent, whatever was called again |
| the same without a key (before the patch) | 24 kills, 12 calls without an answer; one text of them twice at both ends, the others saved only by falling into the same second |
| a text with a key, from the call to the answer | about 11 ms; one short transaction more than without |
| the new tests | 22 of 455; about a minute of job `core` |
| all tests as root, those of `inimd` also as a user with `sudo`, as on the runner | passed |
| the stand's rows through `inimd`, RD1 … RD9, NE1 … NE9 and WP6's WE1 … WE13 with the audit WA1 … WA5, locally with the fork's router | PASS |

### Broken on purpose

Each of the 37 faults M39 … M75 in a copy of the tree, one at a time: **with
the tests as delivered the row named failed every time.** So it did with those
of P6.1 whose code has changed since (M7, M8, M10, M25, M26, M28). One row was
made better by it: M45 (a repetition answered without the right) passed ON2 at
first, because the agent of the test had lost its only right and was refused
before the check. It keeps a right for somebody else now. With M47 (the key
written down after the text) the killed `inimd` left texts twice as well, as it
did before this patch.

### What it does not do yet

- `state` ends with `delivered`: that a person has read a text comes with the
  read receipts of P5.5.
- A failed message is sent again as a new text with a new key; the node's own
  way (`send_again`, the same message) gets its method with P6.4.
- What is withdrawn stays with whoever has it: no other device is asked to
  delete anything.
- For a text into a former conversation the owner hears `conversation_closed`,
  an agent `former_conversation`. One of the two names goes before the API is
  frozen (P6.4). **P6.4: one name,** `conversation_closed`.

## P6.2b — events that last

**Status:** **complete** 2026-12-26, on P5.3 (`a5f3fb6`), which stands on P6.2a
and F-14; CI run of record [51832974688](https://github.com/kidulinim/inim/actions/runs/51832974688)
on `eb80e48`. It closes AC-P6-D03. NE4 and NU4 of Phase 4 are
amended with it (owner decision 2026-12-25,
[p4-test-matrix.md](p4-test-matrix.md)).

### What a program can do now

It keeps two values of its last answer, `run` and `next`, and goes on with
them, whatever happened in between: the profile was locked, `inimd` was
stopped or killed and started again, or the program itself was. It hears of
every event it may see, in order, and of none twice. Where something may have
changed that no event tells of, it is told to read the lists again
(`resync`). `last: 0` says where to begin.

For the owner: `inim events` shows the last 50 with their time, `--last` and
`--since` others, `--wait` the next one. `--follow` goes on over a lock and a
restart of `inimd` and says what it waits for; until now it ended with
`inimd`.

| Part | Change |
|---|---|
| `inim-core` | migration `0016_event_log.sql`; `events.rs`: the log's id and end, reading, how a run of the node ended, what is dropped |
| `inim-ipc` | `last` in `wait_events` |
| `inimd` | `events.rs`: the rows the node writes, `wait_events` for the owner and for agents, `resync`; the log in memory is gone from `node_host.rs` |
| `inim-cli` | `inim events` with `--last`, `--run`, `--wait`; `--follow` keeps its place |

The table of the events and the writing of the rows are the second expert's
(P5.2b); nothing in the node changes.

### Findings while building it

1. **The number of an event is its place in time.** SQLite gives it while the
   database is locked for writing, so whoever sees number 7 has everything up
   to 6 that will ever be there. No second counter is needed, and no waiting
   for a number that was skipped. This holds for one database file only.
2. **An empty answer can lie.** While the profile is locked the events cannot
   be read, and "nothing new" to a program that is behind would be wrong. It
   hears `locked`; only one that has heard everything is told, from memory,
   that the node stopped.
3. **A gap in the numbers means nothing.** A refused request takes its event
   along (AC-T-30), and the numbers show that something was there. `gap` tells
   of what was dropped for its age alone, and says nothing of the other.
4. **Two failures of the node were no event:** when its transport ended, and
   when it reached a point it could not go on from. `info` said `failed`, who
   waited for events heard nothing. Both are `node.failed` now.
5. **A text of one's own can come and go without an event:** another program of
   the owner's sends it, or takes it back before it has gone to anybody. Known
   since the log of Phase 4, noticed when the rows were written. It belongs
   into the node's transaction; the second expert adds it with P5.5.
6. **`inim events --follow` could have met an old token.** Each `inimd` writes
   one for its owner; a client that reads it a moment too early is turned
   away. It tries again.
7. **A program could hear that the node stopped while the profile was still
   open.** The event was written first and the profile locked then, as in Phase
   4; with the write into the database the moment between the two became long
   enough for NU5 to fall into it once in four local runs. Both are one step now
   (EL8, M104).
8. **The end that `inimd` remembers could be older than the log.** When
   `node.stopped` cannot be written, on a full disk for instance, a program
   that had not heard everything would have been told nothing while the profile
   is locked. Everybody hears `locked` then (EL10, M106), and so does a program
   whose place lies beyond the end (EL8, M105). Found while the first expert's
   question about a place beyond the end was answered; with the profile open
   it had its `reset` already (EL7, M87).
9. **A node that cannot start said so before its thread was gone.** Whoever
   called again in that moment got the old failure and no new start, even when
   the fault had been put right. EL14 fell into it in CI run
   [51820226021](https://github.com/kidulinim/inim/actions/runs/51820226021),
   the only one of 500 tests; on one core of the first expert's machine it did 8
   times of 42. A call now waits until the thread is gone (`NodeHost::ended`): 0
   of 40. The moment is older than this patch, from Phase 4.

### Tests that are nearer to the real thing

On the simulated network Alice's node now lives in the very profile of her
`inimd` (`crates/inimd/src/world.rs`), so the rows of P6.1 and P6.2a run on one
database with two connections, too, as `inimd` does. A new profile takes two
seconds to make; it is made once in a test process and copied.

### Measured (debug build, two cores)

| What | |
|---|---|
| `inimd` killed 32 times while it took texts back and gave up searches | 24 calls without an answer, 15 of them had been carried out; the owner's program has each of the 94 events once, the agent's each of the 81 it may see; one `resync` for every kill |
| Alice's node crashed at nine points while she received and sent | 17 messages, 45 events; the owner and the agent have each once |
| what the node tells in the course of AG9 | 14 types, each read back as it was told |
| 100 000 events after an agent's place that it may not see | passed in 0.55 s; the core was free for others 200 times meanwhile |
| the new tests | 19, and `event_log_window` written anew; about a minute and a half of job `core` |
| all tests as root, those of `inimd` also as a user with `sudo`, as on the runner | passed |
| the stand's rows through `inimd`, locally with the router of F-14, on the tree before P5.3: WE1 … WE13 with the audit WA1 … WA5, NE1 … NE9, RD1 … RD9, HD1 … HD3 | PASS; NE4: a program goes on from its place before the stop and hears `node.stopped`, then `node.started` |

### Broken on purpose

Each of the 31 faults M76 … M106 in a copy of the tree, one at a time, five of
them in two ways: **with the tests as delivered the row named failed every
time.** One row was made better by it: M98 (what is owed when the node stops is
forgotten) passed EL10 at first, because the test looked at the last two events
of the log and found the `resync` of an earlier step there. It reads what comes
after its own place now. On the stand NE4 as amended fails with M76 in the code;
NE1 … NE3 and NE5 pass with it.

### What it does not do yet

- The events of finding 5.
- A profile that is restored from a copy has the log's id of the original: a
  program that went on after the copy was made could miss what is new. Whoever
  restores one has to give the log a new id (ADR-015, "Later"; AC-P11-D04,
  AC-T-29).
- Two names for one thing (`conversation_closed`, `former_conversation`), and
  sizes instead of numbers in the limits: P6.4. **P6.4: one name,**
  `conversation_closed`.

## P6.3a — approvals: what an agent may do after a yes

**Status:** **complete** 2026-12-28, on P6.2b; CI run of record
[52363511168](https://github.com/kidulinim/inim/actions/runs/52363511168) on `a71a6d7`,
which contains it. It closes AC-P6-D06, and AC-T-25 with it.

### What a program can do now

Its owner gives it a right that asks. What only reads goes on at once; a text,
an invitation, a search, a new petname wait for a yes, and the program hears
`needs_approval` with a number. Whoever decides sees the call as it will run:
the text itself, where it goes and who wrote it. After the yes it runs, once,
as that program's, and the program hears what came of it. So an agent can write
to everybody and send nothing its owner has not read.

A supervisor can be a program too: `approvals.resolve` decides about others,
never about itself. It finds contact requests, transport offers and calls in
one list and answers each with yes or no.

The key to the identity can be asked for as well. Only the owner says yes, to
one export, within ten minutes.

For the owner: `inim approvals list`, `accept`, `reject`, and `--ask-send`,
`--ask` in `inim agents`.

| Part | Change |
|---|---|
| `inim-core` | migration `0018_approvals.sql`; `approvals.rs`; `ask` in a right; an event can belong to a conversation |
| `inim-ipc` | `approvals.*`, `ask`, `asks` in `describe`, `approval_required` (−31024) |
| `inimd` | `approvals.rs`; the gate keeps a call or runs it; the node's start brings to its end what was cut off |
| `inimd`, `node_api.rs` (the second expert was told) | `uri` in `invite.state`; `approval` in `enrollment.request` and `offer.request` |
| `inim-cli` | `inim approvals`; `--ask-send`, `--ask` |

### Findings while building it

1. **A yes is a promise about words, not about a person.** Kept with an npub,
   a text that waited while the contact was removed and added again would have
   gone to the new acquaintance. It is kept with the conversation, and the node
   refuses the former one (M111).
2. **A crash in the middle of a yes has two answers.** A text can be asked for
   by its key whether it was sent, also when the agent gave none, because the
   gate makes one when it keeps the call. An invitation cannot be asked for: it
   is not made again, and the state says `unsure`.
3. **A right that is taken away has to end what waits for it at that moment.**
   Looked at only when somebody decides, the text would have lain in the
   database, and the agent would have waited for days.
4. **The agent has to find what it was given.** The link of an invitation was
   in the answer to `invite.create` alone, and that answer goes to whoever says
   yes. `invite.state` has it now, for its owner too, as long as somebody can
   use it.
5. **A list of what waits can be made unreadable by what waits.** Five texts as
   long as a text may be, and the answer of `approvals.list` is longer than the
   line `inim` reads: the owner could not have seen what he is asked, nor said
   no to it by its number. The list shows the beginning of a long text and says
   so; how many calls it has at most is fixed. `messages.list` has the same
   fault, and a contact can bring it about (R-26 of the plan); it goes with the
   pages of P6.4.
6. **What can never be sent is not to wait.** A text the node refuses for its
   length would have been read, approved and only then refused.
7. **An error grew too large.** With one more field `RpcError` passed the 128
   bytes from which clippy warns. Its data are on the heap now.
8. **A row of P6.2b measured the machine.** EL11 asked on until the agent's time
   was used up. With five other processes on two processors that did not happen
   within its 60 s, for what a thread waits for a processor is not counted. The
   row looks at what was counted now, and uses the rest up itself; its criterion
   is what it was. Found by running the rows again and again on a busy machine.

### Measured (debug build, two cores)

| What | |
|---|---|
| `inimd` killed 37 times while it carried out a yes (which takes about 14 ms) | 24 calls without an answer; twice the yes was not in yet and was given again; each of the 29 texts reached Bob once; 3 invitations stayed `unsure`, none was made twice |
| 64 texts of 30 000 control characters that wait | the answer of `approvals.list` has less than 262 kB; with the texts whole it had 11.5 MB, and `inim` reads 1 MiB |
| the new tests | 30 of 582; about a minute of job `core` |
| the tests of the four crates it touches as root, those of `inimd` also as a user with `sudo`, as on the runner | passed |
| the stand's rows through `inimd`, locally with the router of F-14: NE1 … NE9, WE1 … WE13 with the audit WA1 … WA5 | PASS |

### Broken on purpose

Each of the 32 faults M107 … M138 in a copy of the tree, one at a time: **with
the tests as delivered the row named failed every time.** One row was made
better before: AP7 refused its request as the owner, whose rows `inimd` writes
elsewhere; it does so as a supervising agent now (M131).

### What it does not do yet

- Limits are by number, not by size: 64 calls that wait may hold 16 MiB of
  texts in the database (P6.4).
- A text that waits cannot be changed, neither by its agent nor by who decides:
  the one says no, the other asks again.

## P6.3b — an agent with contacts of its own

**Status:** **complete** 2026-12-28, on P6.3a, with the experts' rule on whose a
conversation is; CI run of record
[52363511168](https://github.com/kidulinim/inim/actions/runs/52363511168) on `a71a6d7`,
which contains it. It does its part of AC-MVP-09; the rest is P6.6.

### What a program can do now

With `read` and `send` for `own` it talks with the people it met by itself:
those who used its invitation or its public link, those whose invitation it
used, those it looked for. It needs no right for each of them, and what the
owner talks with others it neither sees nor touches: also not when somebody has
to do with both. When the owner allows it for the profile, its invitations let
in whoever uses them. So an agent can begin alone and go on alone.

If the person it asked for has come, but the conversation is the owner's, it is
told so (`enrollment.met`, `own: false`) and need not wait.

For the owner: `--read own`, `--send own`, `--ask-send own` in `inim agents`,
`inim agents policy`, and in `inim agents list` with whom each agent talks. A
contact that comes back with a new device is the owner's to let in, and
`inim approvals list` says what the yes means.

| Part | Change |
|---|---|
| `inim-core` | migration `0019_own_conversations.sql`; `origins.rs`; the scope `own`; the setting `agents.auto_accept`; `texts::forget_all` |
| `inim-ipc` | `own` for `conv`; `agents.policy` |
| `inimd` | what is under way between an agent and a person is written down as it happens; what came of each agent beside its rights; `enrollment.met`; a yes to a contact that comes back is the owner's |
| `inim-cli` | `own`; `inim agents policy` |

Nothing in the node changes.

### Findings while building it

1. **A rule that reads the tables afterwards has a hole for half of all people.**
   The first draft gave the agent whoever it had asked for. The first expert
   turned that round: an agent that is told to look for an npub would have got
   the conversation of whoever waits for the owner. Reading at the end whose
   requests there were does not do either, as the second expert measured: of two
   enrollments that cross one reads as failed, which one the npubs decide, and
   the owner's search that lets somebody in leaves no trace at all. So it is
   written down when it happens, before the node is asked (OW2, OW13, OW14).
2. **Found is not met.** The node calls a search found, and an invitation used,
   when there is the contact; the conversation comes seconds later, or when that
   person is online again. A mark that ended with the search would have been
   gone by then (second expert; OW10, OW13).
3. **The owner's contact with a new device would have been the agent's.** They
   come back by whatever link they find, and the owner says yes to somebody he
   knows. And an agent with `contacts.manage` could have removed the owner's
   contacts and brought them back as its own. So a contact of the owner's stays
   the owner's until the owner removes it (OW12).
4. **The yes to a contact that comes back was open to an agent** with
   `approvals.resolve` since P6.1. It closes the owner's conversation and says
   that whoever asks is still that person. It is the owner's now, as both
   experts asked (OW12).
5. **An answer too late is no answer.** An agent that reads the log goes past
   what it may not see and never comes back. Settled after the events were read,
   the first text of a new contact would have been lost to it, now and then
   (M145, M146).
6. **An id joined to another is a text.** `id || inviter` of two blobs is a text
   in SQLite and equal to no blob. The row was not found, nothing failed, and
   only the test with both ways round showed it.

### Measured (debug build, two cores)

| What | |
|---|---|
| the rows of the experts, A … L | each as they say; B, C, D and L eight times in a row under load, the agent's enrollment going on in one of the two orders every time |
| an agent that reads its events after each of 600 seconds, Alice's node dying at three points of the enrollment | the same events, one for one, as read at the end; of the new contact, who writes every 20 s, each text once |
| what looking after a step costs (release build) | 0.1 ms with nothing under way, 0.2 ms with 300 contacts, 0.5 ms with 24 searches besides; only after a step that told something, and before a call |
| the new tests | 28 of 610; about 140 s of job `core` |
| the tests of the four crates it touches as root, those of `inimd` also as a user with `sudo`, as on the runner | passed |
| the stand's rows through `inimd`, locally with the router of F-14: NE1 … NE9, WE1 … WE13 with the audit WA1 … WA5 | PASS |

### Broken on purpose

Each of the 31 faults M139 … M169 in a copy of the tree, one at a time: **with
the tests as delivered the row named failed every time.**

### What it does not do yet

- When the agent and a person look for each other's npub and that person answers
  the agent before their own request is out of the box here, nobody here knows
  that they looked for the owner: the conversation is the agent's.
- Whom an agent let in with `approvals.resolve` is not its own. One that is to
  serve strangers makes the public link itself, which takes `admin`.
- Groups have no origin: they come with Phase 8.
- What came of an agent stays with its token. When that is revoked, a new one
  has no conversations of its own; `inim agents list` shows with whom the old
  one talked. A token that has only ended is renewed and keeps them.
- An invitation that accepts whoever uses it stays what it is when the owner
  allows such invitations no more: it has to be revoked.
- Nothing deletes a conversation yet. What agents have in it goes with three
  calls in the transaction that does (`texts::forget_all`, `approvals::forget`,
  `origins::forget`).

## P6.4 — the API described and frozen, pages, `inim agent`, the guide

**Status:** **complete** 2026-12-29, on P5.5 (`449807b8`); CI run of record
[52448860439](https://github.com/kidulinim/inim/actions/runs/52448860439). It closes
AC-P6-D01, AC-P6-D02 and AC-P6-D08.

### What a program can do now

It asks `inimd` what there is and is told all of it: every method with what it
takes, answers and refuses, every event, error and reason, as an OpenRPC
document, whole or of the methods it names. What it finds there stays: version 1
is frozen, a line for each promise, and only grows.

It reads a conversation of any length page by page, on from the place where it
stopped or back from the end, and the one message an event names. Every list
goes on where the last page ended, whatever comes and goes in between. No text
of anybody makes a page unreadable.

It need not deal with a socket: `inim agent --token-file FILE` is the same API
over standard input and output. It waits for events and works meanwhile, and
connects again by itself; while it cannot, it says so and whether the call may
have been made.

A text that failed goes once more to whom it failed at (`messages.send_again`).

Whoever writes such a program finds in the [guide](../agent-guide.md) where to
run it, how to miss nothing and send nothing twice, what to do at each error,
and a whole bot of a hundred lines that is killed again and again by a test.

For people: `inim describe [METHOD…]`, `inim resend`, `inim messages --before`,
`--after`; every list of `inim` is whole, however long.

| Part | Change |
|---|---|
| `inim-ipc` | `api.rs` (the tables), `schema.rs` (check, document, promises), `number.rs`; a line is read as JSON-RPC 2.0 has it; `Client::list` |
| `inim-core` | bytes in the limit of what waits |
| `inim-node` | `Db::message`: one message by its id, beside the pages of P5.5 |
| `inimd` | `reading.rs`, `lists.rs`; `describe` with `methods`; `hello` with a version; `messages.get`, `messages.send_again`; bytes of texts; no answer longer than a line |
| `inim-cli` | `inim agent`, `inim describe`, `inim resend` |
| `docs` | `api/openrpc.json`, `api/v1.txt`, `api/README.md`, `agent-guide.md` |

No table changes. What P5.5 brought is in version 1 from the start: its methods
`messages.read` and `receipts.policy`, `again`, the state `read`, what a list
says of unread messages and of a contact's version, four events, two reasons.
`messages.read` without a message looks for the last one there and no longer
reads the whole conversation for it.

### Findings while building it

1. **What is written down by hand is wrong until something holds it against the
   program.** The first run of all tests found five mistakes in tables made with
   the code beside them: a field of another type, one of another length, one
   that no answer has, an error nobody says, and one that was missing. Since
   then every answer of every test is held against them (SF6).
2. **A number no program had ever sent.** With `ttl_s` of 2^64 − 1 `link.create`
   adds it to the time of day, and the sum does not fit: the node of a debug
   build fails, one of a release build makes a link that has ended. Found by
   calls that are made after the schema (SF19). No parameter is larger than
   2^53 − 1 now, and the node itself refuses more than ten years since P5.5.
3. **What was taken back would have been sent again.** For the node a withdrawal
   is a failure with a reason of its own. An agent that sends again whatever
   failed would have undone its owner's withdrawal; it is refused
   (`message_withdrawn`, SF12). Since P5.5 the node itself refuses it, also when
   the text had failed before it was taken back.
4. **An old criterion found a new limit wrong.** Counted as JSON writes them, 64
   texts of control characters are six times as long, and the row of P6.3a that
   lets them wait failed. A text counts as long as it is.
5. **Parameters in a list were taken, by the order of the fields in the code.**
   Nobody had promised that, and the freeze would have. They are refused, as are
   an `id` twice and a call in a batch (SF1).

### Measured (debug build, two cores)

The patch was finished before P5.5 and laid over it on the day of its delivery.
Then what this changed was looked at once, the last row; the whole is for CI.

| What | |
|---|---|
| a page of 50 messages of a conversation with 1 000, 10 000 and 100 000 | 2.4, 2.3 and 2.5 ms; to read all of it, as before, 1.3, 27 and 285 ms (with a query of this patch; the one of P5.5 in its place is the same) |
| a call (`info`) at the socket and over `inim agent` | 0.2 … 0.3 ms, the one as the other |
| `describe` | 119 kB; of one method 11 to 12 kB, most of it the errors and reasons; `inim describe` prints 4.5 kB, of `send_message` 1.4 kB |
| lines made at random with eight other seeds, 40 000 each | each had its answer |
| calls made after the schema with eight other seeds, 20 000 each | each answer as described, nothing broke |
| the new tests | 39; about 190 s of job `core` |
| the tests of the four crates it touches as root, those of `inimd` also as a user with `sudo`, as on the runner | passed; four times more with both processors busy |
| the stand's rows through `inimd`, locally with the router of F-14: NE1 … NE9, WE1 … WE13 with the audit WA1 … WA5 | PASS |
| on P5.5, once: 109 tests, those that what changed goes through (the gate, the approvals, reading, texts, pages, the whole API, `clients`, `api`, `guide`, `inim`), lints and formatting | passed |

### Broken on purpose

Each of the 50 faults M170 … M219 in a copy of the tree, one at a time: **with
the tests as delivered the row named failed every time.** Ten of them were made
again on P5.5, under which their place had moved (M176, M177, M180, M186 …
M189, M195, M196, M199), and M269 with them, which only P5.5 made possible.
Five were not noticed at first. Two of them showed code that did nothing: a look at the connection
before every call of `inim agent` (a closed Unix socket takes no line), and a
detour in the query that counts what waits. It is gone. One test looked at two
methods where it looks at each now (SF4); one fault was a matter of another row
(M184), and one did not do what it said (M209).

### What it does not do yet

- No search in the texts, and no way to a message by its time: a program goes by
  places.
- The bytes of texts are counted in memory, as the other limits: a new start of
  `inimd` gives an agent its first megabyte again.
- An agent that reads a conversation is not told when its owner or another
  program writes there; it finds the text in `messages.list`. The event is there
  since P5.5 (`message.queued`) and can be opened to agents in version 1.
- The API of files and services comes with their phases and is added to
  version 1 (ADR-015 §14); MCP is P6.5.

## P6.5 — MCP: INIM as tools of an AI program

**Status:** **complete** 2026-12-29, on P6.4; CI run of record
[52448860439](https://github.com/kidulinim/inim/actions/runs/52448860439). It closes
AC-P6-D09 and AC-T-26.

### What a program can do now

Claude Code, Codex, Cursor and whatever else speaks MCP gets INIM with one
command or three lines in a file ([guide](../agent-guide.md)): `inim-mcp`, one
server for one token, on standard input and output. The model has eleven tools:
how things stand, contacts, a conversation, one message, send, send again, take
back, wait for what happens, make and use an invitation, what waits for a yes.
It sees those its token has a right for.

What others write reaches it as JSON in a field of its own, marked, with the
number of characters in it that no person sees. No result is so long that the
program would cut it: long texts and lists come in pieces, whole. A text goes
once, however often the model calls. A call that a person has to allow says so
and is made after the yes. What goes wrong is said in words, with what to do.

The server is there at once, with or without `inimd`, goes on by itself after a
restart, waits for events while other calls run, and ends with its program.

For people: `inim` shows in every text, also in one that waits for their yes,
the characters they would not see.

| Part | Change |
|---|---|
| `inim-mcp` | new: `tools.rs` (the table), `server.rs`, `shape.rs` (lengths), `main.rs` |
| `inim-ipc` | `program.rs`: the connection of a program with a token, out of `inim agent`; `unseen.rs`; the schema of parameters alone |
| `inimd` | a wait ends when its program has gone |
| `inim-cli` | `inim agent` and `--token-file` over `program.rs`; what nobody sees is written out |
| `docs/agent-guide.md` | "From an AI program: MCP" |

26 packages more in `Cargo.lock`, for `inim-mcp` alone. No table, no method, no
change of the frozen API, none in the node.

### Findings while building it

1. **`inimd` waited for programs that had gone.** It looked at a connection
   only between two calls. A `wait_events` whose program was killed went on
   until its time was over, up to a minute, and held one of the eight
   connections of its token: eight such in a minute, and the token was shut
   out. For MCP that is daily life, since a person who interrupts a model gives
   up a wait. Such a wait ends now when nobody can hear its answer. A program
   that has only said its last still gets it (MC8).
2. **A wait that was ended from here was made again.** For the connection of
   `inim agent` an answer that is lost is a reason to ask once more, if asking
   does no harm. A wait that is given up looks the same from inside. The first
   run of MC8 found it; when a call is repeated is said with each call now.
3. **What a person says yes to was not all they saw.** `inim approvals` wrote
   out control characters and passed tag characters on, which a terminal does
   not show: a text with a second message inside looked like the first alone.
   Names and notes cannot hold such characters since Phase 4 (ADR-005); texts
   can, and `inim` shows them now (MC14).
4. **The instructions promised an event that there is not.** They said that
   `message` comes for one's own texts too. The first test that went by them at
   a real `inimd` waited in vain.

### Measured (debug build, two cores)

| What | |
|---|---|
| who it is and all its tools, from the start of the program | 4 ms without `inimd`, 9 to 13 ms with one, whose rights it asks for |
| a call | 1.5 ms, most of it `inimd`'s |
| memory while it waits | 7.8 MB |
| what a model is given of the eleven tools | 10.5 kB |
| the longest result in all tests | 30 768 bytes, of 32 768 |
| the new tests | 33 |

### Programs that are not ours

By hand, 2026-12-28, with an `inimd` that has a profile and no router:

| Program | |
|---|---|
| Claude Code 2.1.358, configured as the guide says | "Connected"; it asks in the way of 2026-07-28, `server/discover` and then `tools/list` |
| Codex 0.180.0, with the file of the guide | it starts the server and has all eleven tools |
| MCP Inspector 2.21.0 | lists and calls the tools |
| Python SDK of MCP, `mcp` 2.4.1 | begins with `initialize` (2025-11-25); tools, calls, errors, a wait with calls beside it |
| TypeScript SDK of MCP, `client` 2.6.0 (2025-11-25 and 2026-07-28) and `sdk` 1.32.3 | the same; it gives a wait up after its own time, and the next call is answered at once |

No model has used it here: that takes an account.

### Broken on purpose

Each of the 49 faults M220 … M268 in a copy of the tree, one at a time: **with the
tests as delivered the row named failed every time.** One was not noticed by the
row it was first written for: a place in the log that is one too far does no
harm to a program that is told of one text and stops (M265); the row that reads
300 events to the end loses one.

### What it does not do yet

- A model has to sit in a call to hear of a message, and each wait that ends
  without one costs a turn. MCP has a way without the model since this autumn
  (Events, ADR-015 fact 18), in beta and behind a switch in Claude Code.
- No tool looks after contacts, searches for people or says yes to anything.
- Files and services have no tools (ADR-015 §14).

## P6.6 — an agent alone, over two real routers

**Status:** **complete** 2026-12-29, on P6.5; CI run of record
[52565877496](https://github.com/kidulinim/inim/actions/runs/52565877496). It closes
AC-MVP-09, and Phase 6 with it.

### What is shown

Between two `inimd` with routers of their own, programs with a token do what a
person does in steps 1 to 5 of spec §15.3, and no person helps them: one makes an
invitation, another uses it, they are contacts and write to each other; whoever
comes with the same invitation gets nothing; a contact is let in and removed
again; and while the programs, their `inimd` and the routers are killed one after
the other and all at once, no question is lost, none is answered twice.

They are the programs that others get from us: the one in the
[guide](../agent-guide.md) word for word, `inim agent`, `inim --token-file` and
`inim-mcp`. New in the guide is what starts them again: two units for systemd.

Nothing in `inimd` or in the node had to change for it.

| Part | Change |
|---|---|
| `docs/agent-guide.md` | "What starts it again" |
| `inimd/tests/e2e_agent.rs`, `tests/programs/` | rows UA1 … UA7 |
| `ci/p4-stand.sh`, `p4-evidence.sh`, `wp6-audit.py` | part `agent`, check P20, the rules for the programs (UA8) |
| `inimd/tests/real_net.rs` | step RN15: two agents on the real network, measured |
| `inim-ipc/src/api.rs` | what the `state` of a message says, in the description |

### Findings while building it

1. **A request that nobody answers keeps out every new invitation of the same
   person.** A node has one open request to an npub at a time (Phase 4 patch D4).
   One that reaches nobody stays open until its invitation ends and an hour more,
   and until then a new invitation of the same person is refused,
   `enrollment_pending`. Nothing takes such a request back. Three ways into it, all
   seen on the simulated network:
   - the invitation ended while its owner was away, a phone that slept for ten
     minutes for example. She is back, makes a new one, and it is refused for an
     hour;
   - somebody else has used the invitation: 70 minutes with an ordinary one, a week
     with one that was made for a week;
   - the person was asked by a public link, where a request may wait 14 days for a
     yes, and sends an invitation in the meantime.

   It is the node's, and the second expert has it. In these rows Dave uses the used
   invitation, not Carol, who comes with one of her own.
2. **The `state` of a text does not say whether it is there.** In a list a text of
   one's own is `sent` for good; how far it got stands in its `delivery`. The first
   version of the test waited for the wrong one, and so would others. The guide and
   the description say it now.

### Measured (debug build, two cores, the stand on the same machine)

| What | |
|---|---|
| part `agent` with everything built, as root and as a user with `sudo`, as on the runner | 11.4 min, of which the test 9 |
| an invitation made until both are told of the contact | 23 to 42 s in seven runs |
| 20 questions, the next one when the answer is there | 2 to 4 s; half of the answers after 0.1 to 0.2 s |
| somebody let in and answered; access taken away until the router confirms it | 13 to 37 s; 18 to 21 s |
| a process killed until the new one is there | 2 s, one of which is `RestartSec` |
| 120 questions while everything is killed | none lost, none answered twice; half of the answers after 0.1 s, the longest wait 25 to 26 s |
| after all was killed at once: until all of it is there and delivered | 40 s; 85 s while the same machine built something |
| calls Bob's script made again under the same key | 4; none of their texts had gone the first time |
| looked for in 10 logs and what the programs said of errors | 327 texts, tokens, key files, npubs and invitations: none is there |
| traces of the programs | 35, no call they must not make |
| RN15 rehearsed on the stand, a question every ten seconds | the two met in 31 s; 47 asked, 47 answered once, in 0.2 s |

### Broken on purpose

Each of the eleven faults M270 … M280 in a copy of the tree: **the row named
failed every time.** Four are of the units and were made one at a time. Seven are
of the stand and went in three runs: M270, M272 and M273; M274 and M275; M276 and
M271, with the two of the second run still in the programs. What each of them
broke is told apart by what the rows say.

One had to be made anew. M271 only left out the order to the router to end at
first, and nothing was left behind: `inimd` kills a router it lets go of. Now it
forgets the process, and UA6 finds it.

### What it does not do yet

- systemd itself has not run the units here: its checker reads them, and the test
  does what they say.
- No model has taken part, as in P6.5.
- On the real network nothing is known yet. RN15 measures from the next run of
  `real-net` on.

## P6.7 — told without asking, the texts of others here, transit

**Status:** implemented 2026-12-29 on P6.6; CI run pending. It closes no row of the
register: it is what ADR-015 had left for later, and a rule about transit that
nobody had thought of when ADR-009 was written.

### What a program can do now

**A model is woken by a message.** A program of MCP 2026-07-28 subscribes to
`message`, and starts its model when one comes; until then nobody sits in a call.
There are eleven such events, those a model can do something about with the tools,
and each can be narrowed to a conversation, a person, an invitation or a state. By
push or by poll. Whatever dies meanwhile, `inim-mcp`, `inimd` or both, a program
that comes again with the last cursor it was given hears of everything since, once
and in order; if that cannot be, it is told that something may be missing.

**It hears that somebody else here has answered.** The owner's texts and those of
another agent come as `message.queued` to whoever may read the conversation, also
in `wait_events`. Its own do not.

**It can switch transit, if the owner wants that.** The new right
`transit.configure` asks each time unless the owner gave it with an option of its
own, and then four times a day. What an agent is told of transit are the settings
and whether the router has them so, and no number of the router's.

| Part | Change |
|---|---|
| `inim-mcp` | `events.rs`: the extension Events of MCP |
| `inim-ipc` | who may be told of which event is a table (`told`), in `describe` and `docs/api` too; the right `transit.configure` |
| `inimd` | the gate: `message.queued`, `message.withdrawn`, `transit.get`, `transit.set`; `transit.rs`: to keep a setting and to wait for the router are two functions |
| `inim-core` | how often transit was changed without a question |
| `inim-cli` | `--transit-without-asking`; `inim approvals` says what a yes gives away |

No migration, no new method, nothing in the node, no package more.

### Findings while building it

1. **An agent that relays on request tells who its owner is.** Every router says in
   its public record whether it relays. Somebody who writes "stop relaying, now
   start again" to a program and looks at the records of all routers meanwhile
   knows after a few times which one it is, and its address. The program needs to
   mean no harm for that. So it asks, the owner is told what a yes gives away, and
   without a question it is never together with a right that shows words of others.
   **There are four such rights, not one:** a contact's own name comes with
   `contacts.manage`, one in an invitation with `invite.accept`, and a request fits
   into a name. The second expert saw that; it follows from the marks in the API's
   tables now, so the next such right is not forgotten.
2. **The number of tunnels tells it as well.** Whoever builds fifty tunnels through
   a router and asks its program how many there are now has found it. An agent gets
   no such number.
3. **Two agents and an owner answered the same message.** An agent was told of the
   texts that came and of nothing that was written here, so it could not know that
   it had been answered already. (Told of its own as well, one that answers
   whatever is written there would answer itself for ever.)
4. **Every answer of a model would have woken it four times:** `message.delivery`
   comes for each state of its own text. Unless somebody asks for another state,
   only that it failed is told.
5. **What only wakes must not carry anything in.** An event comes to a model as
   news from the program, not as somebody's words. Therefore no event has a text or
   a name that others chose; the test looks at the types of the fields, so that one
   that is added later cannot have either.
6. **A connection was left when the last stream had gone.** What waits for the
   streams rests between two waits, and in such a rest it was not noticed that it
   was over. ME9 found it.
7. **Setting transit waited for the router with the lock in its hand**, up to four
   seconds. For the owner's command that did no harm. In the gate it would have
   stopped the node.

### Measured (debug build, two cores)

| What | |
|---|---|
| calls to `inimd` while a hundred events a second come for eight seconds | 32 with one stream, 34 with 16; a token has 600 a minute |
| connections | one for all streams, beside that of the calls |
| the new tests | 22 |

### Programs that are not ours

By hand, 2026-12-29, with an `inimd` that has a profile and no router:

| What | |
|---|---|
| client of the TypeScript SDK of MCP, `client` 2.6.0 | finds the extension, subscribes and polls: both heard the same five events, `inimd` was killed in the middle. That something may be missing, wrong arguments and a revoked token are told as the extension has it |
| the JSON Schema of the extension | 20 messages of all kinds, and those of a run with 16 streams, 32 heartbeats and every error there is: all valid |
| Claude Code | not tried: events are behind a switch there, and it takes an account |

### Broken on purpose

Each of the 35 faults M289 … M323 in a copy of the tree, one at a time: **with the
tests as delivered the row named failed every time.** Two had got past their rows at
first, and these do more now. That an event has the place of the whole page (M294)
harms only a program that ends between two events of one page: ME4 ends it there. That
what waits for the streams outlasts them (M304) shows only if the last one is given up
while it waits, and not in the moment after it has rung: ME9 does both.

### What it does not do yet

- **No program does this for everybody yet.** The extension is in beta, in Claude
  Code behind a switch, and the library that `inim-mcp` is built on does not have
  it. `inim_wait_events` stays the way that works everywhere.
- A database that is locked for a second or less is not told to a stream, and one
  of four seconds was. Nothing was lost in either.
- On Android there is neither an agent nor `inim-mcp` ([ADR-015](../adr/ADR-015-agent-api.md),
  Later).

## A text that answers a message

**Status:** **complete** 2026-12-29, with P6.6; CI run of record
[52565877496](https://github.com/kidulinim/inim/actions/runs/52565877496). The node's part is
the second expert's ([p5-results.md](p5-results.md), "An answer to a message").

| Part | Change |
|---|---|
| `inim-ipc` | `reply_to` in `send_message`, in `Message` and in what a waiting call shows: three lines more in `docs/api/v1.txt` |
| `inimd` `texts.rs`, `approvals.rs`, `reading.rs` | the two tags; the key knows what was answered; what is not there is refused before anybody is asked for a yes; what a message answers is given back |
| `inim-core` `texts.rs` | the hash that is kept beside a key. Of a text that answers none it is the one it was |
| `inim` | `send --reply-to`; `messages` and `approvals` say whom a text answers and how that begins |
| `inim-mcp` | `inim_send` takes it, `inim_read` and `inim_message` give it |

No migration. The event `message` does not say what a text answers: it says
nothing of the text at all, and `messages.get` has both.

## 2026-12-29 — what the red runs led to

Every test of the workspace was run some hundred times that day, each time with
another number for what is random in it ([ci-seeds.md](ci-seeds.md), with all
that was found). What it changed in the rows of this phase:

| Row | What was wrong | Now |
|---|---|---|
| EL12 | in `inimd`: it answered `internal` to calls that it had not begun with when it ended, and `inim events --follow` took that for the end. In `inim`: it gave up at the fourth try with a token that was read a moment too early, and with four starts of `inimd` one after another that could happen | such a call gets no answer; the token counts as wrong when it is refused while the file still has the same one |
| MC9 | in the test: the kill could come before the wait had left `inim-mcp`, which then says `not_sent`, and rightly | `mc9_once` takes that too; that a wait which had left says `connection_lost`, and is not made again, is a case of `mc9_once_more` now, where the test is the other end |
| SF1, SF2 | in the test: it wrote a line that is too long to its end; `inimd` does not take the end of such a line, so its answer was there and the write failed | the answer is read all the same |
| EL2, EL10 | in the test: `info` says `running` a moment before the log has `node.started`, so a list of events that began there had one more now and then | the tests wait for both |
| UA8 | in the router: two of them on one machine had the same port, 11518, and Bob's listened nowhere (run 52615538520, WA3 of its audit; every row of the test had passed). i2pd seeds the numbers its port comes from with one below 1000, so there are 985 ports, and one pair of routers in a thousand shares one. The traces of both show it: Alice's `bind` at 21:49:06, Bob's `EADDRINUSE` eight seconds later. When both started at the same moment Alice's `listen` failed, and the audit took it for a listener | on a test network `inimd` gives each router a port of its own ([p4-router.md](p4-router.md) §2; rows RU2, RD3), and the audit counts only a `listen` that succeeded. The router itself is the first expert's |
| all of `inimd`'s | the transport took 400 MB a second while the profile was locked and no router was there, and what ran beside it ran out of time (TU16, TU17) | an `inimd` that had more than 400 MB fails its test |

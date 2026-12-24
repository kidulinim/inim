# Phase 5 — results

Criteria: [p5-test-matrix.md](p5-test-matrix.md). Plan:
[p5-plan.md](p5-plan.md) (what the research found: §2).

## P5.1 — "delivered means stored"

**Status:** **complete** 2026-12-24, CI run of record
[51563252396](https://github.com/kidulinim/inim/actions/runs/51563252396)
on `30c21ea`. Implemented the same day (second expert; owner decision R1:
Phase 5 starts before Phase 4 ends), on `d581f13`. No criterion changed after
the first CI run. It closes no row of the register by itself (READ is left of
AC-P5-D04: P5.5).

### What changed

| Part | Change |
|---|---|
| `inim-wire` | `ACK` level 2 UNREADABLE; only RECEIVED may carry a fragment list; vectors, the independent decoder |
| `inim-mls` (host) | what was frozen, in order, with its recipients (`take_frozen`); what a wrapped message opened to (`OpenedLog`, filled by the peeler); `fail_target` |
| `inim-node` `link.rs` | places of a group's messages per peer, the window, held and parked frames, older frames first |
| `inim-node` `node/delivery.rs`, `db/delivery.rs` | the answers of the receiver, the states at each recipient, encrypting again, the outbox before the engine |
| `inim-core` | migration `0011_delivery.sql`: `messages.pending`, `own_events`, `delivery` |
| `inimd` (`node_api.rs`; first expert's file) | event `message.delivery`; `messages.list` has `delivery` for own messages: npub, state, reason, time |

### Before and after (probe of the research, optimised build, one machine)

| Case | `main` | now |
|---|---|---|
| 300 messages to a contact that was away, no loss | 100 read, 300 "delivered" | 300 read, 90 s after its return, 300 delivered |
| the same, 10 % loss | 100 | 300 |
| the same, 30 % loss, 1.5 s one way | 240 | 300 |
| the same after a restart of the sender | 100 | 300 |
| 1 500 messages, 5 % loss | — | 1 500, 20.5 min |
| a third member's 10 messages after 6 or 8 changes of the group | 0 | 10 |
| 300 messages behind a pending change | 256 taken | 300 taken, 300 read |

The pace (a contact that catches up over a lossy network takes minutes) is
P5.3's.

### Findings while building it

1. **The engine's `QueuedIntentRefused` was not read** (since Phase 3): a
   message queued behind a change and refused later vanished. And the engine
   drops the queue of a member that is removed without any word: 3 of 10
   runs of DL11 ended so. The node compares its rows with the engine's queue
   after everything the engine does.
2. **A new member became a recipient of an older message** that could not be
   encrypted again: when such a message was given up, the present roster was
   written into its list of recipients. Never sent, but wrongly shown. Found
   by DL9 at its first run; only a message that was never encrypted takes the
   roster of the moment.
3. **A branch that lost and came back** (random history 2002): deliveries
   given up as `superseded` stayed failed though the message was valid again.
   They go again now.
4. **A message held at a member that had caught up meanwhile** (2017): its
   sender still waited by what the member had said last. It is asked about
   anew when either side's epoch or branch changed.
5. **An author that lagged behind** waited by the epoch a member had named
   once, perhaps on a branch that lost since, and could wait for ever. The
   decision is now made on every answer, by what that answer says.
6. **An author that was removed** (3011) cannot encrypt again: its message
   has failed (`not_a_member`), or, written on a branch that lost,
   `superseded`.
7. **An author that went back an epoch** (41, on slow engines): its message
   was of an epoch the group's branch does not have; the others, on its
   branch and in its epoch, held it, and it waited for them to catch up with
   something that does not exist. Whoever names the author's own epoch and
   branch lacks nothing. Found only when the engine's work budgets run out
   early, as on a loaded machine: every third random history runs so now.
8. **Each waited for the other** (12092): a change of the group waited, by
   the window's rule, for an old message the peer held unopened, and that
   message could not be opened before the change came. What the peer holds
   holds up no change any more (row DL18, second half).
9. **A node with a message queued behind a change nobody took woke five times
   a second** (`QUEUE_POLL_MS`, since Phase 3), for as long as the contact was
   away; since this patch also while a queued message was held. It polled the
   engine's queue though the engine had nothing to do for it. Now it wakes 70
   to 120 times an hour (row DL21); R-7 of the plan.
10. **A removed member may never learn of it** (12037; not new, seen because
   "delivered" is honest now): it followed a branch nobody else kept, its
   removal was on the other, and later changes are not sent to who is no
   member. It goes on writing, and the others hold what it wrote. Its
   messages say `received` or wait. `SYNC` has to bring it the changes up to
   its removal: P5.4.

Kept as it is: two equal texts written in the same second are one message
(their Marmot event ids are equal), as before; the client gives a message
its time.

### Mutations

51, each in a copy of the tree with a build directory of its own, run against
the rows named for it: 49 killed. The two that live:

| Mutation | Why it lives |
|---|---|
| a new message does not wait behind those that wait for the engine | the engine's queue is full whenever something waits, so it refuses the new one too; the rule does not depend on that |
| a relayed offer is asked about while its target holds it | no row makes the target of a relayed offer lag behind the group |

### Local runs (2 cores; before the first CI run)

| Run | Result |
|---|---|
| every test of the workspace, debug build | 340 pass (CI runs one more, of root's file permissions), 14 min; clippy and formatting clean |
| the rows DL1 … DL14, DL21 repeated | 8 of 8 rounds; the 6 before found that DL2 asked for an order of arrival the network does not promise (the criterion is now the order of encryption, before any CI run) |
| random histories (DL15, DL16), fresh seeds | 260 on the code before the last clean-up, half of them on slow engines, and 81 on the final one: none red. The campaigns before found findings 3 … 8 and 10 |
| the stand of Phase 4 (`crates/ci/p4-stand.sh`) with this node and the router of `d9a89d4` (not yet with fork patches `0026` … `0030`) | exit 0 at the first attempt: S1 … S11, the `els` modes, TS 23, SD 11, NE 7 rows PASS; enrollment 48 s, a text 0.5 s |

### CI run of record

[51563252396](https://github.com/kidulinim/inim/actions/runs/51563252396) (`build-core`)
on `30c21ea`, read from `ci-evidence` (`core/51563252396-1`,
`p4/51563252396-1`), success at the first attempt:

| Job | Result |
|---|---|
| core | C1–C9 ok, 341 tests, 0 failed (19 ignored: the rows of the stands); the MSRV build, formatting, clippy, the vectors and the release build success; every row DL1 … DL21 ok |
| p4-stand | P1–P13 ok, the stand at its first attempt, with this node and, for the first time, the router with fork patches `0026` … `0030`: S1 … S11, TS1 … TS23, SD1 … SD11, RD1 … RD9, NE1 … NE7 PASS; enrollment 49 s, a text 0.5 s |

What its rows measured:

| Row | Value |
|---|---|
| DL2, 180 messages to a contact that was away | all read 10 s after its return without loss; 11 min at 10 % loss; 29 min at 30 % loss and 1.5 s one way |
| DL4 | 8 messages behind 5 and 8 changes of the group: 8 of 8 read 2 s after, 0 and 6 encrypted again |
| DL5 | 262 messages behind a pending change and 60 more while they leave: all read 30 s after the contact's return |
| DL6 | a held message is asked about 12 times in an hour, and said to be delivered 0.5 s after it was read |
| DL8 | a member that reads nothing: the others have each of 12 messages within 1 s |
| DL15, DL16 | 10 random histories, 2 713 messages, each stored at every recipient or reported as failed there (203 `superseded`, 13 `left`) |
| DL21 | 72 to 115 wakes in an hour for an absent contact |

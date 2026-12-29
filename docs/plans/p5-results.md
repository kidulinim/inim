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

## P5.2 — the outbox

**Status:** **complete** 2026-12-24, CI run of record
[51668638441](https://github.com/kidulinim/inim/actions/runs/51668638441)
on `69a01a3`. Implemented the same day (second expert), on the close-out of
P5.1. No criterion changed after the first CI run. It closes AC-P5-D03 and
AC-P5-D05.

### What changed

| Part | Change |
|---|---|
| `inim-core` | migration `0012_changes.sql`: `changes`, `change_members`, `without_copy`, `kp_issued.offered_at`; indexes for what is owed |
| `inim-mls` (host) | the fanout of a commit names the engine's queue entry or the host's change; what is owed to nobody is settled; the frozen bytes of one message; a queued intent and a Welcome withdrawn; attempts noted by the wire |
| `inim-node` `node/changes.rs`, `db/changes.rs` (new) | own changes: gathering, queue, what became of them; new keys; a member that cannot join |
| `inim-node` `node/delivery.rs` | messages and changes in one order; readers; what is not encrypted yet; a lost branch goes again; withdrawal; what is owed is read from the database |
| `inim-node` `link.rs` | a peer that is away; waiting frames hold no bytes; an attempt is noted when a unit leaves |
| `inim-node` `node/request_box.rs`, `keeper.rs` | at most 8 actions on the network database at a time; the first seconds of a search, when the router has no tunnels yet |
| `inim-wire` | an empty fragment list in a RECEIVED |
| `inimd` (`node_api.rs`; first expert's file) | events `group.change`, `welcome.failed`, `welcome.unusable`, `group.ended`, `group.returned`, `engine.trouble` |

### Before and after (probe of the research, optimised build, one machine)

"Before" is `30c21ea` (patch 1), the same programs on both.

| What | Before | Now |
|---|---|---|
| a second rename, removal or invitation while the first waits for an answer | refused at once | queued, made in turn |
| an invitation of a contact that is away | fails after 175 s | waits for it, for days and over restarts |
| a group of three founded with one of them away | fails for all after 285 s | founded after 1 min; the third is invited when it comes |
| a change in a group with nobody else in it | never counts, and every later one is refused | counts at once |
| a contact away for a day, 1 message waiting | 150 datagrams | 138 (hours 2 to 24) |
| … 20 messages | 2 100 | 276, 124 kB |
| … 64 and more | 5 400, 2.4 MB | 276, 124 kB |
| … 20 messages of 10 000 characters | 3 700, 18 MB | 276, 1.8 MB |
| one message, a contact away for 60 days | 8 646 datagrams | 1 566 |
| one more message to a contact that is away, with 1 000, 2 000, 3 000 waiting | 7, 19, 28 ms | under 1 ms |
| ten idle minutes with as many waiting | 0.6, 1.1, 1.6 s of CPU | 3, 3, 4 ms |
| a restart with as many | 0.5, 0.9, 1.2 s | 0.1 s |
| a message in a conversation where all is delivered at once, after 1 000, 2 000, 3 000 (both nodes) | 12, 37, 52 ms | 16 ms throughout |
| a member that missed more than 1 000 messages of an epoch | reads none of that epoch any more | reads the next, once it was encrypted again |
| a message of a branch that lost | lost unless the user sends it again | sent again by itself |
| an invitation that cannot be used | 146 failed attempts a day, nobody is told | both are told; one new invitation by itself |

### Findings while building it

1. **Two sides that both go more than 6 changes further while they are apart
   never meet again.** The engine rewinds 6 changes. Two admins who are cut
   off from each other, each with a member that confirms, and who both change
   the group more often than that, stay on two branches for good; both sides
   say `Ok`, and only the counter `epoch_mismatch` knows. Not new, and not a
   matter of the outbox: it is P5.4's (sync), at the latest P8's. The random
   histories keep each admin to three changes past the last state both had.
   (An admin who comes back after days into a divided network, histories 54
   and 1340, is the likely case.)
2. **A change made twice** (R-14, since Phase 3): the fanout of a commit the
   engine drained from its queue did not name the queue entry, so a restart
   before the first answer left the entry there. Found by reading; row OB3.
3. **One frame that asks is not enough.** The first version asked an absent
   peer with its oldest frame only. If that one is a message the peer cannot
   answer yet, everything stops for good. Now another frame goes with it,
   each in its turn, and a peer that can do nothing with a frame yet says so.
4. **"Not yet" was sent and not understood** for a day of tests: the decoder
   refused an empty list. The peer was heard all the same, so nothing failed;
   found while the document was written. OB19 and OB24 now ask every node
   whether it got anything it could not decode.
5. **A message written after "remove Carol" reached Carol** if the removal
   failed later, or if the engine drained the message from its queue before
   the removal it made again. Found by thinking about OB8. Now the engine is
   held to the list of readers from the first encryption on; row OB18.
6. **A KeyPackage for two invitations.** A device gives a peer two KeyPackages
   and then repeats one. A third invitation at the same time got a used one,
   and the Welcome was of no use. The node now sees that it has it already
   and asks again. The device repeated also one that an offer to join anew
   had been made of: the inviter's engine refused it 8 times and gave up
   (history 56). It is now given out once.
7. **A commit given up after 14 days left its member behind** for good: with
   keys renewed by themselves an absent member needs every one of them. A
   commit stays owed to whoever is still in the group; only members that left
   or are refused are given up. Found by OB11.
8. **`gone` was said of a message somebody had** (history 109): the delivery
   there had failed before (`left`), but not the frame. Who it failed at
   counts as `maybe`.
9. **An invitation that lost was forgotten by a node that slept**: the
   engine's schedule for it (5 s to a day) did not wake the node.
10. **An engine that never settles** (a member removed on a branch it does not
   follow) kept its node awake five times a second for ever (since Phase 3).
   After 100 looks without anything new it is looked at more and more seldom,
   down to every 10 minutes; row OB20.
11. **A withdrawn message split a group for good** (histories 1045 and 1119):
   Dave had it, Alice and Carol never got it, and since two members had
   written in that epoch only for Bob and Dave, the two sides weighed the
   branches differently: four changes in all, everybody online, and no way
   back. What the engine's rule needs is that everybody has some message of
   each author of an epoch, not each message; so an empty one takes the
   place. Row OB25, which without it ends split.
12. **The first seconds of a search** (the first expert's finding on the
   stand): the router has no tunnels yet, the answers are zeros, and the
   request was tried again after five minutes: seen after 425 s. The keeper
   now tells "nobody could be asked" from "nobody answered"; row BX17, 124 s.
13. **A member far behind took the shorter branch and stayed there**
   (history 1944, about one run in fifty of it: keys differ from run to
   run). Alice's branch had three changes, Bob's two. Carol, three changes
   behind the fork, got it all at once. Her engine weighed both from the
   oldest rival it still kept, five changes back, so messages of their common
   past counted; but a message counts only up to five epochs below a branch's
   tip, and so the last talk they had all had counted for the shorter branch
   and no longer for the longer one: one point more, a tie, and the shorter
   one won. Everybody else had weighed from nearby. All messages were there,
   everybody online, and she read nothing more until somebody would change
   the group. ADR-022 promises the same branch for the same messages. The
   host now has a parked branch that goes further than its own weighed once
   more from the tip reached, where the rule has no such gap; row OB26 meets
   the case in two histories of three. In the engine itself it is a matter for
   the next patch of the fork (P5.4).
14. **Each message made the next one dearer**, also when everything was
   delivered at once: the engine's own messages stay `Sent`, a state in which
   it looks at each of them at every step. New keys every 500 messages did
   not help, as first thought: it goes back six epochs. See "Waiting costs
   nothing" and "A message costs what the first one did" in the plan; the
   numbers are in the table above, the row is OB11.

### Mutations

58, each in a copy of the tree with a build directory of its own, run against
the rows named for it: 57 killed. Nine of them lived at first and got a row,
or a sharper one: the order of messages and changes (two), a KeyPackage for two
invitations, the readers the engine is held to, a longer branch weighed again
and again, and others. The one that lives:

| Mutation | Why it lives |
|---|---|
| a change that is withdrawn holds up the rest | what stands behind it is looked at when the pending change ends, and every minute anyway |

### Local runs (2 cores; before the first CI run)

| Run | Result |
|---|---|
| every test of the workspace, debug build | 384 pass (CI runs one more, of root's file permissions), 28 min with a campaign beside it; clippy and formatting clean |
| random histories (OB19), fresh seeds | 351 on the final library: none red; nor any of 40 repetitions of history 2003 and 94 of history 1944, which had been red. The campaigns before, about 1 150 histories, found findings 6, 8, 11 and 13 and two limits of the generator |
| the stand of Phase 4 (`crates/ci/p4-stand.sh`) with this node and the router of the present fork | exit 0, every stand up at its first attempt, 68 min (a run before it got no tunnels: the router had been built here over older object files): S1 … S11, the `els` modes, TS1 … TS23, TN1 … TN8, SD1 … SD11, RD1 … RD9, NE1 … NE9 PASS |

One criterion of OB19 was wrong and was corrected before any CI run: what an
author wrote after it had been told that Dave could not be removed is for him
too (history 2003).

### CI run of record of P5.2

[51668638441](https://github.com/kidulinim/inim/actions/runs/51668638441) (`build-core`)
on `69a01a3`, read from `ci-evidence` (`core/51668638441-1`,
`p4/51668638441-1`), success at the first attempt:

| Job | Result |
|---|---|
| core | C1–C9 ok, 385 tests, 0 failed; the MSRV build, formatting, clippy, the vectors and the release build success; every row OB1 … OB26 and BX17 ok |
| p4-stand | P1–P15 ok, the stand at its first attempt, with this node |

What its rows measured:

| Row | Value |
|---|---|
| OB4 | a member away for three days was in all three groups within 21 min of his return |
| OB12 | 2 000 messages to a contact that is away: 65 encrypted meanwhile, all read 130 s after its return |
| OB13 | an absent contact gets 138 to 276 datagrams on the first day from its second hour on, then 24 to 48 a day |
| OB19 | 8 random histories, 295 messages, 28 withdrawals, 82 changes: 77 applied, 5 failed with their reason |
| OB20 | an engine that never settles: 9 wakes in the first hour, 6 in the second |
| OB21 | 12 searches at once: at most 8 operations at a time, all placed within 39 min, the own box read after 38 s |
| BX17 | no floodfill to be reached for the first 20 s: the request is seen 124 s after the search began (425 s before) |
| DL2, 180 messages to a contact that was away | all read 20 s after its return without loss, 95 s at 10 % loss, 415 s at 30 % loss and 1.5 s one way (P5.1: 10 s, 11 min, 29 min) |
| DL21 | 72 to 92 wakes in an hour for an absent contact |

## P5.2b — one conversation a contact, kept events

**Status:** **complete** 2026-12-25 (second expert), on P6.1; CI run of record
[51725210865](https://github.com/kidulinim/inim/actions/runs/51725210865).
It closes no row; P6.2 builds on it.

### What changed

| Part | Change |
|---|---|
| `inim-core` | migration `0014_conversations_events.sql`: `conversation`, `events` |
| `inim-node` `node/conversation.rs`, `db/conversation.rs` (new) | which group is a contact's conversation; closing it; `Node::conversation_with`, `is_former`, `former_conversations` |
| `inim-node` `db/events.rs` (new) | an event's row on the connection that writes its state; `NodeOptions::event_row`, `Node::take_numbered_events` |
| `inim-node` `node.rs`, `node/delivery.rs`, `node/changes.rs` | nothing is written, sent or changed in a former conversation; the events of messages in their transactions, with group and `app_event_id`; no `Message` for INIM's own payloads |
| `inim-node` `node/revoke.rs`, `node/rotation.rs` | findings 1 and 2 |
| `inimd` (`node_api.rs`) | `message.invalidated`, `message.restored` and `message.not_delivered` name `group` and `app_event_id` |

### Findings while building it

1. **A contact added again could not be written to after a restart** (on
   `main` since WP4 patch D10.1). The end of the old access is an order to the
   router: forget the key for this Destination (A6). If the node stopped
   before the router had answered, the order went out again at the next start,
   after the keys of the lane, and a contact that comes back from the same
   Destination has its new key in that very place. The router forgot the new
   one: nothing of mine reached the contact any more, as long as the program
   ran, and sometimes only after the address record it still had was too old.
   The new key now follows the order. Rows FC2, FC3.
2. **A key change that a crash had delayed went to the old conversation.**
   The key an invitation carries is replaced right after the new conversation
   is there. After a restart the node looked for enrollments that still lack
   that, found the contact's first one too, and began in the group of that.
   Before this patch the other side took it there; with a closed conversation
   it would never have come, and after a day the contact would have fallen
   silent. It begins in the contact's conversation now. Row FC2, and BX16,
   which looks again two days later.
3. **A message sent again after its branch lost stayed "invalidated"** for the
   application: the node told that it was gone and not that it was back.
   `MessageRestored` now comes with the new encryption (rows OB8, OB9, OB25
   through EV1).
4. **What had waited failed for the wrong reason:** agreeing to a contact that
   asks again revokes its old access first, and texts that waited said
   `access_revoked`, as if the user had removed that person. The conversation
   is closed in the same transaction as the access, and they say
   `conversation_closed`.
5. **Events of messages that were lost while the node was down** were put
   right in the database at the next start, and nobody was told. They are told
   then.

### Mutations

22, each in a copy of the tree, run against the rows named for it. 19 killed;
one of them lived at first (a message lost with its branch, marked and kept,
of which nobody was told), and the simulator now holds what a node told
against what it kept. Two showed a second lock where one is enough (a profile
and new keys for a former conversation), and those locks were taken out. The
one that lives:

| Mutation | Why it lives |
|---|---|
| a frozen message may leave for a former conversation | the closing leaves none; the lock is for what the engine makes by itself when something late comes in |

### Local runs (2 cores; before the first CI run)

| Run | Result |
|---|---|
| every test of the workspace, debug build, on P6.1 | 432 pass (CI runs one more, of root's file permissions), 24 min; clippy and formatting clean |
| the rows FC and EV repeated, optimised build | 12 of 12 rounds |
| random histories of contacts (BX16), 200 seeds, each looked at again two days later | none red |
| random histories of the outbox (OB19), 121 fresh seeds, with the check of the kept events at the end | none red |
| parts `wp4`, `box`, `wp5b` of the stand with this node and the router of the present fork | exit 0, every stand up at its first attempt, 75 min with the build: SD1 … SD11, SB1 … SB10 (SB8: a contact removed on one side and added again), NE1 … NE9 PASS |

## P5.3 — the pace of delivery

**Status:** **complete** 2026-12-26 (second expert), on P6.2a and F-14; CI run of
record [51812659886](https://github.com/kidulinim/inim/actions/runs/51812659886)
on `a5f3fb6`. No criterion changed after it. It closes AC-P5-D06 and with it
AC-MVP-05.

### What changed

| Part | Change |
|---|---|
| `inim-node` `pace.rs` (new) | the round trip to a contact, the wait for an answer, the window |
| `inim-node` `answers.rs` (new) | what is owed as `ACK`s; one for all there is to say |
| `inim-node` `link.rs` | waits, window and early repetition from `pace.rs`; the ways a frame is given up count time as well as attempts; messages that say how to reach a device go first |
| `inim-node` `link_model.rs` (new, tests only) | a model of an I2P path without engine and database |
| `inim-node` `ways.rs` (new), `inimd` `node_host.rs` | `info.node.ways`: round trip, copies and losses of the way to each contact, for the job `real-net` (row PC11) |
| `inim-node` `node/hello.rs`, `node/enroll.rs` | `HELLO` between the two ends of an enrollment; a limit for resets that grows |
| `inim-node` `node/delivery.rs`, `db/rotate.rs` | a new client key and a new address wait in no queue; finding 12 |
| `inim-node` `node.rs` | an invitation that lost is looked at in the start (finding 18) |
| `inim-transport` `tests/stand_wp4.rs`, `stand_netdb.rs` | the made-up requesters of SD8 to SD10 look for a link for up to a minute (finding 13); TN6 waits up to 5 s for the counter it reads |

No migration, no change of a format: a node of before talks to a new one.

### Before and after

The frame layer alone, on the model of a path (`src/link_model.rs`; its
parameters are at the top of that file), both of the same day on one machine.
R: round trip.

| | R | before | after |
|---|---|---|---|
| a text a minute: datagrams for each | 0.5 / 1.5 / 3 / 6 / 12 s | 1.06 / 1.11 / 1.74 / 2.23 / 3.02 | 1.12 / 1.10 / 1.10 / 1.11 / 1.10 |
| the same, 10 % lost: 95 of 100 are there after | 0.5 / 1.5 / 3 / 6 / 12 s | 3.6 / 4.1 / 5.2 / 8.7 / 15 s | 1.6 / 4.3 / 7.8 / 15 / 35 s |
| 1 000 that waited, all known to be there | 0.5 / 1.5 / 3 / 6 / 12 s | 102 / 263 / 477 / 719 / 1 035 s | 43 / 51 / 102 / 167 / 307 s |
| the same, 10 % lost | 0.5 / 1.5 / 3 / 6 / 12 s | 247 / 413 / 466 / 740 / 1 097 s | 48 / 83 / 157 / 331 / 625 s |
| 200 kB, 10 % lost | 0.5 / 1.5 / 3 / 6 / 12 s | 10 / 13 / 17 / 24 / 35 s | 10 / 15 / 24 / 23 / 35 s |

Two things did not get better. On a way of 3 s and more a text that was lost
comes later than before, because everything was sent again after 3 s whether
lost or not: that is what the two to three datagrams for each text bought. And
a long message takes as long as it did: what limits it is the way.

Whole nodes on the simulated network (rows PC4 … PC9, the same tests run with
the old pace):

| | before | after |
|---|---|---|
| 20 texts, 0.25 / 1 / 2 / 4 / 8 s one way: datagrams | 20 / 20 / 40 / 52 / 61 | 20 each |
| 300 texts to one who comes back, R 3 s | 126 s, 504 datagrams, 504 `ACK`s | 36 s, 313, 78 |
| the same, 10 % lost | 164 s, 520, 489 | 49 s, 335, 86 |
| six random histories, 1 045 messages to two others each | 4 710 datagrams, 4 218 `ACK`s | 3 014, 2 047 |
| a text written during 5 min without a network, there after its return | half 119 s, 95 of 100 472 s | half 18 s, all 43 s |

And on real routers (WE11 of the stand's part `wp6`): the inviter says yes and
its `inimd` is killed at once; the new conversation is there 200 s after the
start before (run of record of WP6), 34 s now (local run).

### Findings while building it

1. **One lost message stopped a whole conversation for minutes.** The rule for
   a silent peer (p3-binding §6) holds everything back while the peer has said
   nothing since the oldest frame left last. Each time the oldest frame was
   sent again the peer counted as silent, for as long as that frame's wait,
   which doubled. With one datagram in three lost, 1 000 messages took an hour
   and 40 minutes on the model; now 5. A peer heard since the attempt before is
   not silent.
2. **A device that started again with a new key was cut off by its own texts**
   (found by the first expert, who wrote the row; on `main` since WP4). The
   invitee had taken the new client key, had not published it, and stopped.
   After its start the inviter can answer nothing until it hears "the new key
   is in use". The invitee wrote texts, heard nothing, took the inviter to be
   away, and that message stood behind the texts: 11 to 18 minutes. What says
   how to reach a device goes ahead of everything now. Row RT6.
3. **The same with a new address, and worse.** Texts for somebody who is away,
   then the lane moves: a contact takes nothing but the new card from an
   address it does not know, and the card stood behind the texts. A peer that
   is away is asked every ten minutes with the oldest message and one other in
   turn, so the card was the last to be tried: 70 minutes after the contact's
   return with 10 texts waiting, more than a day with 100. Now the first
   question carries it. Row CU6.
4. **An enrollment stood still after a restart** (the first expert's finding 1
   with WP6; on `main` since WP4). A contact's router holds a session with a
   device that has started again for two to four minutes, and what it sends
   goes there. Contacts have said `HELLO` for that since patch D3; the two
   ends of an enrollment were none yet. Row PC7.
5. **A request on the real network was there after 14 minutes** (his row RN8):
   whatever lost its first datagrams, the next left ever later, the ninth
   after 6.4 minutes. While an enrollment is young it is asked at least once a
   minute. Row PC10. Why they were lost is not known yet; finding 13 is one way.
6. **A pace that only follows clean answers never learns that a way has become
   longer:** every unit leaves twice, none can be measured (Karn's rule), the
   wait stays too short. On the model a way that went from 1 s to 8 s kept
   sending everything four times for good. A second answer to the same frame
   says that it had not been lost, and is measured.
7. **Counting attempts is no measure of patience once they follow the way.**
   Six attempts were three minutes, and became seven seconds. Everything that
   gave up by them takes the time as well. Row PC6.
8. **"I have nothing of it yet" was asked again as fast as the way allowed:** a
   message ahead of its Welcome brought 36 answers in four minutes. Rows OB24,
   OB26.
9. **An `ACK` that says again what was said before kept saying what had been
   said weeks ago,** to a contact that wrote once a week. Two minutes now.
   Row PC3, OB17.
10. **A `HELLO` was still on its way to somebody whose access had just been
    taken**, and the router refused it (E8 in the random histories CR7, CR10).
    It is forgotten with the access.
11. **The first message to a contact and a `HELLO` had the same place in the
    queue,** which nobody noticed until a message could go first as well: then
    one waited for the other without end after a crash (row RT4). Each has its
    own.
12. **What a removed member wrote could be `received` for ever** (random
    history 71007; not new, the node of before does the same). It had been
    removed on a branch that lost; somebody who held its texts went on by the
    other branch, three changes further, and could never read them, but said so
    only after more than five. In a quiet group that never came. Now the
    author, who is out and sees the other further on than it ever was, waits a
    minute and reports them as not delivered (`not_a_member`). That it learns
    of a removal at all when nobody kept its branch is still P5.4's. Row DL16.
13. **A Destination is not to be found for half a minute in ten** (the stand,
    run 51747309543 of patch P6.2a: SD9 "the link did not resolve"; nothing in
    that patch had to do with it). In the routers' logs the link's tunnels
    were built at 07:59:40. Its LeaseSet ends ten minutes later; a floodfill
    drops it 51 s earlier (i2pd's `LEASE_ENDDATE_THRESHOLD`), both did at
    08:08:53 and 08:08:55. The router builds the next tunnels 570 s after the
    old ones or up to 15 s later (`TUNNEL_RECREATION_THRESHOLD` 90 s of 660),
    so not before 08:09:10, and only then there is a new LeaseSet. The row
    looked at 08:09:10 to 08:09:13. On the stand the link had one inbound
    tunnel. Tunnels that were built together are replaced together, so an
    enrollment or link Destination, which has two, will mostly do the same on
    the real network, and a lane until its tunnels are of different ages.
    Whoever has the LeaseSet already notices nothing; a stranger with a fresh
    link, or a contact that has just started, finds nobody and tries again.
    The row now asks for up to a minute. The gap itself is the router's; the
    first expert found it in the same logs and closes it with fork patch
    `0033`.
14. **The simulator took a node for idle that had something left to do.** What
    was written on a branch that lost goes again 30 s after the group settled;
    a node in those 30 s, with nothing on its way, said it was idle, and a row
    that asks right then found the message only `received` (OB8, 4 times in
    about 400 runs; half a minute later it was there). The node says so now
    (`Node::is_idle`, used by the simulator only).
15. **A text written while there was no network came up to eight minutes after
    it was back** (row HD2 of F-14: 36 s to three minutes there). Neither
    node is told that the way is back; each asks ever more seldom. After five
    minutes without a network half of the texts were there 119 s after its
    return, 95 of 100 after 472 s. A contact that went away less than an hour
    ago is asked once a minute now: 62 s at most, row PC12. It costs one
    datagram a minute for each such contact, for many together one in 4 s.
    With questions a minute apart something new for the contact met the old
    rule "not again within 30 s" every other time (row DL4: 17 to 32 s instead
    of 15 at most), so that is 8 s now.
16. **After an absence the next text that was lost waited 48 s** (row HD2 on
    the local stand; found before the first CI run). What had waited was sent
    many times by the time the contact is back and answers it. After a new
    session nothing is measured yet, and an answer that came only after
    several attempts doubled the first wait for each of them. On a way
    already measured such an answer could count as one that took as long as
    the absence. What the contact missed while it was away says nothing now,
    the first wait is doubled once at most, and two of the times a frame left
    have to be as far apart as its two answers. HD2: 3 to 6 s. Rows
    `pc1_the_wait_after_an_absence`, `pc1_two_answers_of_many`.
17. **After a restart what others write arrives a minute later than what one
    writes oneself** (row HD1 of F-14; as in P4, not changed here). Bob
    starts again: his texts reach Alice after 25 s, hers reach him after 61 s.
    Her router goes on with the session of before until his `HELLO` makes it
    forget it, and the `HELLO` waits for the lane's first E3: the router has
    read the published list back from a floodfill, 36 s of the 61. His texts
    already carry the list. For P5.5, together with what is handed over
    before the lane is open.
18. **An invitation that had lost was forgotten by a start** (seed 91007 of
    OB19, one run in six; older than this patch, the seed never met it with
    the pace of before). The engine wants a new KeyPackage of the person
    invited; the node was asking for it, stopped, and after its start looked
    at such invitations only in its first upkeep, a minute later, and for
    that alone it did not wake. In a quiet group the person was never in, and
    the change said "waiting" for ever. It is looked at in the start itself
    now. And while such a KeyPackage was asked for, the node woke once a
    second, for as long as the person was away: 1 866 times in half an hour,
    96 now. Row OB27.
19. **One message in one history stays `received` for ever** (seed 92019 of
    DL16, every time; none of the other 1 054). *Explained 2026-12-25 with
    P5.4:* nothing is wrong with the message. The group is split for good:
    three members were at epoch 8, two at 11, and they had parted after epoch
    1, seven changes ago on one side and ten on the other, more than the engine
    goes back (P5.2, finding 1; the random histories keep two admins from it,
    but not a change of keys). Whoever held it could neither read it nor say
    that it never will. P5.4 finds such a split, tells both sides and gives
    them a way back; row DL16 takes such a message for settled where both are
    told, and seed 92019 passes, as does 4027, another one of the kind.

### Mutations

56, each in a copy of the tree, run against the rows named for it: all
killed. Four lived at first. A new client key that went along with the next
question to somebody who is away, and not at once, passed: in RT6 a `HELLO`
leaves at that moment anyway and takes it along. Nothing noticed when a unit
from before an absence was measured as if it had been on its way for an hour,
nor which of several times a frame left was taken for the one answered. The
unit rows `pc1_what_the_way_needs`, `pc1_units_of_before_an_absence` and
`pc1_two_answers_of_many` do; RT6 wants the contact whole 15 s after the key is
published now, not 60.

### Local runs (2 cores; before the first CI run)

| Run | Result |
|---|---|
| every test of the workspace, optimised build, the code of this patch | 486 pass, none fails (CI runs one more, of root's file permissions), 45 min; every name of C1 and every line of C8 there; clippy and formatting clean |
| random histories, a seed at a time: the outbox (OB19), deliveries (DL15, DL16), contacts (CR7, CR10, BX16), ways that change (PC9), faults (V1) | 1 055 of them, three red: findings 12 and 18, mended, and 19, open. Seed 91007 24 times since: none red |
| the stand with the fork of `972749d5` (patches to 0036) and this node: parts `wp4`, `wp5b`, `wp6` | every stand up at its first attempt: SD1 … SD11, NE1 … NE9, WE1 … WE13, WA1 … WA5 PASS. Part `hidden` had not ended when this was written; HD1 … HD3 PASS on `eb80e489` with the fork of then |

## P5.4 — sync

**Status:** **complete** 2026-12-28 (second expert), on P6.2b, fork patches
0034 … 0036 and TU15; CI run of record
[52363511168](https://github.com/kidulinim/inim/actions/runs/52363511168) on `a71a6d7`,
which contains it and findings 18 and 19. It closes AC-P5-D07.

### What changed

| Part | Change |
|---|---|
| `inim-core` migration 0017 | `group_log`: what went through a group of three or more, as it came; `group_left`: who is no longer in it, since when; `group_rift`: members whose copy and mine do not come together |
| `inim-wire` `sync.rs` (new) | the bodies of `SYNC_REQ` and `SYNC_RESP`; vectors, malformed inputs and an independent decoder for both |
| `inim-mls` `lib.rs` | of each message opened or made: the epoch it says it is of, and the name of the state whose key it was opened with; a door for changes that would make older messages unreadable |
| `inim-node` `db/sync.rs`, `node/sync.rs` (new) | the log, comparing, asking, answering, rifts |
| `inim-node` `node/changes.rs` | `Node::bring_back` |
| `inim-node` `node/delivery.rs` | the word that a message is withdrawn goes to all who might pass it on; a text to somebody who says I am out fails at once |
| `inim-node` `node.rs` | after a rejoin only what was said since the two sides parted is marked lost, and mine of it goes again |
| `inim-mls` `host.rs`, `inim-node` `node.rs` | an invitation that came before the change that removed this device is joined once that change is there (finding 10) |
| `inim-node` `node/enroll.rs`, `node/dests.rs` | no answer to an enrollment request at a Destination that has no credential for its sender any more (finding 16) |
| `inimd` `node_api.rs` | events `group.rift`, `group.mended` |

A node of before drops both frames as unknown to it and lacks what it lacks;
nothing else on the wire changes. A database of before gets the tables empty.

### Before and after

The same rows with nobody asking (`before`), and as they are.

| | before | after |
|---|---|---|
| 27 texts and 9 changes, their author gone (SY1) | 0 of 27 after an hour | 27 after 80 to 155 s |
| a text that one member missed who was there, its author gone (SY1) | never | 54 to 148 s, unasked |
| 120 texts and 30 changes, three days later, 20 % loss, the author gone (SY6) | 0 of 120 after two hours | 120 after 150 to 240 s, in 5 or 6 questions |
| a start; the author of three texts is gone (SY7) | never | 19 to 31 s after the first member is heard |
| a text of an epoch whose change is gone with its author (SY7) | never opened | 32 s |
| removed while away, whoever did it is gone (SY2) | not known after an hour, and nothing of what was said before | known after 149 s, with what was said before |
| removed, with a change of one's own at that epoch (SY2) | not known after two hours, the text hangs | told after 4 to 5 minutes, the text has failed |
| two sides apart for good, 6 and 6 changes and more (SY3) | both say `Ok` | each member is told, with whom, and which side leads |
| invited on the side that lost (SY3) | nothing in five days | told within an hour of its first text, else in one to two days |
| an invitation that comes before the removal (SY3) | never joined | joined 2 s after the change |
| two texts by somebody who is gone and 14 changes sent at once by somebody who is there (SY12) | the texts never | all of it 17 s after the first word, 3 s of them to ask twice |
| what it costs: 360 texts among ten in two hours, 5 % loss (SY5) | 7 473 datagrams, 2.0 MB | 1 383 to 1 504 more, 0.29 MB (4 a text) |
| the same ten in four silent days (SY5) | 0 | 42 datagrams, of all ten |

### Findings while building it

1. **What a comparison names decides whether it ever ends.** A log that is cut
   by time is cut at each member at another moment, so two logs always differ
   at the edge. The first design would have asked for the oldest message of
   one from the other for as long as either had it. The epochs of MLS have no
   such edge: only the last five count, and nobody forgets the ids of those.
2. **The state of a group has a name already**: the 8 bytes each `ACK` carries
   since Phase 3. Taken from the key a frame was opened with, it says of every
   frame on which branch it was made, and of a row of changes the way a copy
   came. So where two copies parted is known exactly, and nobody has to guess
   from how long they have been apart.
3. **The engine goes back 5 changes, not 6** (P5.2, finding 1 said 6). Two sides
   5 and 9 changes from where they parted come together, 6 and 6 do not (row
   SY3).
4. **A copy cannot go back behind the state it came with.** Who was invited on a
   branch that then lost stays there after a single change of the others, if
   whoever invited it is gone and nobody invites it anew. Nothing said so. The
   members of the other branch do not know it at all and refused to answer;
   that nobody knows it is what it is told now (rows
   `sy3_invited_on_the_wrong_side`, `sy3_and_says_nothing`).
5. **Who is behind on the way of another looked like a split to that one**: the
   first version told both. Row SY6 (`sy6_too_far_behind`) found it.
6. **A member who came later than one fell behind has nothing for it**, and the
   first version told the user at once that nobody could help. It asks all it
   reaches first (row `sy6_one_who_came_later`).
7. **Somebody who is removed and has changed the group itself at that very epoch
   cannot be convinced by what it sees**: one change against one. That
   everybody went on behind the other is written with keys it does not have.
   P5.1's finding 10 hoped that the changes up to the removal would do; they do
   when it only wrote. Otherwise it is told by the others, twice, five minutes
   apart, because the first word can come from one who has not seen its branch
   yet.
8. **A withdrawn message came back**: whoever had it gave it to those who had
   been away. The empty message that stands in its place (ADR-021 item 12)
   says now which one it was.
9. **A contact whose access was taken has the group's messages again**, from the
   others: revoking ends what is between two and takes nobody out of a group. It
   was said to do more ("it stops at my first change in that group"), which was
   true only while each author was the one source of what it wrote. The warning
   and the specification say so now (§7.9; row SY11).
10. **An invitation that came before the removal it follows waited for ever.**
    To bring a member back is two things, a change and a Welcome, and they
    travel by themselves. With the change first the Welcome is joined at once.
    With the Welcome first it is an offer to give up a copy that still works,
    which needs its user's word; then the change comes, there is no copy left
    to give up, and the engine refuses that word (`InvalidTransition`). Its own
    session looks at such offers again; ours never did. It is as old as rejoin
    offers are (Phase 3), and sync makes it likelier, since a change can now
    come from anybody at any time. Found by a mutation that ended in a red row
    for another reason than expected (rows `sy3_the_invitation_first`,
    `sy3_taken_back_meanwhile`).
11. **"It was asked a minute ago" is no reason not to ask, if there was nothing
    to get then.** The first version did not ask a member again within ten
    minutes of a comparison that brought nothing. Two members who had just
    found that they have the same are such a case, so a text that could not be
    opened waited for the next round, up to two minutes, and not half a minute.
    A mutation that no row noticed showed it (row `sy7_a_held_one`).
12. **"Nobody has it" was said while one was only away.** With the author of a
    change asleep the others were taken for all there are, and the user was
    told within minutes to have itself invited anew. Whoever is away has a day
    now (row `sy6_too_far_behind`).
13. **A split was over only for those who saw the other in the very same
    state.** Who is brought back and takes some changes more to catch up is on
    the way of the others at once, but none of them noticed: it stood in their
    list until the next look, a day or two later. One run in 250 of row SY3 was
    red for it (row `sy3_back_and_behind`).
14. **Who came back to more than five changes lost the messages of whoever was
    gone all the same.** The changes came from their authors within seconds of
    the first contact, the question for what is older 15 to 30 s after it, and
    by then those messages could not be read any more. Two of 120 random
    histories were red for it, the same two each time; nothing written before
    had both in it, authors who are there and authors who are gone. A change
    waits now until it is known that nothing older is lacking (p5-plan §8, row
    SY12); the histories are among those that every run goes through.
15. **What waits in the engine is tried once for each state of the group and of
    its branches.** A change that had waited at the door was not tried again
    when it opened if nothing else had happened. Then a device had it, said so
    to the others, so nobody gave it again, and it stood still: after a start,
    where nothing says any more what had waited (one run of one history in 70),
    and where the change was made on a branch that this device was yet to go
    over to (history 285, nearly every time). The note of what was tried is
    taken back now, as the engine's own bench does it, for what waited and,
    after a start, for all that is not opened (row `sy12_a_start_meanwhile`,
    history 285 in SY10).
16. **CR5 of Phase 4 was red in one run of fifteen, on `main` as well** (9 of
    150 runs of `eb80e489`). A `HELLO` at an enrollment Destination is answered
    after a moment, to take other answers along; if the enrollment ended within
    that moment, the answer went to somebody for whom that Destination had no
    credential any more. The transport refuses that, and the row allows no
    refusal. Nothing came of it for the user. The node knows now what each
    Destination holds and sends nothing past it (`enroll_over`): 0 of 150.
17. **Not touched: the engine's own window** (P5.2, finding 13). The host looks
    at a parked branch once more, as before; a patch of the fork for that alone
    was not worth another tag.
18. **A split was told that was none, while the other side had not got everything
    yet** (found by L1 on 2026-12-28, after the run 52263392363 was red in
    `sy3_not_told_too_soon`; that run's patch did not touch the program). Whoever
    cannot go over itself waits five minutes for the member who can, and those
    were counted from the first comparison, also when that member still lacked
    the changes it was to follow. With them four minutes late and the next
    attempt two minutes after that, two runs of 60 told Carol of a split and
    took it back a minute and a half later; with them twelve minutes late, four
    of six. The answer to a comparison says whether the other lacks something.
    While it does, the five minutes do not begin, and a split is told after half
    an hour of it at the earliest (`SYNC_UNEVEN_MS`): 0 of 60 with each delay. The
    row has both delays now.
19. **"I do not know you" was said by somebody who knew nothing** (found
    2026-12-27, with P5.5; row OB14 was red in 4 runs of 80 for it). Whoever is
    asked about a group it is not in answered as it does to a stranger. Said
    twice, five minutes apart, that was taken for "you were removed": the user
    was told so, and texts to that member failed (`not_a_member`). It happened
    to a member whose invitation was not there after five minutes (its inviter
    had gone, or the first one was of no use, OB14), and to one that joined
    while somebody was away whose way to the change was gone. Whoever cannot
    tell says that now (ADR-021 item 14, row SY13): OB14 0 of 60. A first remedy
    on the side of the asker (`l3/ratchet-keys-3`, 2026-12-28) covered only the
    member that had not joined yet, and is gone; its row `sy2_not_there_yet` stays.

### Mutations

62, each in a copy of the tree, run against the rows named for it: all
killed. Twenty lived at first, and rows were written or sharpened for them:
that the asker who has more is asked in turn; that a member who said nothing is
asked when it is heard; that one that names what it does not send is left
alone; that nobody is told too soon that it was removed, that there is a split
or that nobody can help; that a copy that began on the branch that lost cannot
go back; that what was said before a split is not marked lost; that only an
author withdraws; that a frame that never left is not named; that two logs of
the same length may differ; that whoever brought a change is asked at once.
Writing them found findings 10, 11 and 12, which no row had asked about.

### Local runs (2 cores; before the first CI run)

| Run | Result |
|---|---|
| every test of the workspace, optimised build, on `972749d5` | 551 pass, none fails (CI runs one more, of root's file permissions); every name of C1 and every line of C8 there; clippy and formatting clean |
| every row that works with groups, contacts or lanes, three times each, on `eb80e489` | 666 runs, none red. Four passes before this one found what a single run had not shown: findings 13 and 16, a group of three that became one of two and stood still (row `sy12_two_of_them_by_then`), and two rows that were red by chance for what they asked (DL11, SY2) |
| random histories, a seed at a time, on `eb80e489` | sync (SY10) 678, five red: findings 14 and 15, and a text of a branch that lost, which the row had counted; none of the last 242, of which 101 on the code as it is. The outbox (OB19) 61, deliveries (DL15, DL16) 62: one red, seed 4027, a split as in finding 19 of P5.3, now taken for one |
| the stand with the router of F-14 and this node: parts `wp4`, `wp5b`, `wp6`, `hidden` | exit 0, every stand up at its first attempt: SD1 … SD11, NE1 … NE9, WE1 … WE13, WA1 … WA5, HD1 … HD3 PASS, and `wp5b` as before |

## P5.5 — receipts, faults

**Status:** **complete** 2026-12-29 (second expert), on P6.3 and fork patches
0038 to 0041; CI run of record [52448860439](https://github.com/kidulinim/inim/actions/runs/52448860439). It closes
AC-P5-D04 (`READ`), AC-T-24 and AC-T-28; AC-T-12 and
AC-MVP-08 have their rows here and are closed with P5.6 on the stand.

### What changed

| Part | Change |
|---|---|
| `inim-core` migration 0020 | how far the user has read each group, whom that is told, what is still to be told; `delivery.read_at`; `withdrawing`: messages being taken back; `invite_in.again`, `box_search.again` |
| `inim-core` `storage` | `verify`: a database read page by page and as a whole through a connection of its own, while others have it open |
| `inim-wire` `read.rs` (new), `body.rs`, `frame.rs` | `inim.read.v1`; a `HELLO` that nodes of all versions can read; the version of a frame before anything else in it |
| `inim-node` `node/read.rs`, `db/read.rs` (new) | receipts |
| `inim-node` `node/protocol.rs` (new) | a contact of another version |
| `inim-node` `node/damage.rs` (new) | damaged databases and groups; one node on a profile |
| `inim-node` `node/enroll.rs`, `node/search.rs`, `node/standing.rs` | *again* |
| `inim-node` `node/hello.rs`, `node/dests.rs`, `link.rs` | nothing is handed over for a lane that is not open; `HELLO` when it opens; `Node::network_changed` |
| `inim-node` `node/delivery.rs`, `db/delivery.rs` | events for a text that waits and one that is taken back; taking back is finished at the next start |
| `inim-ipc`, `inimd`, `inim` | `messages.read`, `receipts.policy`, `again`; events `message.queued`, `message.withdrawn`, `group.damaged`, `contact.protocol`; what a list says of unread messages and of a contact's version; `inimd` stops a node whose database is damaged and says why |

A node of before shows no receipt and ignores one, reads the new `HELLO` as it
did, and drops nothing it took before. A database of before counts what it
holds as read.

### Before and after

The same on the code before this patch (`before`), and as it is.

| | before | after |
|---|---|---|
| one page of the engine's database spoiled, 41 pages one at a time (R-15) | in 33 cases the node opened and sent | 0 of 26 and, for the core's, 0 of 27 (DS1) |
| the state of one group cannot be read (R-16) | nothing is told; a text there "unknown group" | told once a start, `group_damaged`; invited again it works (DS4) |
| a contact of version 2 (R-17) | counted | told once, with its versions (PM1) |
| a text while there is no router (R-19) | `sent`; taken back "somebody may have it"; the contact is away after 45 s | `queued`; taken back it is gone; there 0.5 s after the lane opened (HL5) |
| after a start, a text of somebody whose router holds the session of before (R-20) | when the list has been read back, here 32 s | 0.8 s if a floodfill has the list 0.3 s after the opening, 3.7 s if after 2 s, 14 s if after 10 s (HL6) |
| another network, seven contacts away for 1 minute to 23 hours, a text for each | the last one after 55 s | 0.7 s (PC13) |
| 300 texts read one after the other | — | 7 receipts; read while the author was away: 3 (RC4) |
| a contact that removed me gives me a new invitation | remove it, then use it: if it never answers it is lost | nothing changes before its yes (AA1, AA2) |

### Findings while building it

1. **An error of SQLite that means damage came as any other.** `Storage::open`
   said `Integrity` for what its own check found, and passed on what SQLite
   itself called corrupt. It is one word now, or a node would have called a
   spoiled file "a database error" half of the time.
2. **The engine takes no invitation to a group it holds rows of**, readable or
   not. What the user would do to repair a damaged group (be invited again, add
   the contact again) failed for ever. Forgetting the group in the engine's own
   way (`forget_group_local`) does not help: after that it wants a Welcome that
   says when it was made, and ours carry no time. So the rows are deleted when
   the Welcome is there, and it is taken when it comes again.
3. **A text to a group that is none** was stored first and refused later, and
   stayed in the outbox for good. It is refused before.
4. **A `HELLO` too early is worse than none.** At an inviter that has not got my
   request yet it came from a stranger. It was refused there, and the row that
   counts refusals (RQ1) saw it. That one waits for the list as before.
5. **`HELLO`s of the opening and the proof must not meet**: when the list is
   read back within a second of the opening, two of them would be two resets.
6. **Forgetting that somebody is away costs.** The first version of
   `network_changed` forgot everything, so a hundred contacts that had been
   gone for days were asked as if they had gone a minute ago: six times the
   datagrams for hours.
7. **A start could have made the old contact the new one.** What an enrollment
   established just before a crash leaves behind is looked for among the
   contacts there are, and whoever asks a contact *again* has one all along.
8. **Taking a text back was not one step.** Killed in the middle, `inimd` left a
   text that would go to nobody, was in the list for good, and of which no
   event said that it was taken back. That it was begun is noted first now, and
   whether anything had left by then: the engine forgets that with the rest
   (rows OB29, EL2).
9. **A call to a node that has failed starts it once more** (since P6.2b, so
   that a cause that is gone needs nobody's hand). With a damaged database each
   call reads both files again, 10 ms a megabyte, and tells `node.failed` once
   more. Left as it is.
10. **A bench of its own has to say that its lanes are open.** Row C2 runs nodes
    over files, without a transport, and never did.
11. **A call that came while the node was ending was told that the profile is
    locked**, also when the node had failed. It is told why now.
12. **A text taken back after it had failed could still go** (found by L3 with
    P6.4). Its delivery kept the reason it had failed for, so "send it again"
    sent it. The node did that by itself too, when the branch it was lost with
    was selected again. Whatever is not delivered is `cancelled` when a text is
    taken back, the event is told, and `send_again` is refused
    (`message_withdrawn`, row OB30).
13. **The term of a public link had no upper limit** (found by L3): a number near
    2^64 ran over. It is ten years at most, else `link_lifetime` (row LK4).

### Mutations

84, each in a copy of the tree, run against the rows named for it: 77 killed,
twenty of them only after a row was written or sharpened for them. Seven live,
and each because something else does the same: what is read while receipts are
off is not noted, and would be forgotten when the next receipt is made; a frame
the contact has is taken from the queue twice; a node on a damaged database is
dead by two marks and hands out nothing by two ways; a frame to a lane that is
not open could count one attempt more; a request to a contact never lives as
long as its KeyPackage. One stands for a case no row can make: a receipt that
is lost with its branch, in a conversation of two. What came of it besides: two
pieces of code that did nothing were taken out.

### Local runs (2 cores; before the first CI run)

| Run | Result |
|---|---|
| every test of the workspace, on `a71a6d71` | 651 pass, none fails (CI runs one more, of root's file permissions); every name of C1 and every line of C8 there; clippy and formatting clean. OB29 was red in the first of two runs: it started Bob while a frame of the text was on its way to him (0.25 s of every 55), and he had it, as `maybe` said he might; the row lets a second pass now, as OB10 does |
| every test program of `inim-node` over and over, optimised build, on `6cf00e2f` | 179 runs of 27 programs, none red. Before that this is how P5.4's finding 19 was found, and 18 a second time |
| the stand with the routers of fork patches 0037 and 0040 and this node | parts `wp4`, `wp5b`, `wp6`, `hidden`: exit 0, SD1 … SD11, NE1 … NE9, WE1 … WE13, WA1 … WA5, HD1 … HD5 PASS. In NE7 the contact is heard before the list is read back, 16.6 s after the start, and gets no second `HELLO` |

## P5.6 — the rest of the MVP gate

**Status:** **complete** 2026-12-29 (second expert), on P6.5; CI run of record
[52547555944](https://github.com/kidulinim/inim/actions/runs/52547555944). It
closes AC-T-12, AC-MVP-08 and AC-MVP-10, and AC-T-27 but for a phone's
conditions (Phase 7). AC-MVP-09 is P6.6's.

### What changed

| Part | Change |
|---|---|
| `inim-core` `transit.rs` (new), `profile.rs` | the setting and its file `transit.cbor` |
| `inim-core` `core.rs`, `info.rs` | why a profile did not open (`Core::not_opened`, `info.unlock.failed`) |
| `inimd` `transit.rs` (new) | one keeper of the setting; `transit.get`, `transit.set` |
| `inimd` `router.rs` | the configuration and the running router have what was set; a router is ready only then; a look every 30 s sets it again |
| `inimd` `server.rs` | whoever is told `locked` is told why, if there is a reason |
| `inimd` `node_api.rs`, `agent_gate.rs` | `conversation_state` in `contacts.list`; not for an agent that may not see the conversation |
| `inim-node` `node/damage.rs` | a running node looks at its files by itself |
| `inim-node` `node/protocol.rs`, `db/protocol.rs` (new) | what a payload said of a contact's version outlives a start (`settings`) |
| `inim-ipc` | two methods, the reason `router_hidden`, `conversation_state`; all additions to version 1 |
| `inim` | `inim transit show`, `set`; `info` and `contacts list` say what is the matter |
| `crates/ci` | part `gate` of `p4-stand.sh`, check P19 of `p4-evidence.sh`, a fourth job of `p4-stand` |

No migration.

### Findings while building it

1. **A node on a spoiled database went on** (GF2, first run on the stand): both
   files of the engine's database spoiled under it, and 60 s later it ran and had
   acknowledged 43 of 46 texts. DS2 had shown that it stops at the first error of
   a database; it did not show that there is one. What a small profile uses fits
   into SQLite's memory, and is never read again. No text was lost by it (they are
   in the other database), but the next start would have found the state of every
   conversation gone, and on a server that may be months later. The node looks at
   both files by itself now (row DS7).
2. **`inim.db` damaged was told as "locked".** The log of events is in the
   database that does not open, so there is no event to tell it by. The reason is
   kept in memory and is in `info` and in each refusal.
3. **What a card said of its version was gone after a start** (GF4). Frames say it
   again each time; a card may be the only one for years.
4. **A conversation of two has one who may change it**, who invited. If the copy
   that halts is that one, nobody can help it, and it stays `forked`. Adding each
   other again is the way out, and `inim contacts list` says so.
5. **`recovering` never shows.** The engine passes through that state within one
   step. The word is in the API for the engine that stops there.
6. **A router that was told to relay to 1 tunnel at most has 2 after its next
   start** (found by reading; the first expert's review): the limit begins at 2.
7. **Row AA5 of P5.5 had a limit that was too short** (CI run 52379299286): two who
   look for each other by npub meet when one of the boxes is read, 50 to 70
   minutes after the last time, and the row waited an hour. 720 such pairs: all
   met, 11 of them after more than an hour, the last after 65.5 minutes. The row
   waits 90 now; the node is as it was.
8. **Row HL1 let Bob be heard at the wrong moment** (9 of 161 runs red): just as a
   repeat of the first `HELLO` left. His answer to it arrived, so Alice had heard
   him and needed no second one, which is right. The row waits a second more.
9. **Row SY2 of P5.4 kept a node away for too long** (about 1 in 80 runs red). One
   removed on a branch that is about to lose is told so after five minutes of the
   same answer. The row cut the other branch off for four, and what got lost
   needed up to a minute and a half more: he was told, rightly. Two minutes now,
   300 runs without a red one.
10. **How long a look at the files takes depends on what else the machine does**
   (DS7 red in 2 of 30 rounds beside other tests). One slow look put the next one
   off by a thousand times as much. The quickest of the last three counts now, and
   the row asks the node when it looks next.
11. **A split that was over stayed on the list** (`sy3_a_split_and_the_way_back`
   red once at the third expert's; 1 of 243 numbers, 1146 among them). Bob was
   told of a split with two who had been brought back and had not agreed yet,
   which was so. When they had, they compared with others, and he with others.
   In a quiet group nothing more happened: five hours later he still listed one.
   One who was brought back and is still listed is asked again now (ADR-021
   item 14); a split that nobody mends costs what it did (`sy3_who_meets_again`).
   Row `sy3_back_without_a_word`: without that the list stands as long as one
   looks.
12. **How soon damage is noticed depended on how fast the machine is** (GF2 red in
   CI run 52527936931, the first run of the part `gate` there). The look before
   the damage took some 125 ms there and not 30, so the next one came 125 s after
   it, and the node stopped 122 s after both files had been spoiled; the row
   allows 120. The size of the files says now when the next look is due (30 s
   here), and the machine only where it is ten times as slow as assumed.
13. **The stand's floodfill had not let go of him** (the same row, the same run):
   with the copy in place up to four texts, none of them acknowledged, were not
   there after 300 s. The row starts Bob's router twice within 7 s. The first
   one's handshake with `ff1` was cut off by its end; `ff1` keeps such an address
   on a list for up to 33 s and turned the next connection from it away ("already
   pending"), and his new router took `ff1` for unreachable for 4 min 45 s. The
   stand has two floodfills and his tunnels need both, so he had no tunnel and no
   LeaseSet, and nobody could reach him; when he had, texts went both ways again.
   With more routers than two another one is taken. In GF1 … GF3 he starts 35 s
   after his last router ended, when he is to be reached. The row now says which
   texts are missing and what their state is.

### Before and after

| | before | after |
|---|---|---|
| transit off | not to be had: the router relayed by the platform's default | confirmed by the running router in 3 to 5 ms; every router after it starts so, none had to be told (GT1, GT2) |
| on the stand: a session whose tunnels go through that router | — | on: ready in 28 s. Off: not ready after 60 s, 8 refused, none taken. On again: 13 s (GT8). The 4 tunnels there were ended within 10 minutes (GT9) |
| the engine's database is spoiled under a running node | it went on; 43 texts acknowledged in the first minute, and until the next start nobody would have known | stopped after 30 s, its Destinations gone with it (GF2) |
| `inim.db` is damaged | "the profile is locked" | "… and it does not open: database integrity: inim.db: …", in `info` too (GF4) |
| a conversation is `forked` or `damaged`, a day later | found nowhere | in `contacts.list` (GF4) |

### Mutations

22, each run against the rows named for it: all killed. (The rows on a router
were first run without one and were red for that: once more with it, after the
rows as they are had been green.)

### Local runs (2 cores; before the first CI run)

| Run | Result |
|---|---|
| part `gate`, router with fork patches 0001 to 0041 | three times, the last one of the final state, on the crate `inim-stream`. The first time GF2 failed (finding 1), and GT2 and GT6 for faults of the rows; after that all twelve PASS both times, no router left; 18 minutes |
| the same, after findings 12 and 13 | all twelve PASS; GF2: stopped 18 s after the damage, all texts there 4 s after he was back; 18 minutes, as before |
| parts `wp5`, `wp5b`, `wp6`, `hidden`, for what changed in `router.rs` | exit 0: RD1 … RD9, NE1 … NE9, WE1 … WE13, WA1 … WA5, HD1 … HD5 PASS |
| the test programs of `inim-node`, 824 runs of them (21 programs 37 times or more, the 6 long ones 7 times) | red: SY2 once, DS7 twice (findings 9 and 10); nothing else |
| the tests of `inimd`, `inim`, `inim-core`, `inim-ipc`, `inim-mcp` | all pass; clippy and formatting clean |

## An answer to a message

**Status:** **complete** 2026-12-29 (second expert), on P5.6; CI run of record
[52547555944](https://github.com/kidulinim/inim/actions/runs/52547555944). The
node's part alone: `reply_tags`, `reply_to`, and the check in
`Node::send_app_event`. No migration: the tags are in the event that is stored
anyway. The API's `reply_to` is L3's. Rows RP1 … RP5; seven mutations, all killed.

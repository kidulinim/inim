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

**Status:** implemented 2026-12-25 (second expert), on P6.1; CI run pending.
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

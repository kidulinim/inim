# Phase 5 — test matrix

Criteria fixed **before the first CI run** of each patch (plan:
[p5-plan.md](p5-plan.md); spec v0.12 §13 Phase 5). A criterion changes after
its first CI run only with an owner decision, recorded here with the date.
Results: [p5-results.md](p5-results.md).

Job `core` of workflow `build-core`, every test of the workspace, on the
simulated network with its own clock. The stand gets rows with P5.6.

## P5.1 — "delivered means stored"

**Complete** with CI run of record
[51563252396](https://github.com/kidulinim/inim/actions/runs/51563252396)
on `30c21ea` (2026-12-24); no criterion changed after the first CI run.

`crates/inim-node/tests/delivery.rs` (DL1 … DL16, DL21), unit tests of
`crates/inim-node/src/link.rs` (DL17 … DL19), `crates/inim-wire` (DL20).
Every measured line goes to the evidence (`p3-report.txt`, check C8).

| Row | Test | Pass criterion |
|---|---|---|
| DL1 | `dl1_what_the_engine_still_reads` | the constants of the node against the engine: of 101 messages of one sender, the newest read first, the one 100 places before it is not read, the one 99 places before it is; a message is read by a member 5 epochs further, not by one 6 epochs further; the window (64) is below the engine's limit |
| DL2 | `dl2_long_queue_to_an_absent_contact` | 180 messages to a contact that is away, then loss 0, 10 % (5 % duplicates, 400 + 0 … 1 500 ms one way) and 30 % (15 %, 1 500 + 0 … 1 000 ms): while it is away the first is `sent`, the last `queued`, 115 wait unsent; all 180 are read within 2 h of its return; they were encrypted once each, in the order written; each is `delivered`, none failed, nothing owed |
| DL3 | `dl3_restarts_on_the_way` | 150 messages, 10 % loss; the sender restarts once with the queue and once on the way, the contact four times on the way: all read once, all `delivered` |
| DL4 | `dl4_older_than_the_epochs_kept` | a member gets nothing of Alice's 6 messages while Bob changes the group 5 times (8 times); then all, and 2 more: all 8 read by every member within 15 s, each told of each once, all `delivered`; encrypted again: none with 5 changes, some with 8. `dl4_the_author_lags_behind`: the author is 8 changes behind the others when it writes 3 messages: nothing is encrypted again for half an hour, while it is behind; within 60 s of its catching up each is, once, and read by all |
| DL5 | `dl5_behind_a_pending_change` | 262 messages behind an own change that waits for an absent contact, more than the engine keeps queued: none refused; after a restart of the sender and the return of the contact, while 60 more are written, all are read, encrypted once each and in the order written, all `delivered` |
| DL6 | `dl6_held_until_the_change_arrives` | a member that lacks a change of the group: the message is `sent`, then `received` (at the other member `delivered`); asked about 3 to 20 times in an hour, one datagram each; `delivered` within 5 s of the member reading it; the application is told exactly `received`, `delivered` |
| DL7 | `dl7_never_readable` | a contact that answers "unreadable" to every copy: 5 copies, then `failed`, `unreadable`, and nothing owed; `send_again`: 5 more; once more, and the contact reads it: one message there, `delivered`; `send_again` then is refused (`nothing_failed`); a late "unreadable" about an old copy changes nothing. `dl7_held_where_nothing_is_missing`: a contact that holds a message and names another branch is waited for (5 min); one that names the author's own epoch and branch is given 60 s, then the message is encrypted again, once, and read; the same for a message of an epoch the author went back from. `dl7_a_welcome_is_not_held`: "held" about a Welcome is no delivery; it goes on being sent, and the invitee joins. `dl7_a_change_held_is_accepted`: a commit answered with RECEIVED of the whole frame is confirmed, with a fragment list it is not |
| DL8 | `dl8_hostile_member` | a member that answers "unreadable" or "held" to everything and names epoch 2^40: the two others read each of 12 messages, in order, within 3 s; at most 5 copies of a message; after 15 days every delivery to it has failed; the network settles |
| DL9 | `dl9_new_members_do_not_get_older_messages` | a message its recipient can no longer read, in a group that got a new member meanwhile: `failed`, `new_members`; the new member has no row of it and is not among its recipients; the next message reaches everybody |
| DL10 | `dl10_reasons` | the recipient removed: `left`; away for 14 days after another member had the message: `expired`, and not before; the application is told each once; a DELIVERED that comes after `expired` still counts; one that is to be encrypted again behind a change that never leaves: `expired` after 14 days, not after 13; the contact revoked: `access_revoked` |
| DL11 | `dl11_refused_after_it_was_queued` | three messages the engine queued behind a pending change of an admin who is removed meanwhile: `failed`, `not_a_member`, at both others; nobody read them. `dl11_written_by_a_member_already_removed`: a member that does not know of its removal writes; the others, 6 changes further when the message reaches them, cannot read it: `failed`, `not_a_member` at both. `dl11_written_on_a_lost_branch_by_a_member_then_removed`: a message on a branch that lost, its author removed right after: `failed`, `superseded` at all three, nothing waits |
| DL12 | `dl12_crashes` | a crash of the sender when the message is stored, encrypted, frozen (sent at once, or queued behind a pending change); the caller asks again with the same time and text, twice, or not at all: one message, read once, `delivered`; what the engine had already is taken over, not made again. A crash of the receiver before it stored the message and before it answered: stored once, `delivered`. A crash of the sender after the word "unreadable": encrypted again, read once |
| DL13 | `dl13_answers_after_a_restart` | after a restart of the receiver a frame that comes again is answered from its database: a stored message DELIVERED, also 7 changes of the group later, when its keys are gone; a held one of 60 000 bytes still `received`, and `delivered` when the missing change arrives |
| DL14 | `dl14_sent_again_after_its_branch_lost` | a message on a branch of the group that lost: `failed`, `superseded`, at those that never had it; `send_again`: all recipients have it, those that lost it with the branch are told `MessageRestored` once. `dl14_a_branch_that_came_back`: a message given up as `superseded` whose branch the engine has as the group's: it goes again and is read, `delivered` |
| DL15 | `dl15_random` | 6 random histories (seeds fixed): 4 members, loss to 35 %, duplicates, delays to 6 s, crashes, partitions with an admin on either side who both change the group, every third on slow engines (as V13); when all are back the network settles; every accepted message is stored wherever it is `delivered`; the only failure is `superseded`, and only of a message its author sees as invalidated; nothing stays on its way |
| DL16 | `dl16_random_with_members_coming_and_going` | 4 histories with an invite and a removal: the same, every failure with a reason; the messages of a member that was removed on a branch it did not follow and does not know it may be `received` or wait (p5-results finding 10) |
| DL17 | `window_over_the_oldest_not_taken` | 1 000 messages at 0, 10 and 40 % loss either way: no message leaves more than 64 places ahead of the oldest one not taken (but for those passed over 8 times); all arrive |
| DL18 | `commits_wait_for_old_messages`, `a_change_does_not_wait_for_what_is_held` | an unread message of epoch 3 and a commit in each of the epochs 3 … 9: those of 3 … 7 leave, the later wait until it is read; other peers and groups do not wait. The same when the peer holds that message unopened, with the window full behind it: every commit leaves, the messages keep to the window |
| DL19 | `a_frame_passed_over_steps_aside` | a frame passed over 8 times holds up nothing any more and goes on being retried; one held unopened keeps its place, is asked about with one unit, and goes out whole again when the peer says it lost it |
| DL20 | `w1_codec`, `w3_vectors`, `crates/ci/wire-vectors.py` | `ACK` level 2 encodes and decodes, a fragment list with it or with DELIVERED is refused, level 3 is refused; Rust and the independent decoder agree |
| DL21 | `dl21_a_waiting_node_sleeps` | a node whose contact is away wakes at most 300 times in an hour: with a message on its way, with three behind a change nobody took, once these were released, and after a restart |

**Closed rows of earlier phases stay as they are** (criteria unchanged): B4,
B6, C1, C2, P1 … P3, V1 … V13, HL, CR, BX. V1's and V13's "settles" now
means that nothing is on its way; a message a member holds unopened until
something else reaches it (here: its user's consent) is not on its way.

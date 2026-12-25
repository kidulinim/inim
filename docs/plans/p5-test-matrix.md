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

## P5.2 — the outbox

First CI run and run of record: 51668638441 on `69a01a3`, every row met, no
criterion changed after it.

`crates/inim-node/tests/outbox.rs` (OB1 … OB20, OB23 … OB26),
`tests/request_box.rs` (OB21, BX17), unit tests of
`crates/inim-node/src/link.rs` (OB22). A line of every measuring row goes to the evidence (`p3-report.txt`,
check C8). "Settles": nothing is on its way.

| Row | Test | Pass criterion |
|---|---|---|
| OB1 | `ob1_changes_wait_their_turn` | everybody is away; Alice writes, renames, writes, removes Carol, writes, renames, writes: every change is accepted, the first `sent`, the others `queued`. Carol comes back alone, 20 min before the others: when the network settles the three changes were made once each and in order (epoch 4), each told as `queued`, `sent`, `applied`; each message was made in the epoch between the changes it was written between; Bob and Dave read all four messages; Carol has the two written before her removal, no other, and is told that the group ended for her |
| OB2 | `ob2_crashes` | a crash when a change is stored, made, frozen, and when the first answer to it comes; the change at once or behind another one: after the restart each change is in the group once, none stays open, and the next change and message work |
| OB3 | `ob3_kept_by_the_engine` | a change the engine keeps until the group has settled, made then while nobody can take it, and a restart: it is made once, and the engine's queue is empty |
| OB4 | `ob4_an_invitation_waits_for_the_invited` | an invitation of two of whom one is away: the other is in the group between 1 and 3 min later; a founding with one of three away: founded without him within 3 min; one with both away: founded when the first comes. The missing one, back after 3 days and a restart of Alice on the way, is in all three groups, each time by a KeyPackage of its own, an admin where he was to be, and does not get what was written before he was in |
| OB5 | `ob5_founded_once` | a crash between the engine's founding and the node's note of it: one group, with everybody who was asked, under the id of the request |
| OB6 | `ob6_a_change_withdrawn` | a rename, a removal, a founding that wait are withdrawn, the last after a restart, and a rename the engine keeps until the group has settled: they never happen, each is told as `cancelled`, what stood behind them goes on; one that was made is refused (`already_sent`), one unknown too (`no_such_change`) |
| OB7 | `ob7_refused_and_lost_changes` | a change refused when its turn comes fails with `unknown_member`, one whose author was removed meanwhile with `not_a_member`, one that lost to another member's change of the same thing with `conflict` (it had been `applied`); each told once, what stands behind it goes on. One refused at once is an error and leaves nothing. 14 days later ended changes are forgotten |
| OB8 | `ob8_a_removal_that_lost` | a removal whose branch lost: told as `applied`, `queued` (`superseded`), `sent`, `applied`; Dave is out on the branch that won; the message written after "remove Dave" is `delivered` at Bob and Carol and never at Dave |
| OB9 | `ob9_a_lost_branch_goes_again` | 5 messages of a branch that lost are `delivered` at all three others without the user, once each, also when the sender starts again in between; if somebody joined on the branch that won: `failed`, `new_members`, and that one has nothing |
| OB10 | `ob10_a_message_withdrawn` | withdrawn: a message that was read: `has` names the reader; one that left for an absent contact, after a restart: `maybe` names it, it is `failed`, `cancelled`, told once, and no copy of it leaves any more; one that waits encrypted, one that waits unencrypted, one behind a change: `gone`, no row of it, the engine counts it no more, the contact never gets it; the others arrive. A late "delivered" of a withdrawn message still counts |
| OB11 | `ob11_after_a_thousand_lost` | 1 100 messages of one author: two changes of its own keys by itself, and none of the messages is one the engine still has to weigh at every step; a member away for 15 days, for whom all of them expired, reads the next message |
| OB12 | `ob12_thousands` | 2 000 messages to an absent contact: 65 are encrypted while it is away; after a restart and its return all are read within 1 h, encrypted once each, in the order written |
| OB13 | `ob13_an_absent_contact_is_asked` | 1 message, 70 messages, 20 messages of 10 000 characters to a contact that is away: at most 400 datagrams from the second hour to the end of the first day, 20 to 80 on each later day; when the network is back all arrive within 100 min though the contact says nothing by itself; and within 5 s when it writes |
| OB14 | `ob14_an_invitation_of_no_use` | an invitee that lost the keys of its KeyPackage: both users are told once; the node removes it and invites it anew by itself, once; it is in the group and has the message written meanwhile; the same with nobody else in the group. One that can never join: no third invitation, `failed`, `not_joined`, and less than 10 datagrams in the following day |
| OB15 | `ob15_alone` | a group of one: two renames count at once, also with a crash when the change is made or frozen, and nothing is owed; then an invitation, a removal, a rename, an invitation: all apply |
| OB16 | `ob16_the_engine_fails` | the engine fails at a message once: nobody is told, it is read; three times: the message is encrypted again and read, the user is told once per group. A gap of 1 010 messages of an epoch: the next message is encrypted again under new keys and read |
| OB17 (AC-P5-D05) | `ob17_duplicates` | the four datagrams of two messages (one in two fragments) and a change come again at once, 11 min later, after a restart of the receiver, and 16 days and 9 changes later: every frame is answered each time, the messages with DELIVERED; no row, no change of the group, no event more. The same text in the same second is one message; another encryption of it too |
| OB18 | `ob18_the_removal_failed` | a removal fails for good after a message was written behind it: the message goes to nobody (`failed`, `not_removed`); one written after the failure was told goes to all; `send_again` sends the first to all |
| OB19 | `ob19_random` | 8 random histories (seeds fixed): 5 members, 150 steps of messages, renames, a removal, an invitation, withdrawals, crashes, partitions; loss to 30 %, duplicates to 10 %, delays to 4.5 s, every third on slow engines: the network settles; all who are in the group are on one branch; every change has ended as `applied` or `failed` with a reason, and is what it says; what is `delivered` is stored there, what was withdrawn as `gone` is nowhere; Dave has nothing its author wrote after removing him and before it was told that he could not be; no frame arrived that its receiver could not decode. Neither admin goes more than three changes past the last state both admins had (p5-results, finding 1 of P5.2) |
| OB20 | `ob20_never_settled` | a node whose engine always has something left to settle: at most 20 wakes in its second hour, and it counts as idle; the next message is read within 5 s |
| OB21 | `ob21_eight_operations_at_a_time` | 12 searches begun at once, each action 20 to 30 s: at most 8 actions under way at any time, all 12 requests placed within 3 h; the reading of my own box, asked for in the middle, is answered within 65 s |
| OB22 | `a_peer_that_is_away`, `withdrawn_while_the_peer_is_away` | 5 frames of 7 units to a peer that says nothing: from the second hour 10 to 16 units an hour, in pairs, the oldest frame first and each of the others in its turn; from the second day 40 to 70 a day; something new makes it ask at once, and once in 30 s; a peer that answers only the fourth frame is found out, and then gets everything in order. Frames withdrawn meanwhile make no burst |
| OB23 | `ob23_a_key_package_is_offered_once` | a KeyPackage of which an offer to join anew was made is not given out again; two that no Welcome came for are given out in turn; the offer still works |
| OB24 | `ob24_not_yet` | a group message ahead of its invitation is answered `RECEIVED` with an empty list each time (3 to 12 times in 4 min); messages of another group to the same contact arrive within 2 s; it is read once the invitation has come; no node got anything it could not decode |
| OB25 | `ob25_a_withdrawn_message_and_the_branches` | the group splits; on the branch that weighs more, by two members who wrote in it, one of them withdraws its message, which the other has (8 runs): all four members end on that branch, the two that never got the message do not get it, and one empty message took its place each time. With another message of the epoch on its way none is sent; when the group has moved on and there is none, the withdrawal is refused (`already_sent`), nothing changes, and the message arrives |
| OB26 | `ob26_looked_at_again`, `ob26_lost_for_a_good_reason` | Carol, five changes behind the oldest rival she knows, gets three changes and then two branches, of two and of three changes, at once: she ends on the longer one like the other four, though her engine took the shorter first (up to 8 histories, until that happened), it is weighed again once, and she reads the next message. A longer branch that lost because two members wrote on the shorter one is weighed again once, stays lost, and nobody is kept awake |
| BX17 | `bx17_the_first_seconds` | the seeker's router reaches no floodfill for the first 20 s of the search, the owner sits at the screen (6 runs): the request is seen within 3 min of the search; the owner's reaches none for the first 20 s at the screen: within 75 s. Nobody to ask for half an hour: 30 to 60 looks in it, at most 13 in the hour after it; floodfills that are asked and say nothing: at most 7 and 13; the search is `placing` throughout |

W1 and W3 also cover the empty list (one vector more; the independent decoder
agrees). K2: requests 3 and 4 get the two unconsumed KeyPackages in turn (the
criterion, "an existing one", is unchanged).

**Rows of P5.1 and Phase 3 whose set-up changed, with the same criteria:**
DL14 (both), V3 and P3 look at what a lost branch leaves behind before
anything is sent again: their nodes keep it (`keep_lost_for_test`); DL21
takes the id of the change's frame from the database, since none of it need
have left; in V6 the commits owed to a revoked member show no attempt, not
one: an attempt is noted when a unit leaves ("spends no attempts", ADR-021
item 8, is now true to the letter).

## P5.2b — one conversation a contact, kept events

`crates/inim-node/tests/conversations.rs`. "The former one": the conversation
two contacts had before one of them was added again.

| Row | Test | Pass criterion |
|---|---|---|
| FC1 | `fc1_added_again` | Alice removes Bob, or both remove each other; she asks again and Bob agrees; all that twice. Until he agrees nothing changes. From his yes on, at his side at once and at hers when she hears of it, the old conversation is a former one and there is no other until the new group is there; then both name the same new one, and texts go both ways. In every former one, at both ends, also after a restart: a text, an event, `send_again`, a new name, a removal, an invitation are refused (`conversation_closed`) and leave nothing. A profile and a new address that each sends afterwards reach the other, and after 35 days the former ones hold exactly what they held (messages, epoch). Carol's conversations with either stay as they are |
| FC2 | `fc2_what_waited` | Bob wrote texts, or texts around one or two changes of the group, that Alice never got before she removed him and asked again (6 runs, half with a restart of Bob after his yes): with the yes each text and each change is `failed`, `conversation_closed`, each text told once; none arrives in the two days that follow, nothing of it is on its way, and her copy of the group has not changed. What had left by then comes after all, twice: each text is stored once, in the former conversation, and "my key is another one" said there changes nothing. A day later texts still go both ways in the new one |
| FC3 | `fc3_crash_at_the_closing` | Bob's node dies when the old access was revoked, before the request is taken, or after it was; Alice's when she stored his answer: at the next start, before anything else, the conversation is closed and what waited has failed; the request waits where it had not been taken; the new conversation comes and works, also a day later |
| FC4 | `fc4_groups_stay` | a group of three that Carol was removed from has two members: it is never named as the conversation and is written to as before after Bob was added again; a conversation Carol was invited to is not closed when he is added once more, and all three read what is written in it |
| EV1 | `g0`, at the end of the rows of every suite that call it | in the kept events of every node each message that came has exactly one `Message`; the last of `MessageInvalidated` and `MessageRestored` about a message agrees with the database; the last `Delivery` of each own message at each recipient too. During every row: each event told has its row, the numbers grow, and at the end every row was told |
| EV2 | `ev2_as_the_state_after_any_crash` | three members, 10 % loss, texts and renames, a crash at 9 points of two nodes (18 runs, over 20 crashes): EV1 holds right after each restart and at the end |
| EV3 | `c2_sigkill_stress` (C2) | EV1 for all three nodes of a process that was killed 15 times during its work, and at other times |
| EV4 (AC-T-30) | `ev4_refused_leaves_nothing` | a request that is refused, or whose author is blocked, leaves no event that names it; of a contact that asks again by two invitations one event is kept, and none after the refusal |
| EV5 | `ev5_kept_only_as_asked` | without the function no event is kept, with one that keeps messages only those; all are told as before |
| EV6 | `ev6_own_payloads_are_silent` | a profile arrives and is stored; no `Message` is told or kept |

**Rows whose set-up changed, with the same criteria:** BX14 and BX16 looked for
"a group both have" and wrote in the first that worked; they now write in the
conversation both name. BX16 also asks for texts both ways two days later, and
that every group of before is a former one. AG9 of Phase 6 wants a `message`
of kind 30078 among the events that its filter gets: the node says nothing of
those any more, so the row puts one there itself.

# Phase 5 — test matrix

Criteria fixed **before the first CI run** of each patch (plan:
[p5-plan.md](p5-plan.md); spec v0.12 §13 Phase 5). A criterion changes after
its first CI run only with an owner decision, recorded here with the date.
Results: [p5-results.md](p5-results.md).

Job `core` of workflow `build-core`, every test of the workspace, on the
simulated network with its own clock. Rows on real routers: P5.6.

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

## P5.3 — the pace of delivery

`crates/inim-node/tests/pace.rs`; PC1, PC2 and PC3 are unit rows of the crate
(`src/pace.rs`, `src/link.rs`, `src/link_model.rs`, `src/answers.rs`;
`src/ways.rs` for PC11), RT6 is in `tests/rotation.rs`, CU6 in
`tests/migration.rs`. "Round trip": twice the time one way, each datagram up
to a quarter longer. Rows PC4 … PC12 have at the end the G0 of every suite.

| Row | Test | Pass criterion |
|---|---|---|
| PC1 (R-5) | `pc1_the_wait_follows_the_round_trip`, `pc1_answers_to_a_unit_sent_twice`, `pc1_two_answers_of_many`, `pc1_the_window`, `pc1_overtaken`, `pc1_overtaken_fragments`, `pc1_a_way_that_broke`, `pc1_units_of_before_an_absence`, `pc1_the_wait_after_an_absence`, `pc1_what_the_way_needs` | the wait is 3 s and doubles while nothing is measured, then follows the round trip and its spread, 1 s to 60 s; an answer to a unit that left twice is measured only if it can be nobody's but the first one's, or is the second answer, then by the two times it left that are as far apart as the answers (round trips of 0.1 to 12 s, up to three units lost before: within 200 ms); the window begins at 12, grows to 64 only when full, is halved at most once in a round trip and only if there is a queue; a unit that later ones have overtaken goes again, alone, before the others' time, of a fragmented frame only that fragment; a peer there just now and silent is asked every 15 s for 2.5 min, once a minute for an hour, then ever more seldom; what left before an absence is measured by nothing, and after one of 2 to 70 s (318 runs) the wait is 1.5 s at most, as before it, 6 s if nothing had been measured (3 s if the peer had been taken to be away); a new client key or address goes to a peer that is away at once and with each question |
| PC2 (R-5) | `pc2_the_pace_over_a_model_of_i2p` | on a model of an I2P path, round trips of 0.5, 1.5, 3, 6 and 12 s (R), without loss and with 10 %: a text a minute costs at most 1.2 datagrams (1.45), half are there within 0.75 R, 95 of 100 within 1 s + 2 R (2 s + 4 R); 1 000 that waited cost at most 1.3 datagrams (1.35) and 0.7 `ACK`s each and are all known to be there within 30 s + 40 R (30 s + 80 R); a message of 200 kB within 8 s + 3 R (12 s + 5 R) |
| PC3 | `pc3_one_ack_for_all`, `pc3_no_more_than_fit` | the first answer after a quiet time leaves at once, others together 200 ms after the last `ACK`; each entry owed is said once, the newest first; what was `DELIVERED` within two minutes is said again while the `ACK` has fewer than 16 entries, never more than 64; entries of different epochs never in one `ACK` |
| PC4 (R-5) | `pc4_no_copies_on_a_slow_way` | 20 texts 10 s apart, 0.25, 1, 2, 4 and 8 s one way: at most 24 datagrams, no more `ACK`s than datagrams, each text once |
| PC5 | `pc5_catching_up` | 300 texts to a contact that comes back, round trip 3 s: known to be there within 90 s with at most 330 datagrams; with 10 % loss within 240 s with at most 420; at most 200 `ACK`s; each text once |
| PC6 | `pc6_nothing_given_up_sooner` | a contact that is there, answers within 0.2 s and never a request for a KeyPackage: `kp_unavailable` no sooner than after 151 s, after 6 to 20 attempts |
| PC7 (WP6 finding 1) | `pc7_enrollment_over_restarts` | either node, both, or either's router start again before the yes or right after it, the other's router still holds the session of before, NS limit on: the contact is there within 45 s in all ten cases, texts go both ways, no refusal. Who waits for a decision hears nothing of a start. A `HELLO` from a stranger at an enrollment Destination: no datagram, no reset; from the one whose request waits there: one of each |
| PC8 (p4-results D3, findings 9 and 12) | `pc8_resets_ever_more_seldom` | a contact says `HELLO` every second for 40 min: 8 to 14 resets, 5 s apart, then twice as long each time, 5 min at most; texts pass both ways; after an hour of rest the first is taken at once |
| PC9 | `pc9_random_ways` | three members, 6 random histories: time one way (50 ms to 6 s), its spread, loss (to 30 %) and copies drawn anew every few minutes, restarts, texts to 30 kB, 30 at a time: each text stored once at each of the others |
| PC10 (RN8) | `pc10_enrollment_over_a_broken_way` | the request, or the answer after the yes, is lost for 2, 7, 14 or 28 min: 65 s after the way is back the enrollment has gone on; at most 6 datagrams more than minutes. Nobody there for a day: at most 36 requests in the first half hour, then no two closer than 7.5 min |
| PC11 (asked for by the first expert) | `pc11_the_numbers`, `pc11_the_ways_as_they_were`, `pc11_info_shows_the_ways` (`inimd`) | `info.node.ways` agrees with the way: 400 texts, 600 to 750 ms one way: half and 95 of 100 between 1.2 and 1.7 s, every datagram counted, none lost without loss, 6 to 25 % with 10 % lost each way; five hours without the contact change neither round trip nor loss; a removed contact is not in the list, and nobody is once the node has stopped |
| PC12 (row HD2 of F-14) | `pc12_the_way_is_back`, `pc12_the_absent_share`, `pc12_something_new` (`src/link.rs`) | the way between two nodes is gone for 5, 10 and 30 min (36 runs), both run on and are not told when it is back: a text each way, written meanwhile, is there 62 s later, once. From the third minute to the end of the first hour one absent contact is asked at most 75 times, 10 together 750, 100 together 1 100 times. A new text asks at once, or 8 s after the last question; with 20 away 20 s, with 100 away 30 s |
| RT6 (D-05; found and written by the first expert) | `rt6_restart_and_write_before_e3` | the invitee stops with the new client key taken and its list not published, starts again, the list is published 5 to 120 s after that; both write 10 texts at once, or the invitee 100: within 15 s of the publication all are there, each once, and the rotation is complete |
| CU6 (§6.5) | `cu6_a_new_address_behind_a_queue` (`tests/migration.rs`) | Alice wrote 10 texts, or 100, to Bob, who is away, and then moved her lane to a new Destination: within 90 s of his return he has her card and all her texts, and she has the 10 he wrote at once, each once |
| OB27 (found by seed 91007 of OB19) | `ob27_an_invitation_to_make_again` (`tests/outbox.rs`) | Alice's invitation of Erin lost to Bob's changes and Erin is away, so her new KeyPackage is not to be had: Alice's node wakes at most 200 times in half an hour; once Erin is back she is in the group within the engine's schedule (7 h at most), also if Alice's node started again at the same moment and nothing else happens |

**Rows whose set-up changed, with the same criteria.** They counted on the
attempts of a frame leaving at 3, 6, 12 … s:

- B5 (`binding.rs`) wants the schedule of the attempts: that is now the one of
  a link that has not measured a round trip yet, so Alice starts again first.
- HL2 (a) (`hello.rs`): what the other's router sends before the reset is lost,
  as on a real router (`stale_sessions`); one of the more frequent attempts
  would else have come just before the reset.
- OF3 (`offers.rs`): the relay of an offer is tried for 10.5 min now, so its
  copies are dropped for that long and not for 9 min.
- DL16 (`delivery.rs`) runs a fifth history (71007): a member was removed on a
  branch that lost, and what it wrote there was `received` for ever.
- SD8 to SD10 on the stand (`stand_wp4.rs`): the made-up requesters look for
  a link for up to a minute, not three times in a row (p5-results, "P5.3",
  finding 13).
- the unit row `withdrawn_while_the_peer_is_away` (`link.rs`, OB22): two hours
  after the contact went, not ten minutes, because in the first one it is
  asked once a minute.
- the unit row `a_frame_passed_over_steps_aside` (`link.rs`): a frame steps
  aside after the attempts and the time they took before.

## P5.4 — sync

`crates/inim-node/tests/sync.rs`; SY-U1 … SY-U3 are unit rows of
`src/node/sync.rs`; W1, W3, W4 of `crates/inim-wire` have the two bodies too.
"Gone": the node stops and never starts again.

| Row | Test | Pass criterion |
|---|---|---|
| SY1 (AC-P5-D07) | `sy1_the_author_is_gone` | nine changes of a group with three texts before each, all to Bob; the author is gone, Carol starts: she has all 27 within an hour, in the order they were written, and the same state of the group as Bob |
| SY1 | `sy1_the_author_comes_back` | the same with Bob started anew before and Carol stopped in the middle, more than once: each text is told her once; the author, back, sees each delivered at both, and encrypts none again |
| SY1 | `sy1_missed_without_knowing` | a text by somebody who is gone reached all but one, who was there all the time: she has it within five minutes, before she knows that she lacks it |
| SY1 | `sy1_as_many_but_others` | two members lack one text each, of the same epoch, and have as many: within an hour both have both |
| SY2 (P5.1, finding 10) | `sy2_removed_while_away` | Dave is removed while he is away by somebody who is gone when he is back: he learns of it within an hour from a member who did not do it, reads what was said before and not what was said after, and gets no frame more than that |
| SY2 | `sy2_a_removed_member_learns_of_it` | he made a change of his own at that epoch: within two hours he is told by each of the others that he is out, his texts to them have failed (`not_a_member`), and so does the next within a minute |
| SY2 | `sy2_not_told_too_soon` | one who was removed on a branch that is about to lose hears of it from its members for two to four minutes: he is told nothing. (That removal is made again on the branch that wins, and comes to him as a change like any other) |
| SY2 | `sy2_not_there_yet` | Dave is invited and his invitation does not get through for twenty minutes, all else does; he cannot tell anything of the group. Neither Alice, who invited him and was started anew since, nor Carol, who is alone with him, is told that she is out of it; what they write for him waits and is delivered when he is in |
| SY3 (P5.2, finding 1) | `sy3_who_meets_again` | two sides part by 4 and 8, 5 and 5, 5 and 9, 6 and 6, 6 and 9, 9 and 6 changes: the first three come together and nobody is told anything; the others do not, and each member is told that it is a split |
| SY3 | `sy3_not_told_too_soon` | 3 and 8 changes, and the way of the longer side reaches the other four minutes late, or twelve, while questions are answered: nobody is told of a split |
| SY3 | `sy3_a_copy_that_began_there` | a member brought back on the side that lost: her new copy cannot go over after two changes; she is told so, and that the others lead |
| SY3 | `sy3_a_split_and_the_way_back` | 8 and 7 changes: told once of each other, those of the longer side that they lead; `bring_back` is refused on the shorter side; brought back and willing, both are in the state of the others, the split is over for all, what they wrote meanwhile is there, and what was said before they parted is not marked lost |
| SY3 | `sy3_back_and_behind` | brought back, and one change behind for an hour: she is on the way of the others, and none of them is told any more that she is apart |
| SY3 | `sy3_back_without_a_word` | both of the shorter side are brought back and agree; from then on they ask nobody, and nobody writes: the others list them no more after 45 minutes at the latest, and are told so once for each |
| SY3 | `sy3_invited_on_the_wrong_side`, `sy3_and_says_nothing` | Erin was invited on the side that lost, by somebody who is gone: she writes, and within an hour she is told that nobody knows her there and the text has failed; another admin invites her, and the text arrives. Without a word from her she is told within five days |
| SY3 | `sy3_none_of_the_other_side` | three of six go eight changes away, without her; the other three know her: she is told by whom she was removed, writes to the rest as before, and one who only came to that side later is not taken for one more who removed her |
| SY3 | `sy3_the_invitation_first`, `sy3_taken_back_meanwhile` | the invitation arrives before the change that removed her: she is in as soon as that has come, with nothing to consent to. One that was withdrawn meanwhile is not used, until it is said to stand again |
| SY4 | `sy4_withdrawn_is_not_passed_on` | a withdrawn text that Bob has does not come to Carol by him, also when it was withdrawn in a later epoch; Bob keeps it |
| SY4 | `sy4_only_ones_own` | the word that a text is withdrawn, from somebody who did not write it, changes nothing |
| SY4 | `sy4_what_never_left` | of 81 texts for two who are away only those that went out are named to others |
| SY5 (ADR-006) | `sy5_what_it_costs` | ten members, 360 texts in two hours, 5 % loss: each has all; at most 5 datagrams of sync for each text, at most 90 texts passed on (they were on their way anyway); then at most 100 datagrams in four silent days |
| SY6 | `sy6_far_behind` | 30 changes and 120 texts behind, three days later, the author gone, 20 % loss: all read within two hours, the same state, nobody told of a rift |
| SY6 | `sy6_one_who_came_later` | three of the four she can ask came to the group later than she fell behind, and the fourth says nothing at first (3 runs): she catches up when he is heard, and is told of no rift |
| SY6 | `sy6_too_far_behind` | nobody has the change she lacks any more; one is away: she is told nothing in the first twelve hours, then, once, of each; an admin who did not make it brings her back |
| SY7 | `sy7_after_a_start` | contacts made by invitation (4 runs): 35 s after the first one is heard she has what the author who is gone wrote, by her own question |
| SY7 | `sy7_back_without_a_start` | she was cut off, did not start again and does not know that she missed anything: a word of hers to one member, of another conversation, is enough |
| SY7 | `sy7_a_held_one` | a text of an epoch whose change is gone with its author (4 runs): opened within 45 s, with the change from whoever wrote the text |
| SY8 | `sy8_what_is_kept` | five texts a day for three weeks: 65 to 85 are kept, nobody asks for one it has had, also when one of them lets everything go sooner, and after two more weeks only the changes are left |
| SY8 | `sy8_many_of_one_epoch` | 700 texts of one epoch are all got within an hour; for one more that is missing at most 87 ids are named |
| SY9 | `sy9_who_may_ask` | a contact that is not in the group, and one that asks for a group that is not, get the same refusal; a member that asks in one group for a frame of another gets none; of 200 questions in a moment at most 120 are answered; an answer nobody asked for does nothing |
| SY9 | `sy9_promises` | a member that names texts and does not send them: they come from another one within an hour |
| SY9 | `sy9_promises_of_the_only_one` | nobody else is there, and for an hour each of his `ACK`s says that he is further on: he is asked 16 times at most |
| SY10 (AC-P5-D07) | `sy10_random_with_one_gone` | 9 random histories of five members (texts, changes by two admins, loss, partitions, restarts), one of them gone for good at some moment: in the end the others are in one state and each has every text of it that any of them has (one said on a branch that lost only those have who were on it, marked as such); then at most 60 datagrams among them in two days |
| SY11 | `sy11_refused_by_one` | Alice takes Dave's access away: he still has her texts and changes of the group from the others, and she still sees `access_revoked` |
| SY12 | `sy12_what_is_older_first` | two texts by somebody who is gone, one before the first change and one before the second, and then twelve changes more, all sent at once by somebody who is there: she has both texts and all changes 25 s after the first word she hears (3 runs), and within three minutes if the texts are lost for the first 40 s (2 runs); no change was let in for lack of an answer |
| SY12 | `sy12_older_than_where_she_was` | she stopped in epoch 4 without a text of epoch 1, whose author is gone; back for four changes more, she has it |
| SY12 | `sy12_who_can_tell` | whoever brought the changes does not answer for 100 s, and the only other one there was away like her: both have the text of somebody who is gone, and all changes; none was let in for lack of an answer |
| SY12 | `sy12_two_of_them_by_then` | a group of three becomes one of two and is changed twelve times more, every three seconds: each change is in before the next, none waits |
| SY12 | `sy12_nobody_can_tell` | the same without anybody who answers a comparison: twelve changes are in within 15 minutes |
| SY12 | `sy12_a_start_meanwhile` | she stops while a change waits, and whoever made it is gone when she is back: she goes on by it within an hour |
| SY13 | `sy13_who_cannot_tell` | a member is invited, and who invited it goes before the invitation arrives; a member joined while another was away, and who invited it goes before that one is back: in three hours with texts nobody is told that it was removed (`GroupRift`), no text has failed, and all arrive once whoever has the change is back |
| SY-U1 | `sy_u1_only_what_differs_is_listed` | a comparison names nothing when both have the same, else the epochs that differ, and of more than 256 frames only the sixteenths that do |
| SY-U2 | `sy_u2_what_is_asked_for_first` | epoch by epoch, messages before changes, no change that would leave a lacking message unreadable, nothing more than 16 epochs ahead, 64 at most |
| SY-U3 | `sy_u3_how_many_are_asked` | all of up to five others, 6 of 9, 8 of 49, 10 of 199 |
| SY-U4 | `a_door_for_changes` (`inim-mls`) | of one group no change of a given epoch or a later one is opened, messages and other groups are; what was refused is named once |

**Rows whose set-up changed, with the same criteria.** They say what an author
does alone, so the other members are kept from helping (`without_sync`): DL4
(both), DL6, DL9, DL11 (on a branch that lost), DL12 (its last part), DL13
(`delivery.rs`); V5, V6, V7 (`faults.rs`); OB26 (`outbox.rs`: with a door she
takes the changes in in steps of five, and goes right at once). OB14
(`outbox.rs`) counts what goes on being sent an hour later: the two who are
left compare once. EL3 of Phase 6 (`inimd`): `without_sync` for
its last crash point, which needs a message that comes too late to be read. DL15 and DL16 (`delivery.rs`): a message may stay
`received` where its author and whoever holds it are both told that they are
on two sides of a split. OB25: the message that cannot be withdrawn
any more is another one, of an epoch in which nothing else was withdrawn,
because the word that one is withdrawn stands for the next as well.

## P5.5 — receipts, faults

Design: [p5-plan.md](p5-plan.md) §9. In the simulated network the way takes
250 ms unless a row says otherwise.

### a. Said and heard

`crates/inim-node/tests/receipts.rs` (RC), `tests/again.rs` (AA),
`tests/outbox.rs` (OB28 to OB30), `tests/hello.rs` (HL5, HL6), `tests/pace.rs`
(PC13); W5 of `crates/inim-wire` has the payload, RC10 and AA7 are rows of
`crates/inimd/src/node_api.rs`.

| Row | Test | Pass criterion |
|---|---|---|
| RC1 (AC-P5-D04) | `rc1_read` | both tell it: of three texts the second is read: within 2 s the first two are `read` at the author, the third `delivered`; each is told once, after `delivered`; one is unread at the reader, also after a start; nothing appears in the conversation of either |
| RC2 | `rc2_off_until_said` | nobody has said anything: 20 texts are read and not one datagram more is sent. Only the reader tells it, or only the author: the author is told nothing. Switched on later: what was read before stays `delivered`, what is read then is `read` |
| RC3 | `rc3_for_one_contact` | off for all and on for Bob; on for all and off for Carol: exactly those are told |
| RC4 | `rc4_one_at_a_time` | 300 texts read one after the other, 10 ms apart: 8 receipts at most, all `read` 5 s after the last. 300 read while the author is away: one waits, and when she is back all are `read` within 10 s, with 3 receipts at most |
| RC5 | `rc5_in_a_group` | six members; Alice writes ten texts, four read them, of whom one has no conversation with her: `read` at the three others, and at those two only `delivered`; no member but Alice gets a receipt, and none of the group's epoch is one |
| RC6 | `rc6_crashes` | the reader dies when it is stored what was read and no receipt is made, and after the receipt is stored, before it is handed over; the author after the engine took it, before it is stored, and before the `ACK`: all is `read`, told once each |
| RC7 | `rc7_said_wrongly` | a receipt for a message that is not the author's, one that did not go to who says it, one of another group, one said in a group or in a conversation of before, one of a later version, of 257 ids, or that is no CBOR: nothing changes, each is counted |
| RC8 | `rc8_before_the_ack` | every `ACK` of a text is lost and its receipt arrives: `delivered`, then `read`, and the text is not sent again |
| RC9 | `rc9_forgotten` | 57 days later the rows of the receipts are gone at both, what they said stays, and texts go on |
| RC10 | `rc10_read_over_the_api` (`inimd`) | `receipts.policy` for all and for one contact, `messages.read`, `unread` of `contacts.list`, `read` of `messages.list`, the state `read` in `message.delivery`; both methods are the owner's alone, no agent sees `unread` or `read`, and what is read is not in the audit log, a changed policy is |
| MP1 | `mp1_a_page_of_messages` (`tests/persistence.rs`) | `Db::messages_page`, for `messages.list` with P6.4: forty texts among the node's own payloads, seven at a time from the end and from the beginning: each once, in order; a page ends at so many messages or bytes, whichever comes first, and holds one always |
| W5 | `w5_read` (`inim-wire`) | the payload there and back, with and without a group; refused: a later version, an unknown key, an empty list, a length that is no multiple of eight, 257 ids |
| OB28 | `ob28_told_that_it_waits` | each text of mine is told once when it is stored, also one that waits for its turn, and never one of INIM's own payloads; after a crash right after it was stored the event is there exactly if the text is; one refused at once leaves neither |
| OB29 | `ob29_told_that_it_is_taken_back` | `gone` as the call said, once; refused (`already_sent`, `no_such_message`): nothing; when the node dies in the middle, its next start finishes it, with the same `gone`, and tells it once |
| OB30 | `ob30_taken_back_after_it_failed` | two texts that failed for a member who was away, as too old and as lost with their branch, are taken back: `cancelled`, `message.withdrawn` once; `send_again` is refused (`message_withdrawn`), also after a start; the branch selected again sends nothing; back again, that member gets neither, and gets a third that failed and was only sent again |
| AA1 | `aa1_added_again` | he removed her and gives her a new invitation, a new link, the link of before, or can be found by his npub (4 ways, both orders of npub): without the word `already_contact` and nothing changes; with it, until he says yes her contact and conversation are as they were; then one contact each, one conversation, the one before only read, texts both ways, no send refused by the router |
| AA2 | `aa2_he_does_not_want` | he refuses, or never answers and the request runs out: her contact and conversation are as they were |
| AA3 | `aa3_he_had_not_removed_her` | she uses an invitation of his with the word though all is well: he is asked, and told that she is a contact already. No: both go on in the conversation they had. Yes: both have the new one |
| AA4 | `aa4_crashes_and_starts` | either dies at each point between the word and the first text, or starts anew: one contact, one conversation, and the word is not lost. A start never replaces a contact made in the meantime |
| AA5 | `aa5_both_ask` | he asks her again (link, invitation, npub) while her request to him is open, both orders of npub, 0 to 20 s apart: nobody is asked, one contact, one conversation |
| AA6 | `aa6_random` | random histories of two: removed by either or both, asked again in any of the four ways, answered yes, no or never, crashes and starts in between: one contact and one conversation a side at the end, the same at both, nobody's contact replaced without a yes of the other |
| AA7 | `aa7_again_over_the_api` (`inimd`) | `invite.accept` and `search.start` with `again`, `invite.preview` names the contact it is; refused to every agent (`permission_denied`, needs `owner`) |
| HL5 | `hl5_a_lane_that_is_not_open` | the router is away for ten minutes and a text is written: nothing is handed over, the text is `queued`, one taken back is gone; within 1.5 s of the lane's opening the text is there, and the contact was never taken to be away |
| HL6 | `hl6_hello_when_it_opens` | the contact's router holds the session of before, and the list is read back 32 s after the lane opened. The floodfills have it 0.3, 2 and 10 s after the opening: his text is there within 3 s of the opening in the first case and 7 s after they have it in the others, with one `HELLO`; only when it is read back: within 3 s of that, with two. None before the lane opened |
| PC13 | `pc13_another_network` | contacts that went away up to a day ago, texts waiting, the way back: told of the change, the node reaches all of them within 10 s (without it: more than 30 s for one of them); one with nothing to say sends nothing; a hundred that are really away, several texts for each (`pc13_another_network_and_nobody_there`, `link.rs`): two datagrams to each at once, twenty in the first hour at most, and after that no more than a tenth over what it is without the word |

Rows of Phase 4 whose criteria change with this patch: HL1 and HL4 (e); what
they say now stands with them in [p4-test-matrix.md](p4-test-matrix.md).

### b. Broken

`crates/inim-node/tests/mismatch.rs` (PM), `tests/damage.rs` (DS),
`crates/inimd/tests/clients.rs` (CC), `crates/inimd` (DS6).

| Row | Test | Pass criterion |
|---|---|---|
| PM1 (AC-T-28) | `pm1_another_version` | a contact sends frames of version 2 (and 0) for an hour: told once, with the version; nothing of them is looked at; what we send stays version 1, one `HELLO` more an hour at most; its first frame of version 1 is taken, the mismatch is over, and the next one is told again |
| PM2 (AC-T-28) | `pm2_what_a_hello_says` | versions without ours: told; with ours among others: not. A feature nobody knows: ignored; one whose name ends in `!`: told, with its name |
| PM3 | `pm3_a_later_invitation` | an invitation and a link of version 2: `protocol_mismatch` from `preview`, and from using them, nothing stored, nothing sent. The answer to a request is of version 2: the request ends with that reason. A request of version 2 at my link: counted, no word to whoever asks |
| PM4 | `pm4_a_later_payload` | a card, a key, an offer of version 2 from a contact: told; what we had stays. (With P5.6: known after a start as well, until one of it is read; another build begins anew) |
| DS1 (AC-T-12) | `ds1_found_at_the_start` | pages of either database all over the file are spoiled, one at a time, then half a file and an empty one: the node does not open once, says `Damaged` and which, and nothing leaves |
| DS2 (AC-T-12) | `ds2_found_while_it_runs` | either database is spoiled under a running node: with the first error of a database it stops for good; no datagram after it, every call is refused |
| DS3 | `ds3_not_every_error` | a full disk and a locked database: errors, and the node goes on when they are over; both files are looked at once in ten minutes at most |
| DS4 (AC-T-12) | `ds4_one_group` | the state of one of three groups cannot be read, or part of it is not there: `Damaged`, told once a start; a text and a change there are refused (`group_damaged`) and leave nothing; the other two go on. Invited again (a group) and added again (a contact) it works |
| DS5 (AC-T-24) | `ds5_one_node` | a second node on the same profile is refused (`profile_in_use`) and changes nothing; after the first is gone it opens |
| DS6 (AC-MVP-08) | `ds6_the_daemon_says_so` (`inimd`) | `node.failed`, `info` and every call name the damage; unlocking again says the same; with the file as it was it runs |
| DS8 | `ds8_free_at_once` | the lock of a profile is let go while a program that is being started still has the file: the next node gets it at once, and the end of that program takes nothing from it |
| CC1 (AC-T-24) | `cc1_many_clients` | twelve clients of one `inimd` at once, six of them agents: 480 texts to a conversation and a group, 96 of them taken back, names given to a contact, messages marked read, lists; then `inimd` is killed. Each answered call holds: every text once at both ends, those of a client in its order, none that is gone; the contact has one of the names asked for; each event once, in order; both databases whole |
| CC2 (AC-T-24) | `cc2_locked_in_between` | the same while the owner locks and unlocks ten times: each call is done or refused with `locked`, never half; the end as above |

## P5.6 — the rest of the MVP gate

Design: [p5-plan.md](p5-plan.md) §10. Reviewed by L1 on 2026-12-29, before the
first run; what that changed is in here (tunnels from 2; `saved` within 5 s from
a router that hangs as well; whether the router knows a Destination is asked
before the stop too; how GF2 spoils a database that is open; what `accepted` and
`declined` are counted from).

### a. Transit

`crates/inimd/tests/transit.rs`: `inimd` with a router of its own and no network,
as RD1 … RD8; run by the part `gate` of `p4-stand.sh`.

| Row | Test | Pass criterion | Limit |
|---|---|---|---|
| GT1 | `gt1_set_and_confirmed` | off; then on with 20 % and 300 tunnels: each answer is `router_confirmed` with what the router read back, `transit.get` on its control channel, the file and `info.transit` say the same (`source` `user`, `applied` true). What is left out stays. The router has the same pid, 0 restarts, and the node's sessions on it stay | 2 s each |
| GT2 | `gt2_kept` | set to off, then in turn: the router killed, `inimd` killed, both at once, stopped and started. Each new router has `notransit = true` in its configuration and did not have to be told. The same with a profile that waits for its passphrase, and said before there is a profile | ready 60 s |
| GT3 | `gt3_while_no_router_is_there` | set while the router starts, while a restart is waited for, and while it hangs (SIGSTOP): `saved` each time; the next ready router has it, and the one that hung when it goes on. 100 settings and more from four clients at once, the router killed three times meanwhile: file, configuration, router and `info` agree in the end, on a value that was the last answered to one of the four | `saved` 5 s; ready 60 s |
| GT4 | `gt4_set_back` | another program changes it over the control channel: set again with the next look, the router the same | 35 s |
| GT5 | `gt5_unreadable`; `inim-core`: `what_cannot_be_read_is_off` | the file cut off, with a byte changed, empty, a directory in its place, without the right to read (not as root); in `inim-core` at every length, with every byte changed, of a later version, a link: off, `unreadable`, all else runs; a new setting mends it. A file that cannot be written: `io`, and router and `info` stay as they were | ready 60 s |
| GT6 | `gt6_refused` | a share of 101, 0, 1 or 100 001 tunnels, nothing given, an unknown field, other types: `invalid_params`. A hidden router asked to relay: `refused`, `router_hidden`. Nothing changes then. *(What follows is new with P6.7, agreed with the owner 2026-12-29; until then every agent was refused, `needs` `owner`.)* An agent with every right but `transit.configure`: `permission_denied`, needs `transit.configure`. With it `transit.get` has what was set and whether the router has it so, and none of the router's numbers; what changes nothing is answered at once, and the router is not told; a change waits for the owner's yes, and then the router has it. Without a question the first four are `router_confirmed`, the fifth waits. The router is the same all the time | — |
| GT7 | `gt7_cli`, `gt7_words` (`inim`) | `inim transit show` and `set`; at the switch it says that running tunnels end within 11 minutes and what `G` gives away | — |

### b. On real routers

`crates/inimd/tests/e2e_gate.rs`, part `gate`, a stand of its own (four routers).
**Alice** and **Bob** have routers of their own, **Carol** is attached to `cli`;
all three have met.

| Row | Pass criterion | Limit |
|---|---|---|
| GT8 | (`accepted` and `declined` are counted from the answer to the switch, as in `tr1`.) **On**: a session on `cli` whose tunnels may only go through Alice's router (`explicitPeers`, as `tr1`) gets ready, her router's `accepted` grows by 2 at least. **Off**: `router_confirmed`; `G` is in her `router.info`; a second such session is not ready after 60 s, `declined` has grown by 2 at least, `accepted` has not. **On again, 20 %**: it gets ready, `G` is gone. All the while texts each way with Carol, ten at least: each once; Alice's router is the same and its sessions stay | ready 90 s; `G` 10 s; a text 30 s |
| GT9 | off for good while others have tunnels through it: they end, `transit_tunnels` is 0 | 12 min |
| GF1 (AC-T-12) | Bob stops; `engine.db` is spoiled all over, he starts; the same with `inim.db`. His router is ready. Of `engine.db` the node says it: `failed`, `node.failed`, every call that needs the node. `inim.db` is the profile's own: it stays locked, and `info` and every call say why. Both name the database, and `inim` ends with an exit code ≠ 0. **From his start on his router knows none of his Destinations** (before he stopped it knew them) and gets no other. Alice's three texts of that time are neither `delivered` nor `failed`. With the file as it was: running, the three are there once each (they leave in order, and one may overtake another on the way), and one each way after them | said 60 s; texts 300 s |
| GF2 (AC-T-12) | Bob runs and Alice writes a text every 2 s. His `inimd` is held (SIGSTOP), `engine.db` and its `-wal` are copied and then spoiled both, all over, and it goes on: `node.failed`, and his Destinations are gone from the router. His router is killed: the new one does not know them either. With the copy in place: every text he had acknowledged is in his list, all others arrive, none twice. (Here, in GF1 and in GF3 he starts 35 s after his last router ended where he is to be reached: a floodfill of the stand takes nobody from an address whose handshake was cut off before it clears its list, up to 33 s, and there are only two.) | `node.failed` 120 s, the Destinations 5 s after it; texts 300 s |
| GF3 (AC-T-12) | of Bob's conversation with Alice the state is spoiled, that with Carol is whole: he runs; `group.damaged` once; `conversation_state` `damaged` and `ok`; a text to Alice: `group_damaged`, and nothing leaves for her; texts with Carol both ways. Alice makes an invitation, he uses it with `again`, she says yes: one new conversation, the same at both, the former one only read, texts both ways | established 600 s; texts 300 s |

Check P19 of `p4-evidence.sh`: exactly the rows GT1 … GT9 and GF1 … GF3, each
PASS; no router left behind.

### c. Who looks later

| Row | Test | Pass criterion |
|---|---|---|
| GF4 (AC-MVP-08) | `gf4_who_looks_later` (`crates/inimd`, simulated network) | `contacts.list` says `forked` and `damaged` of the conversation when it is, also after a start and with the events long read; `ok` again after the recovery and after the contact was added again. `protocol` likewise, of a contact whose card is of a later version. `recovering` is checked at the word alone: the engine never shows it |
| GF4 | `gf4_an_agent` | an agent that keeps a former conversation is told neither the present one nor its state |
| GF4 | `gf4_a_profile_that_does_not_open` (`tests/clients.rs`) | `inim.db` is spoiled: `info` has the reason and names the file, every call refused with `locked` says it, after another try as well; whole again it opens and nothing is left of it; locked by the owner: no reason |
| GF4 | `gf4_contacts_list` (`inim`) | the list prints each of them |
| DS7 (AC-T-12) | `ds7_looked_at_by_itself` (`tests/damage.rs`), `ds7_how_often` | either database, the file and its WAL, is spoiled all over under a node that has what it needs in memory: it stops at the next look, 30 s after the one before where both files are no larger than 3 MB; also on a machine four times as slow as a look is reckoned to be. A node that is awake looks at files that are whole 125 times an hour at most and goes on; one that sleeps is not woken |

## An answer to a message

ADR-003 "An answer to a message"; the node's part, small and by itself: what a
program is given of it (`reply_to`) is L3's. `crates/inim-node/src/reply.rs` (RP1,
RP2), `tests/reply.rs`.

| Row | Test | Pass criterion |
|---|---|---|
| RP1 | `rp1_the_example` | the example of ADR-003 byte for byte, with its id; read back it names the other |
| RP2 | `rp2_what_it_answers` | the first `q`, without one the first `e`; more fields behind the id are allowed. A first `q` that is no 64 lowercase hex digits: no answer, nor does an `e` stand in for it. Another kind than 9: none |
| RP3 | `rp3_there_and_back` | in a conversation of two and in a group everybody answers everybody, themselves and an answer: each side finds the message that is answered in its own copy, all are `delivered`; the same event again changes nothing |
| RP4 | `rp4_refused` | the id of a message of another conversation, of a payload of INIM's own, of none: `no_such_message`, nothing written, nothing sent. Tags of the same names in a payload of another kind are not looked at |
| RP5 | `rp5_not_here` | who joined later, and everybody once it was taken back, has the answer and the id, and no message by it; it is `delivered` as any text. A new answer to what was taken back is refused |
